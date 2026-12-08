// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117) microSD host: SDIO0 at 0x20300000.
 *
 * The controller is Spreadtrum's "R11" SDHCI (32-bit block count at 0x00,
 * SDMA address in the ADMA address register at 0x58). This driver does not
 * use the sdhci library or the clock/pinctrl frameworks: it repeats the
 * bare-metal sequence that WeaverOS uses on the phone
 * (os/vendor/fpdoom/ums9117/sdio.c, os/phone/storage.c):
 *
 *   probe   AHB enable bit 0x80 (0x20e01000) and a controller reset,
 *           SD pins (0x402a0120.., 0x402a0520..0x402a0534),
 *           SD power over ADI (clear bit 0 of 0x40608d00 and 0x40608d0c),
 *           26 MHz base clock (0x2150006c low 3 bits = 1),
 *           software reset, 400 kHz, CMD23 off
 *   command int_en = 0, int_st = ~0, int_en = mask, then arg and tr_mode
 *           (opcode << 24 | response type | checks | data flags); poll
 *           int_st for CMD_COMPLETE (TR_COMPLETE with data) or ERR
 *   data    SDMA from one dma-coherent bounce buffer (so no cache
 *           maintenance), block size with a 4 KiB SDMA boundary as fpdoom
 *           writes it, restarted at each boundary like sdhci.c does
 *
 * Differences from the bare-metal code, all because Linux asks for more:
 * multi-block transfers (CMD18/CMD25 + CMD12 from the core), the inhibit
 * bits are checked before a command, CMD/DATA line resets after an error
 * (a full re-init after a lost interrupt, where fpdoom gave up), and the
 * data timeout counter is at its maximum (the R11 counts SD clocks, and
 * fpdoom's 8 is only ~80 ms at 26 MHz: too short for a slow card's write).
 *
 * The card-detect line does not work (fpdoom), so the core polls the slot.
 * No interrupt is used: requests run in a workqueue and poll the status
 * register, sleeping between reads.
 *
 * A second instance drives SDIO1 at 0x20400000 (compatible
 * "itel,ums9117-sdio-wcn"): the same controller, wired to the Marlin2
 * Wi-Fi/Bluetooth/FM chip (docs/connectivity.md). It differs only in the SoC set-up
 * (struct ums_variant) and powers the chip up before the first scan.
 *
 * Module parameters mirror storage.c's fallback modes:
 *   ums9117_mmc.max_khz=12000   "slow": stay under 12 MHz
 *   ums9117_mmc.bus_width=1     "1-bit": one data line
 */
#include <linux/delay.h>
#include <linux/dma-mapping.h>
#include <linux/io.h>
#include <linux/ktime.h>
#include <linux/mmc/card.h>
#include <linux/mmc/host.h>
#include <linux/mmc/mmc.h>
#include <linux/mmc/sd.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/of_device.h>
#include <linux/platform_device.h>
#include <linux/scatterlist.h>
#include <linux/workqueue.h>

#include "ums9117-adi.h"

static unsigned int max_khz;
module_param(max_khz, uint, 0444);
MODULE_PARM_DESC(max_khz, "Upper limit for the SD clock in kHz (0 = 26 MHz base)");

static unsigned int bus_width = 4;
module_param(bus_width, uint, 0444);
MODULE_PARM_DESC(bus_width, "Data lines to use: 4 (default) or 1");

static bool debug;
module_param(debug, bool, 0644);
MODULE_PARM_DESC(debug, "Log every command and its status");

/* ---- Fixed SoC addresses (fpdoom sdio_init) ---- */
#define AHB_PHYS		0x20e00000u	/* +0x1000 set, +0x2000 clear */
#define AHB_SDIO0_EN		0x80		/* 0x20e01000 */
#define AHB_SDIO0_RST		0x800		/* 0x20e01004 / 0x20e02004 */
#define PIN_PHYS		0x402a0000u
#define CLKSEL_PHYS		0x21500000u
#define CLKSEL_SDIO0		0x6c		/* low 3 bits: 1 = 26 MHz */
#define ADI_SDCORE		0x40608d00u	/* bit 0 = power down */
#define ADI_SDIO		0x40608d0cu

#define SDIO_BASE_FREQ		26000000u

/*
 * SDIO1 and the Marlin2 chip behind it. All from the stock firmware
 * (docs/connectivity.md): clock_cfg.c for the AHB bits and the clock select, the WCN
 * platform code (marlin_power_wq, UserImg 0x883a7748) for the power-up.
 */
#define AHB_SDIO1_EN		0x100
#define AHB_SDIO1_RST		0x1000
#define CLKSEL_SDIO1		0x74
#define AON_APB_PHYS		0x402e0000u	/* +0x1000 set, +0x2000 clear */
#define AON_WCN_32K		BIT(2)		/* in AON_APB + 4 */
#define GPIO_PHYS		0x40280000u	/* 16 lines per 0x80 bank */
#define GPIO_DATA		0x00
#define GPIO_DMSK		0x04
#define GPIO_DIR		0x08
#define GPIO_INEN		0x28
#define WCN_GPIO_CHIP_EN	14		/* stock GPIO_PROD id 0x5f */
#define WCN_GPIO_RESET		17		/* id 0x60 */
#define ADI_VDDWCN_PD		0x40608cacu	/* bit 0 = power down */
#define ADI_VDDWCN_VOL		0x40608cb0u	/* low 6 bits */

/* ---- R11 registers (fpdoom sdio_base_t) ---- */
#define R_BLK_CNT	0x00
#define R_BLK_SIZE	0x04
#define R_ARG		0x08
#define R_TR_MODE	0x0c
#define R_RESP(n)	(0x10 + 4 * (n))
#define R_STATE		0x24
#define R_CTRL1		0x28
#define R_CLK_CTRL	0x2c
#define R_INT_ST	0x30
#define R_INT_EN	0x34
#define R_INT_SIG	0x38
#define R_CTRL2		0x3c
#define R_DMA_ADDR_L	0x58
#define R_DMA_ADDR_H	0x5c

/* tr_mode */
#define CMD_DATA		BIT(21)
#define CMD_IND_CHK		BIT(20)
#define CMD_CRC_CHK		BIT(19)
#define CMD_SUB_CMD_FLAG	BIT(18)	/* set for all commands without data */
#define CMD_RESP_0		(0 << 16)
#define CMD_RESP_136		(1 << 16)
#define CMD_RESP_48		(2 << 16)
#define CMD_RESP_48_BUSY	(3 << 16)
#define CMD_MULT_BLK		BIT(5)
#define CMD_DATA_READ		BIT(4)
#define CMD_BLK_CNT		BIT(1)
#define CMD_DMA			BIT(0)

/* int_st / int_en */
#define INT_AXI_RESP_ERR	BIT(28)
#define INT_RESP_ERROR		BIT(27)
#define INT_ADMA_ERROR		BIT(25)
#define INT_AUTO_CMD12		BIT(24)
#define INT_DATA_END		BIT(22)
#define INT_DATA_CRC		BIT(21)
#define INT_DATA_TIMEOUT	BIT(20)
#define INT_CMD_INDEX		BIT(19)
#define INT_CMD_END		BIT(18)
#define INT_CMD_CRC		BIT(17)
#define INT_CMD_TIMEOUT		BIT(16)
#define INT_ERR			BIT(15)
#define INT_DMA			BIT(3)
#define INT_TR_COMPLETE		BIT(1)
#define INT_CMD_COMPLETE	BIT(0)

#define INT_CMD_ERRS	(INT_RESP_ERROR | INT_CMD_INDEX | INT_CMD_END | \
			 INT_CMD_CRC | INT_CMD_TIMEOUT)
#define INT_DATA_ERRS	(INT_DATA_END | INT_DATA_CRC | INT_DATA_TIMEOUT | \
			 INT_ADMA_ERROR | INT_AXI_RESP_ERR)

/* state (present state) */
#define STATE_CMD_INHIBIT	BIT(0)
#define STATE_DAT_INHIBIT	BIT(1)

/* clk_ctrl */
#define CLK_INT_EN		BIT(0)
#define CLK_INT_STABLE		BIT(1)
#define CLK_SDCLK_EN		BIT(2)
#define CLK_DIV_MASK		0xffc0
#define CLK_TIMEOUT_SHIFT	16
#define CLK_TIMEOUT_MASK	(15 << CLK_TIMEOUT_SHIFT)
#define CLK_TIMEOUT_MAX		14	/* 2^27 SD clocks */
#define CLK_RST_ALL		BIT(24)
#define CLK_RST_CMD		BIT(25)
#define CLK_RST_DAT		BIT(26)

/* ctrl1 */
#define CTRL1_4BIT		BIT(1)
#define CTRL1_8BIT		BIT(5)

/* ctrl2 */
#define CTRL2_CMD23_EN		BIT(27)

#define SDMA_BOUNDARY		SZ_4K	/* blk_size bits 14:12 = 0, as fpdoom */
#define BOUNCE_SIZE		SZ_64K
#define CMD_TIMEOUT_MS		1000	/* fpdoom's host wait */
#define DATA_TIMEOUT_MS		5000
#define INHIBIT_TIMEOUT_MS	1000	/* covers a card still programming */

/* What differs between the microSD slot (SDIO0) and the WCN link (SDIO1). */
struct ums_variant {
	const char *name;
	u32 ahb_en, ahb_rst;	/* bits in 0x20e00000 / 0x20e00004 */
	u32 clksel;		/* offset in 0x21500000 */
	bool wcn;		/* Marlin2 behind it: no card slot */
};

static const struct ums_variant ums_sd = {
	.name = "microSD", .ahb_en = AHB_SDIO0_EN, .ahb_rst = AHB_SDIO0_RST,
	.clksel = CLKSEL_SDIO0,
};

static const struct ums_variant ums_wcn = {
	.name = "WCN SDIO", .ahb_en = AHB_SDIO1_EN, .ahb_rst = AHB_SDIO1_RST,
	.clksel = CLKSEL_SDIO1, .wcn = true,
};

struct ums_mmc {
	struct device *dev;
	struct mmc_host *mmc;
	const struct ums_variant *var;
	void __iomem *base, *ahb, *pin, *clksel;
	void __iomem *aon, *gpio;	/* WCN only */
	struct ums9117_adi adi;
	struct mutex lock;		/* the controller registers */
	struct workqueue_struct *wq;
	struct work_struct work;
	struct mmc_request *mrq;
	void *bounce;
	dma_addr_t bounce_dma;
	/* what set_ios asked for, to restore after a full reset */
	unsigned int clock;
	unsigned char width;
	bool broken;			/* reset did not complete: stop */
};

static inline u32 rd(struct ums_mmc *h, u32 reg)
{
	return readl_relaxed(h->base + reg);
}

static inline void wr(struct ums_mmc *h, u32 reg, u32 val)
{
	writel_relaxed(val, h->base + reg);
}

/* ---- SD power over ADI ---- */

static void adi_clear_bit0(struct ums_mmc *h, u32 addr)
{
	u32 v;

	if (!ums9117_adi_read_checked(&h->adi, addr, &v) && (v & 1))
		ums9117_adi_update(&h->adi, addr, 1, 0);
}

/* ---- Controller primitives (fpdoom sdio.c) ---- */

/* Wait for a self-clearing bit; bounded like fpdoom's sdio_deadline. */
static int ums_wait_clear(struct ums_mmc *h, u32 reg, u32 mask, unsigned int ms)
{
	ktime_t end = ktime_add_ms(ktime_get(), ms);

	while (rd(h, reg) & mask) {
		if (ktime_after(ktime_get(), end))
			return rd(h, reg) & mask ? -ETIMEDOUT : 0;
		udelay(10);
	}
	return 0;
}

static int ums_reset(struct ums_mmc *h, u32 bits)
{
	wr(h, R_CLK_CTRL, rd(h, R_CLK_CTRL) | bits);
	if (ums_wait_clear(h, R_CLK_CTRL, bits, CMD_TIMEOUT_MS)) {
		dev_err(h->dev, "reset 0x%x did not complete\n", bits);
		return -ETIMEDOUT;
	}
	return 0;
}

static void ums_sdclk_off(struct ums_mmc *h)
{
	wr(h, R_CLK_CTRL, rd(h, R_CLK_CTRL) & ~CLK_SDCLK_EN);
	wr(h, R_CLK_CTRL, rd(h, R_CLK_CTRL) & ~CLK_INT_EN);
}

static int ums_sdclk_on(struct ums_mmc *h)
{
	ktime_t end = ktime_add_ms(ktime_get(), CMD_TIMEOUT_MS);

	wr(h, R_CLK_CTRL, rd(h, R_CLK_CTRL) | CLK_INT_EN);
	while (!(rd(h, R_CLK_CTRL) & CLK_INT_STABLE)) {
		if (ktime_after(ktime_get(), end)) {
			dev_err(h->dev, "internal clock not stable\n");
			return -ETIMEDOUT;
		}
		udelay(10);
	}
	wr(h, R_CLK_CTRL, rd(h, R_CLK_CTRL) | CLK_SDCLK_EN);
	return 0;
}

/*
 * fpdoom sdio_sdfreq: j = (base - 1) / freq. The R11 divides by 2 * j
 * (j = 0: the base itself, mainline sdhci-sprd.c), so this is never above
 * the requested rate: 400 kHz -> 203 kHz, 25 MHz -> 13 MHz, 50 -> 26 MHz.
 */
static unsigned int ums_set_clock(struct ums_mmc *h, unsigned int freq)
{
	u32 j, v;

	ums_sdclk_off(h);
	if (!freq)
		return 0;
	j = (SDIO_BASE_FREQ - 1) / freq;
	if (j > 0x3ff)
		j = 0x3ff;
	v = rd(h, R_CLK_CTRL) & ~CLK_DIV_MASK;
	wr(h, R_CLK_CTRL, v | (j & 0xff) << 8 | (j >> 8) << 6);
	ums_sdclk_on(h);
	return j ? SDIO_BASE_FREQ / (2 * j) : SDIO_BASE_FREQ;
}

static void ums_set_width(struct ums_mmc *h, unsigned char width)
{
	u32 v = rd(h, R_CTRL1) & ~(CTRL1_4BIT | CTRL1_8BIT);

	if (width == MMC_BUS_WIDTH_4)
		v |= CTRL1_4BIT;
	wr(h, R_CTRL1, v);
}

/* Everything sdio_init does after the SoC set-up, plus the saved ios. */
static int ums_host_init(struct ums_mmc *h)
{
	u32 v;

	if (ums_reset(h, CLK_RST_ALL)) {
		h->broken = true;
		return -ETIMEDOUT;
	}
	h->broken = false;
	wr(h, R_INT_SIG, 0);		/* polled: never raise the SPI */
	wr(h, R_INT_EN, 0);
	wr(h, R_INT_ST, ~0u);
	h->mmc->actual_clock = ums_set_clock(h, h->clock);
	v = rd(h, R_CLK_CTRL) & ~CLK_TIMEOUT_MASK;
	wr(h, R_CLK_CTRL, v | CLK_TIMEOUT_MAX << CLK_TIMEOUT_SHIFT);
	wr(h, R_CTRL2, rd(h, R_CTRL2) & ~CTRL2_CMD23_EN);
	ums_set_width(h, h->width);
	return 0;
}

/* One GPIO line as an output at @level (stock GPIO_SetDirection/SetValue). */
static void ums_gpio_out(struct ums_mmc *h, unsigned int gpio, bool level)
{
	void __iomem *bank = h->gpio + (gpio >> 4) * 0x80;
	u32 bit = BIT(gpio & 15);

	writel_relaxed(readl_relaxed(bank + GPIO_DMSK) | bit, bank + GPIO_DMSK);
	writel_relaxed(readl_relaxed(bank + GPIO_DIR) | bit, bank + GPIO_DIR);
	writel_relaxed(readl_relaxed(bank + GPIO_INEN) & ~bit, bank + GPIO_INEN);
	if (level)
		writel_relaxed(readl_relaxed(bank + GPIO_DATA) | bit, bank + GPIO_DATA);
	else
		writel_relaxed(readl_relaxed(bank + GPIO_DATA) & ~bit, bank + GPIO_DATA);
}

/*
 * Marlin2 power-up, in the stock order (marlin_set_power for the first
 * subsystem): 32 kHz clock out, vddwcn on, chip enable low/high with
 * reset held low, a reset pulse, then 20 ms before the first SDIO command.
 * The pads keep the function the stock boot gave them (GPIO).
 */
static void ums_wcn_power_on(struct ums_mmc *h)
{
	u32 pd = 0xffff, vol = 0xffff;

	writel_relaxed(AON_WCN_32K, h->aon + 0x1004);
	/*
	 * Stock: LDO id 27 (vddwcn) to level 3 = 1600 mV, then on. ldo_phy.c
	 * turns that into a trim of (1600 - 800) mV / 12.5 mV = 64, clamped
	 * to the 6-bit field: 0x3f (1587.5 mV).
	 */
	ums9117_adi_update(&h->adi, ADI_VDDWCN_VOL, 0x3f, 0x3f);
	ums9117_adi_read_checked(&h->adi, ADI_VDDWCN_VOL, &vol);
	ums9117_adi_update(&h->adi, ADI_VDDWCN_PD, 1, 0);
	ums9117_adi_read_checked(&h->adi, ADI_VDDWCN_PD, &pd);
	if (h->adi.timeouts)
		dev_warn(h->dev, "ADI not answering, vddwcn left as it was\n");

	ums_gpio_out(h, WCN_GPIO_CHIP_EN, 0);
	msleep(100);
	ums_gpio_out(h, WCN_GPIO_CHIP_EN, 1);
	ums_gpio_out(h, WCN_GPIO_RESET, 0);
	ums_gpio_out(h, WCN_GPIO_CHIP_EN, 0);
	msleep(100);
	ums_gpio_out(h, WCN_GPIO_CHIP_EN, 1);
	usleep_range(2000, 3000);
	ums_gpio_out(h, WCN_GPIO_RESET, 0);
	usleep_range(2000, 3000);
	ums_gpio_out(h, WCN_GPIO_RESET, 1);
	usleep_range(2000, 3000);
	msleep(20);
	dev_info(h->dev, "Marlin2 power on: vddwcn pd %04x vol %04x, 32k %d\n",
		 pd, vol, !!(readl_relaxed(h->aon + 4) & AON_WCN_32K));
}

static void ums_soc_init(struct ums_mmc *h)
{
	unsigned int i;
	u32 v;

	/* enable, then pulse the block reset */
	writel_relaxed(h->var->ahb_en, h->ahb + 0x1000);
	writel_relaxed(h->var->ahb_rst, h->ahb + 0x1004);
	udelay(10);
	writel_relaxed(h->var->ahb_rst, h->ahb + 0x2004);

	/* base clock: 26 MHz ("26M_XTL" is source 1 for both controllers) */
	v = readl_relaxed(h->clksel + h->var->clksel) & ~7u;
	writel_relaxed(v | 1, h->clksel + h->var->clksel);

	if (h->var->wcn) {
		wmb();
		ums_wcn_power_on(h);
		return;
	}

	/* pins: sdio_pin_init */
	for (i = 0; i < 6 * 4; i += 4)
		writel_relaxed(0, h->pin + 0x120 + i);
	for (i = 0; i < 5 * 4; i += 4)
		writel_relaxed(0x100080, h->pin + 0x520 + i);
	writel_relaxed(0x180000, h->pin + 0x520 + i);	/* 0x402a0534 */

	/* SD power on */
	adi_clear_bit0(h, ADI_SDCORE);
	adi_clear_bit0(h, ADI_SDIO);
	if (h->adi.timeouts)
		dev_warn(h->dev, "ADI not answering, SD power left as it was\n");
	wmb();	/* SoC set-up lands before the controller reset */
}

/* ---- Commands ---- */

static u32 ums_tr_mode(struct mmc_command *cmd)
{
	u32 tr = cmd->opcode << 24;

	if (!(cmd->flags & MMC_RSP_PRESENT))
		tr |= CMD_RESP_0;
	else if (cmd->flags & MMC_RSP_136)
		tr |= CMD_RESP_136;
	else if (cmd->flags & MMC_RSP_BUSY)
		tr |= CMD_RESP_48_BUSY;
	else
		tr |= CMD_RESP_48;
	if (cmd->flags & MMC_RSP_CRC)
		tr |= CMD_CRC_CHK;
	if (cmd->flags & MMC_RSP_OPCODE)
		tr |= CMD_IND_CHK;

	if (cmd->data) {
		tr |= CMD_DATA | CMD_DMA | CMD_BLK_CNT;
		if (cmd->data->flags & MMC_DATA_READ)
			tr |= CMD_DATA_READ;
		if (cmd->data->blocks > 1)
			tr |= CMD_MULT_BLK;
	} else {
		tr |= CMD_SUB_CMD_FLAG;
	}
	return tr;
}

static void ums_read_resp(struct ums_mmc *h, struct mmc_command *cmd)
{
	int i;

	if (!(cmd->flags & MMC_RSP_PRESENT))
		return;
	if (!(cmd->flags & MMC_RSP_136)) {
		cmd->resp[0] = rd(h, R_RESP(0));
		return;
	}
	/* the CRC byte is stripped: shift like sdhci_read_rsp_136 */
	for (i = 0; i < 4; i++)
		cmd->resp[i] = rd(h, R_RESP(3 - i));
	for (i = 0; i < 4; i++) {
		cmd->resp[i] <<= 8;
		if (i != 3)
			cmd->resp[i] |= cmd->resp[i + 1] >> 24;
	}
}

static int ums_cmd_error(u32 st)
{
	if (st & INT_CMD_TIMEOUT)
		return -ETIMEDOUT;
	if (st & (INT_CMD_CRC | INT_CMD_END | INT_CMD_INDEX | INT_RESP_ERROR))
		return -EILSEQ;
	return 0;
}

static int ums_data_error(u32 st)
{
	if (st & INT_DATA_TIMEOUT)
		return -ETIMEDOUT;
	if (st & (INT_DATA_CRC | INT_DATA_END))
		return -EILSEQ;
	if (st & (INT_ADMA_ERROR | INT_AXI_RESP_ERR))
		return -EIO;
	return 0;
}

/*
 * Poll int_st until one of @done or ERR is set. SDMA boundary stops are
 * restarted on the way (dma_next tracks where the next 4 KiB starts).
 * Short operations finish in the busy-wait; long ones sleep between reads.
 */
static int ums_poll(struct ums_mmc *h, u32 done, unsigned int ms,
		    dma_addr_t *dma_next, u32 *status)
{
	ktime_t end = ktime_add_ms(ktime_get(), ms);
	unsigned int spins = 0;
	u32 st;

	for (;;) {
		st = rd(h, R_INT_ST);
		if (dma_next && (st & INT_DMA) && !(st & (done | INT_ERR))) {
			wr(h, R_INT_ST, INT_DMA);
			*dma_next += SDMA_BOUNDARY;
			wr(h, R_DMA_ADDR_L, lower_32_bits(*dma_next));
			wr(h, R_DMA_ADDR_H, 0);
			continue;
		}
		if (st & (done | INT_ERR))
			break;
		if (ktime_after(ktime_get(), end)) {
			*status = st;
			return -ETIMEDOUT;
		}
		if (++spins < 50)
			udelay(2);
		else
			usleep_range(50, 200);
	}
	*status = st;
	return 0;
}

static int ums_wait_inhibit(struct ums_mmc *h, struct mmc_command *cmd)
{
	u32 mask = STATE_CMD_INHIBIT;

	if (cmd->data || (cmd->flags & MMC_RSP_BUSY))
		mask |= STATE_DAT_INHIBIT;
	if (cmd->opcode == MMC_STOP_TRANSMISSION)
		mask &= ~STATE_DAT_INHIBIT;	/* may abort a busy transfer */

	if (!(rd(h, R_STATE) & mask))
		return 0;
	{
		ktime_t end = ktime_add_ms(ktime_get(), INHIBIT_TIMEOUT_MS);

		while (rd(h, R_STATE) & mask) {
			if (ktime_after(ktime_get(), end))
				return -ETIMEDOUT;
			usleep_range(100, 300);
		}
	}
	return 0;
}

/* A lost interrupt (fpdoom: sdio_fault): reset everything and restore. */
static void ums_recover(struct ums_mmc *h)
{
	dev_warn(h->dev, "controller stuck (state %08x int %08x), resetting\n",
		 rd(h, R_STATE), rd(h, R_INT_ST));
	ums_host_init(h);
}

static void ums_send_cmd(struct ums_mmc *h, struct mmc_command *cmd)
{
	struct mmc_data *data = cmd->data;
	u32 tr = ums_tr_mode(cmd), mask, done, st = 0;
	dma_addr_t dma_next = 0;
	unsigned int len = 0;
	int ret;

	cmd->error = 0;
	if (data) {
		data->error = 0;
		data->bytes_xfered = 0;
	}
	if (h->broken) {
		cmd->error = -EIO;
		return;
	}

	if (ums_wait_inhibit(h, cmd)) {
		dev_dbg(h->dev, "CMD%u: inhibit stuck (state %08x)\n",
			cmd->opcode, rd(h, R_STATE));
		ums_recover(h);
		cmd->error = -ETIMEDOUT;
		return;
	}

	mask = INT_CMD_COMPLETE | INT_ERR | INT_CMD_ERRS;
	done = INT_CMD_COMPLETE;

	/* fpdoom order: int_en off, clear status, enable this command's bits */
	wr(h, R_INT_EN, 0);
	wr(h, R_INT_ST, ~0u);

	if (data) {
		len = data->blksz * data->blocks;
		if (data->flags & MMC_DATA_WRITE)
			sg_copy_to_buffer(data->sg, data->sg_len, h->bounce, len);
		mask |= INT_TR_COMPLETE | INT_DMA | INT_DATA_ERRS;
		done = INT_TR_COMPLETE;
		/* write: the R11 can report DATA_END on a good busy end */
		if (data->flags & MMC_DATA_WRITE)
			mask &= ~INT_DATA_END;
		wr(h, R_BLK_SIZE, data->blksz);	/* 4 KiB SDMA boundary */
		wr(h, R_BLK_CNT, data->blocks);
		wr(h, R_DMA_ADDR_L, lower_32_bits(h->bounce_dma));
		wr(h, R_DMA_ADDR_H, 0);
		dma_next = h->bounce_dma & ~((dma_addr_t)SDMA_BOUNDARY - 1);
	}
	wr(h, R_INT_EN, mask);
	wr(h, R_ARG, cmd->arg);
	wmb();			/* bounce buffer and registers before the start */
	wr(h, R_TR_MODE, tr);

	ret = ums_poll(h, done, data ? DATA_TIMEOUT_MS : CMD_TIMEOUT_MS,
		       data ? &dma_next : NULL, &st);
	if (debug)
		dev_info(h->dev, "CMD%u arg %08x tr %06x -> int %08x%s\n",
			 cmd->opcode, cmd->arg, tr & 0xffffff, st,
			 ret ? " (no answer)" : "");
	if (ret) {
		/* Like fpdoom: no new DMA until the controller is reset. */
		ums_recover(h);
		cmd->error = -ETIMEDOUT;
		if (data)
			data->error = -ETIMEDOUT;
		return;
	}

	cmd->error = ums_cmd_error(st);
	if (!cmd->error)
		ums_read_resp(h, cmd);
	if (data) {
		data->error = cmd->error ? cmd->error : ums_data_error(st);
		if (!data->error && !(st & INT_TR_COMPLETE))
			data->error = -EIO;
		if (!data->error) {
			rmb();	/* status read before the DMA'd bounce data */
			if (data->flags & MMC_DATA_READ)
				sg_copy_from_buffer(data->sg, data->sg_len,
						    h->bounce, len);
			data->bytes_xfered = len;
		}
	}

	if (st & INT_ERR) {
		u32 bits = CLK_RST_CMD;

		if (data || (st & INT_DATA_ERRS))
			bits |= CLK_RST_DAT;
		if (ums_reset(h, bits))
			ums_recover(h);
	}
	wr(h, R_INT_ST, ~0u);
}

static void ums_work(struct work_struct *work)
{
	struct ums_mmc *h = container_of(work, struct ums_mmc, work);
	struct mmc_request *mrq = h->mrq;

	mutex_lock(&h->lock);
	if (mrq->sbc) {
		ums_send_cmd(h, mrq->sbc);
		if (mrq->sbc->error)
			goto done;
	}
	ums_send_cmd(h, mrq->cmd);
	/* The core only sets stop for multi-block; send it even on errors. */
	/* without CMD23 the core's stop ends every multi-block transfer; with
	 * it, a failed transfer still needs CMD12 (as sdhci.c) */
	if (mrq->data && mrq->stop &&
	    (!mrq->sbc || mrq->data->error || mrq->cmd->error))
		ums_send_cmd(h, mrq->stop);
done:
	h->mrq = NULL;
	mutex_unlock(&h->lock);
	mmc_request_done(h->mmc, mrq);
}

/* ---- mmc_host_ops ---- */

static void ums_request(struct mmc_host *mmc, struct mmc_request *mrq)
{
	struct ums_mmc *h = mmc_priv(mmc);

	if (mrq->data &&
	    mrq->data->blksz * mrq->data->blocks > BOUNCE_SIZE) {
		mrq->cmd->error = -EINVAL;
		mmc_request_done(mmc, mrq);
		return;
	}
	WARN_ON(h->mrq);
	h->mrq = mrq;
	queue_work(h->wq, &h->work);
}

static void ums_set_ios(struct mmc_host *mmc, struct mmc_ios *ios)
{
	struct ums_mmc *h = mmc_priv(mmc);

	mutex_lock(&h->lock);
	switch (ios->power_mode) {
	case MMC_POWER_UP:
		/* the stock kernel may have turned the LDOs off */
		if (!h->var->wcn) {
			adi_clear_bit0(h, ADI_SDCORE);
			adi_clear_bit0(h, ADI_SDIO);
		}
		if (h->broken)		/* a failed reset gets one more try */
			ums_host_init(h);
		break;
	case MMC_POWER_OFF:
		/* the LDOs stay on: fpdoom never switches them off */
		break;
	default:
		break;
	}

	if (ios->clock != h->clock) {
		h->clock = ios->clock;
		mmc->actual_clock = ums_set_clock(h, ios->clock);
	}
	if (ios->bus_width != h->width) {
		h->width = ios->bus_width;
		ums_set_width(h, h->width);
	}
	mutex_unlock(&h->lock);
}

static const struct mmc_host_ops ums_ops = {
	.request	= ums_request,
	.set_ios	= ums_set_ios,
};

/* ---- platform driver ---- */

static void __iomem *ums_map(struct device *dev, phys_addr_t pa, size_t len)
{
	/* not requested: ums9117-lcd and the keypad map the same AHB/APB pages */
	return devm_ioremap(dev, pa, len);
}

static void ums_destroy_wq(void *wq)
{
	destroy_workqueue(wq);
}

static int ums_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct mmc_host *mmc;
	struct ums_mmc *h;
	int ret;

	mmc = devm_mmc_alloc_host(dev, sizeof(*h));
	if (!mmc)
		return -ENOMEM;
	h = mmc_priv(mmc);
	h->dev = dev;
	h->mmc = mmc;
	h->var = of_device_get_match_data(dev);
	if (!h->var)
		return -ENODEV;
	mutex_init(&h->lock);
	INIT_WORK(&h->work, ums_work);

	h->base = devm_platform_ioremap_resource(pdev, 0);
	if (IS_ERR(h->base))
		return PTR_ERR(h->base);
	h->ahb = ums_map(dev, AHB_PHYS, 0x3000);
	h->pin = ums_map(dev, PIN_PHYS, 0x1000);
	h->clksel = ums_map(dev, CLKSEL_PHYS, 0x100);
	h->adi.base = ums_map(dev, UMS9117_ADI_PHYS, UMS9117_ADI_SIZE);
	if (!h->ahb || !h->pin || !h->clksel || !h->adi.base)
		return -ENOMEM;
	if (h->var->wcn) {
		h->aon = ums_map(dev, AON_APB_PHYS, 0x3000);
		h->gpio = ums_map(dev, GPIO_PHYS, 0x400);
		if (!h->aon || !h->gpio)
			return -ENOMEM;
	}

	ret = dma_set_mask_and_coherent(dev, DMA_BIT_MASK(32));
	if (ret)
		return ret;
	/*
	 * dma_alloc_coherent aligns to the size: 64 KiB, so the 4 KiB
	 * boundary arithmetic in ums_poll starts on a boundary.
	 */
	h->bounce = dmam_alloc_coherent(dev, BOUNCE_SIZE, &h->bounce_dma,
					GFP_KERNEL);
	if (!h->bounce)
		return -ENOMEM;

	h->wq = alloc_ordered_workqueue("ums9117-mmc%d", WQ_MEM_RECLAIM | WQ_HIGHPRI,
					h->var->wcn);
	if (!h->wq)
		return -ENOMEM;
	ret = devm_add_action_or_reset(dev, ums_destroy_wq, h->wq);
	if (ret)
		return ret;

	mmc->ops = &ums_ops;
	mmc->f_min = 400000;
	mmc->f_max = SDIO_BASE_FREQ;
	if (max_khz && max_khz * 1000 < mmc->f_max)
		mmc->f_max = max(max_khz * 1000, mmc->f_min);
	mmc->ocr_avail = MMC_VDD_32_33 | MMC_VDD_33_34;
	mmc->caps = MMC_CAP_NEEDS_POLL | MMC_CAP_SD_HIGHSPEED;
	mmc->caps2 = MMC_CAP2_NO_SDIO | MMC_CAP2_NO_MMC;
	if (h->var->wcn) {
		/*
		 * A soldered SDIO chip. No I/O voltage is switched here, so
		 * every range is offered and the chip's own answer decides.
		 * No SDIO interrupt: the chip signals on a GPIO line.
		 */
		mmc->ocr_avail |= MMC_VDD_165_195 | MMC_VDD_27_28 | MMC_VDD_28_29 |
				  MMC_VDD_29_30 | MMC_VDD_30_31 | MMC_VDD_31_32;
		mmc->caps = MMC_CAP_NONREMOVABLE | MMC_CAP_SD_HIGHSPEED;
		mmc->caps2 = MMC_CAP2_NO_SD | MMC_CAP2_NO_MMC;
	}

	/* DT may override (bus-width, no-sd/sdio/mmc, broken-cd, ...) */
	ret = mmc_of_parse(mmc);
	if (ret)
		return ret;
	if (!of_property_present(dev->of_node, "bus-width") && bus_width == 4)
		mmc->caps |= MMC_CAP_4_BIT_DATA;
	if (bus_width == 1)
		mmc->caps &= ~(MMC_CAP_4_BIT_DATA | MMC_CAP_8_BIT_DATA);
	mmc->caps &= ~MMC_CAP_8_BIT_DATA;	/* only 4 data pins are muxed */

	/* one bounce buffer: any sg list, at most 64 KiB per request */
	mmc->max_segs = 128;
	mmc->max_seg_size = BOUNCE_SIZE;
	mmc->max_req_size = BOUNCE_SIZE;
	mmc->max_blk_size = 512;
	mmc->max_blk_count = BOUNCE_SIZE / 512;

	ums_soc_init(h);
	h->clock = 400000;
	h->width = MMC_BUS_WIDTH_1;
	ret = ums_host_init(h);
	if (ret)
		return ret;

	platform_set_drvdata(pdev, h);
	ret = mmc_add_host(mmc);
	if (ret)
		return ret;
	dev_info(dev, "%s host ready (caps %08x, %u kHz max, %d-bit)\n",
		 h->var->name, rd(h, 0x40), mmc->f_max / 1000,
		 mmc->caps & MMC_CAP_4_BIT_DATA ? 4 : 1);
	return 0;
}

static void ums_remove(struct platform_device *pdev)
{
	struct ums_mmc *h = platform_get_drvdata(pdev);

	mmc_remove_host(h->mmc);
	flush_workqueue(h->wq);
	mutex_lock(&h->lock);
	ums_sdclk_off(h);
	wr(h, R_INT_EN, 0);
	mutex_unlock(&h->lock);
}

static const struct of_device_id ums_of_match[] = {
	{ .compatible = "itel,ums9117-mmc", .data = &ums_sd },
	{ .compatible = "itel,ums9117-sdio-wcn", .data = &ums_wcn },
	{ }
};
MODULE_DEVICE_TABLE(of, ums_of_match);

static struct platform_driver ums_driver = {
	.probe = ums_probe,
	.remove = ums_remove,
	.driver = {
		.name = "ums9117-mmc",
		.of_match_table = ums_of_match,
		.probe_type = PROBE_PREFER_ASYNCHRONOUS,
	},
};
module_platform_driver(ums_driver);

MODULE_DESCRIPTION("itel IT9220 (UMS9117) microSD host, bare-metal R11 SDHCI");
MODULE_LICENSE("GPL");
