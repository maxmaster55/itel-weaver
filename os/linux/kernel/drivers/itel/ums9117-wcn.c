// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220: Unisoc Marlin2 Wi-Fi/Bluetooth/FM chip on SDIO1, stage 1.
 *
 * This is NOT a Wi-Fi driver yet. It does the first part of what the stock
 * firmware does when Wi-Fi, Bluetooth or FM is switched on, so that one
 * phone boot answers "is the chip there and does it take its firmware":
 *
 *   1. SDIO function 1 on, 512-byte blocks, CCCR 0x1ca |= 3
 *      (stock sdiom_probe, UserImg 0x886968b2 and 0x88694694)
 *   2. read the chip id at 0x603003fc (marlin_get_wcn_chipid, 0x883a55bc)
 *   3. write the firmware (the phone's WCNCODE partition, 0x90c00 bytes,
 *      linked at address 0) to the chip's RAM from address 0
 *      (marlin_download_firmware, 0x883a5622), and read the start back
 *   4. start it: 0x60300150 |= 0x80000000, then clear bit 0 of the reset
 *      register 0x40060288 (marlin_start_run, 0x883a6aa2)
 *
 * The chip's memory is reached in "direct transfer" mode: the 32-bit
 * address goes to function 0 registers 0x15c..0x15f, then the data moves
 * through function 1 address 0x0f with an incrementing-address CMD53
 * (sdiom_dt_write 0x8869579e, sdiom_dt_read 0x88695b58).
 *
 * Stage 2 (docs/61-wcn-protocol.md): everything after the start lives in
 * user space. /dev/wcn gives raw access: CMD52, CMD53 on functions 0 and 1
 * (direct transfer to the chip's memory and packet mode), the chip's
 * interrupt line (GPIO 18) as poll()/read() events, and chip power, CPU
 * reset and firmware reload. The calibration block, the "ready" handshake,
 * the packet headers and the Wi-Fi/BT/FM commands are then done by
 * tools/wcnctl without another kernel flash.
 *
 * One difference from stock: the address is written with four CMD52 byte
 * writes, because Linux has no CMD53 for function 0. Stock uses one
 * 4-byte CMD53.
 *
 * Results: dmesg, and /sys/bus/sdio/devices/.../{chip_id,state}.
 */
#include <linux/delay.h>
#include <linux/firmware.h>
#include <linux/fs.h>
#include <linux/interrupt.h>
#include <linux/io.h>
#include <linux/miscdevice.h>
#include <linux/mmc/card.h>
#include <linux/mmc/core.h>
#include <linux/mmc/host.h>
#include <linux/mmc/sdio_func.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/of_irq.h>
#include <linux/poll.h>
#include <linux/slab.h>
#include <linux/uaccess.h>
#include <linux/wait.h>
#include <linux/workqueue.h>

#include "ums9117-wcn-uapi.h"

#define WCN_FIRMWARE		"itel/wcn.bin"
#define WCN_FW_SIZE		0x90c00u	/* what stock downloads */
#define WCN_CHUNK		WCN_IO_MAX

#define F0_SYSADDR		0x15c		/* direct-transfer address, 4 bytes */
#define F0_INT_CTRL		0x1ca		/* stock sets bits 0 and 1 */
#define F1_DT_ADDR		0x0f
#define F1_PT_ADDR		0x20		/* packet mode, fixed address */

/* GPIO block (mainline gpio-sprd layout, docs/45): 16 lines per 0x80 bank */
#define GPIO_PHYS		0x40280000u
#define GPIO_BANK		0x80
#define GPIO_DATA		0x00
#define GPIO_DMSK		0x04
#define GPIO_DIR		0x08
#define GPIO_IS			0x0c	/* 1 = level sensitive */
#define GPIO_IBE		0x10
#define GPIO_IEV		0x14	/* 1 = high / rising */
#define GPIO_IE			0x18
#define GPIO_RIS		0x1c
#define GPIO_MIS		0x20
#define GPIO_IC			0x24
#define GPIO_INEN		0x28
#define WCN_GPIO_CHIP_EN	14
#define WCN_GPIO_RESET		17
#define WCN_GPIO_INT		18	/* the chip's "pub_int" line to the AP */

#define REG_CHIP_ID		0x603003fcu
#define REG_SDIO_PRIORITY	0x60300150u
#define REG_CP_RESET		0x40060288u
#define CP_START_ADDR		0u

static bool start = true;
module_param(start, bool, 0444);
MODULE_PARM_DESC(start, "Load and start the firmware (0: only read the chip id)");


struct wcn {
	struct sdio_func *func;
	struct work_struct work;
	struct mutex io;	/* every SDIO access: the start-up worker and /dev/wcn */
	u32 chip_id;
	const char *state;
	u32 fw_size;
	bool cpu_running;
	u8 *buf;		/* WCN_CHUNK bytes, DMA-safe */

	void __iomem *gpio;	/* mapped on first use of the interrupt or the pins */
	struct miscdevice misc;
	/* chip interrupt (GPIO 18) */
	int irq;		/* the GPIO block's GIC line, from the DT (2nd interrupt) */
	bool irq_ok;		/* request_irq done */
	u32 irq_mode;
	u32 events;		/* since read(), under irq_lock */
	u32 events_total;
	spinlock_t irq_lock;
	wait_queue_head_t wq;
};

static struct wcn *wcn_dev;	/* the one chip; set when /dev/wcn exists */

/* The host must be claimed. */
static int wcn_set_addr(struct wcn *w, u32 addr)
{
	int i, ret = 0;

	for (i = 0; i < 4 && !ret; i++)
		sdio_f0_writeb(w->func, addr >> (8 * i), F0_SYSADDR + i, &ret);
	return ret;
}

static int wcn_dt_write(struct wcn *w, u32 addr, const void *data, size_t len)
{
	int ret;

	if (len > WCN_CHUNK)
		return -EINVAL;
	memcpy(w->buf, data, len);
	sdio_claim_host(w->func);
	ret = wcn_set_addr(w, addr);
	if (!ret)
		ret = sdio_memcpy_toio(w->func, F1_DT_ADDR, w->buf, len);
	sdio_release_host(w->func);
	return ret;
}

static int wcn_dt_read(struct wcn *w, u32 addr, void *data, size_t len)
{
	int ret;

	if (len > WCN_CHUNK)
		return -EINVAL;
	sdio_claim_host(w->func);
	ret = wcn_set_addr(w, addr);
	if (!ret)
		ret = sdio_memcpy_fromio(w->func, w->buf, F1_DT_ADDR, len);
	sdio_release_host(w->func);
	if (!ret)
		memcpy(data, w->buf, len);
	return ret;
}

static int wcn_read32(struct wcn *w, u32 addr, u32 *val)
{
	__le32 v;
	int ret = wcn_dt_read(w, addr, &v, sizeof(v));

	if (!ret)
		*val = le32_to_cpu(v);
	return ret;
}

static int wcn_write32(struct wcn *w, u32 addr, u32 val)
{
	__le32 v = cpu_to_le32(val);

	return wcn_dt_write(w, addr, &v, sizeof(v));
}

static int wcn_download(struct wcn *w, const struct firmware *fw)
{
	struct device *dev = &w->func->dev;
	size_t size = min_t(size_t, fw->size, WCN_FW_SIZE);
	size_t off, n;
	u8 head[64];
	int ret;

	for (off = 0; off < size; off += n) {
		n = min_t(size_t, size - off, WCN_CHUNK);
		ret = wcn_dt_write(w, CP_START_ADDR + off, fw->data + off, n);
		if (ret) {
			dev_err(dev, "firmware write failed at %zu: %d\n", off, ret);
			return ret;
		}
	}
	/* not in stock: one read back, so a dead link is not taken for a load */
	ret = wcn_dt_read(w, CP_START_ADDR, head, sizeof(head));
	if (ret) {
		dev_err(dev, "firmware read back failed: %d\n", ret);
		return ret;
	}
	if (memcmp(head, fw->data, sizeof(head))) {
		dev_err(dev, "firmware read back differs: %*ph\n", 16, head);
		return -EIO;
	}
	w->fw_size = size;
	dev_info(dev, "firmware: %zu bytes written and the start read back\n", size);
	return 0;
}

static int wcn_start_run(struct wcn *w)
{
	struct device *dev = &w->func->dev;
	u32 v;
	int ret;

	ret = wcn_read32(w, REG_SDIO_PRIORITY, &v);
	if (!ret)
		ret = wcn_write32(w, REG_SDIO_PRIORITY, v | 0x80000000u);
	if (ret) {
		dev_err(dev, "SDIO priority register: %d\n", ret);
		return ret;
	}
	ret = wcn_read32(w, REG_CP_RESET, &v);
	if (ret) {
		dev_err(dev, "reset register read: %d\n", ret);
		return ret;
	}
	dev_info(dev, "reset register %08x, releasing the CPU\n", v);
	ret = wcn_write32(w, REG_CP_RESET, v & ~1u);
	if (ret)
		dev_err(dev, "reset register write: %d\n", ret);
	else
		w->cpu_running = true;
	return ret;
}

/* Bit 0 of the reset register holds the chip CPU in reset. */
static int wcn_cpu_hold(struct wcn *w, bool hold)
{
	u32 v;
	int ret = wcn_read32(w, REG_CP_RESET, &v);

	if (!ret)
		ret = wcn_write32(w, REG_CP_RESET, hold ? v | 1u : v & ~1u);
	if (!ret)
		w->cpu_running = !hold;
	return ret;
}

/* Download (and optionally start) the firmware file. w->io held. */
static int wcn_load(struct wcn *w, bool run)
{
	struct device *dev = &w->func->dev;
	const struct firmware *fw;
	int ret;

	ret = request_firmware(&fw, WCN_FIRMWARE, dev);
	if (ret) {
		dev_warn(dev, "no firmware %s (%d): put the phone's wcn.bin there\n",
			 WCN_FIRMWARE, ret);
		w->state = "chip found, no firmware file";
		return ret;
	}
	if (fw->size < 0x1000) {
		dev_err(dev, "firmware %s is only %zu bytes\n", WCN_FIRMWARE, fw->size);
		w->state = "chip found, bad firmware file";
		ret = -EINVAL;
		goto out;
	}
	ret = wcn_download(w, fw);
	if (ret) {
		w->state = "firmware download failed";
		goto out;
	}
	if (!run) {
		w->state = "firmware loaded, CPU held";
		goto out;
	}
	ret = wcn_start_run(w);
	w->state = ret ? "firmware loaded, start failed"
		       : "firmware started (user space takes over: /dev/wcn)";
out:
	release_firmware(fw);
	return ret;
}

static int wcn_func_setup(struct wcn *w)
{
	int ret;
	u8 v;

	sdio_claim_host(w->func);
	ret = sdio_enable_func(w->func);
	if (!ret)
		ret = sdio_set_block_size(w->func, 512);
	if (!ret) {
		v = sdio_f0_readb(w->func, F0_INT_CTRL, &ret);
		if (!ret)
			sdio_f0_writeb(w->func, v | 3, F0_INT_CTRL, &ret);
	}
	sdio_release_host(w->func);
	return ret;
}

static void wcn_work(struct work_struct *work)
{
	struct wcn *w = container_of(work, struct wcn, work);
	struct device *dev = &w->func->dev;
	int ret;

	mutex_lock(&w->io);
	ret = wcn_func_setup(w);
	if (ret) {
		dev_err(dev, "function 1 set-up failed: %d\n", ret);
		w->state = "SDIO set-up failed";
		goto out;
	}

	ret = wcn_read32(w, REG_CHIP_ID, &w->chip_id);
	if (ret) {
		dev_err(dev, "chip id read failed: %d\n", ret);
		w->state = "chip id read failed";
		goto out;
	}
	dev_info(dev, "Marlin2 chip id %08x\n", w->chip_id);
	w->state = "chip found";
	if (start)
		wcn_load(w, true);
out:
	mutex_unlock(&w->io);
}

/* ---- GPIO (chip interrupt, power pins) ---- */

static void __iomem *wcn_bank(struct wcn *w, unsigned int gpio)
{
	return w->gpio + (gpio >> 4) * GPIO_BANK;
}

static void wcn_gpio_out(struct wcn *w, unsigned int gpio, bool level)
{
	void __iomem *bank = wcn_bank(w, gpio);
	u32 bit = BIT(gpio & 15);

	writel_relaxed(readl_relaxed(bank + GPIO_DMSK) | bit, bank + GPIO_DMSK);
	writel_relaxed(readl_relaxed(bank + GPIO_DIR) | bit, bank + GPIO_DIR);
	writel_relaxed(readl_relaxed(bank + GPIO_INEN) & ~bit, bank + GPIO_INEN);
	if (level)
		writel_relaxed(readl_relaxed(bank + GPIO_DATA) | bit, bank + GPIO_DATA);
	else
		writel_relaxed(readl_relaxed(bank + GPIO_DATA) & ~bit, bank + GPIO_DATA);
}

static int wcn_gpio_map(struct wcn *w)
{
	if (!w->gpio)
		w->gpio = devm_ioremap(&w->func->dev, GPIO_PHYS, 0x400);
	return w->gpio ? 0 : -ENOMEM;
}

static irqreturn_t wcn_irq(int irq, void *data)
{
	struct wcn *w = data;
	void __iomem *bank = wcn_bank(w, WCN_GPIO_INT);
	u32 bit = BIT(WCN_GPIO_INT & 15);
	unsigned long flags;

	if (!(readl_relaxed(bank + GPIO_MIS) & bit))
		return IRQ_NONE;	/* another line of the shared GPIO interrupt */
	spin_lock_irqsave(&w->irq_lock, flags);
	writel_relaxed(readl_relaxed(bank + GPIO_IE) & ~bit, bank + GPIO_IE);
	writel_relaxed(bit, bank + GPIO_IC);	/* edge status; a level stays until the chip drops it */
	w->events++;
	w->events_total++;
	spin_unlock_irqrestore(&w->irq_lock, flags);
	wake_up_interruptible(&w->wq);
	return IRQ_HANDLED;
}

static void wcn_irq_arm(struct wcn *w)
{
	void __iomem *bank = wcn_bank(w, WCN_GPIO_INT);
	u32 bit = BIT(WCN_GPIO_INT & 15);
	unsigned long flags;

	if (!w->gpio || !w->irq_mode)
		return;
	spin_lock_irqsave(&w->irq_lock, flags);
	writel_relaxed(bit, bank + GPIO_IC);
	writel_relaxed(readl_relaxed(bank + GPIO_IE) | bit, bank + GPIO_IE);
	spin_unlock_irqrestore(&w->irq_lock, flags);
}

static int wcn_irq_config(struct wcn *w, u32 mode)
{
	void __iomem *bank;
	u32 bit = BIT(WCN_GPIO_INT & 15), v;
	unsigned long flags;
	int ret;

	if (mode > WCN_IRQ_FALLING)
		return -EINVAL;
	ret = wcn_gpio_map(w);
	if (ret)
		return ret;
	bank = wcn_bank(w, WCN_GPIO_INT);
	spin_lock_irqsave(&w->irq_lock, flags);
	writel_relaxed(readl_relaxed(bank + GPIO_IE) & ~bit, bank + GPIO_IE);
	spin_unlock_irqrestore(&w->irq_lock, flags);
	w->irq_mode = mode;
	if (!mode)
		return 0;

	/* an input with the pad enabled, as the stock GPIO_SetDirection does */
	writel_relaxed(readl_relaxed(bank + GPIO_DMSK) | bit, bank + GPIO_DMSK);
	writel_relaxed(readl_relaxed(bank + GPIO_DIR) & ~bit, bank + GPIO_DIR);
	writel_relaxed(readl_relaxed(bank + GPIO_INEN) | bit, bank + GPIO_INEN);
	/* sense */
	v = readl_relaxed(bank + GPIO_IS);
	writel_relaxed(mode <= WCN_IRQ_LEVEL_LOW ? v | bit : v & ~bit, bank + GPIO_IS);
	writel_relaxed(readl_relaxed(bank + GPIO_IBE) & ~bit, bank + GPIO_IBE);
	v = readl_relaxed(bank + GPIO_IEV);
	writel_relaxed(mode == WCN_IRQ_LEVEL_HIGH || mode == WCN_IRQ_RISING ? v | bit : v & ~bit,
		       bank + GPIO_IEV);

	if (!w->irq_ok) {
		int i;

		if (w->irq <= 0)
			return -ENXIO;
		/* the GPIO block's interrupt is shared: do not take it if another
		 * line holds it asserted (nothing would ever clear that) */
		for (i = 0; i < 8; i++) {
			u32 m = readl_relaxed(w->gpio + i * GPIO_BANK + GPIO_MIS);

			if (i == (WCN_GPIO_INT >> 4))
				m &= ~bit;
			if (m) {
				dev_warn(&w->func->dev, "gpio bank %d has interrupts pending (%08x), not requesting the line\n",
					 i, m);
				return -EBUSY;
			}
		}
		ret = request_irq(w->irq, wcn_irq, IRQF_SHARED, "wcn", w);
		if (ret)
			return ret;
		w->irq_ok = true;
	}
	wcn_irq_arm(w);
	return 0;
}

/* ---- chip power ---- */

/* Stock power-up pulses (docs/45), then a new card start through the MMC core. */
static int wcn_power(struct wcn *w, u32 how)
{
	int ret;

	ret = wcn_gpio_map(w);
	if (ret)
		return ret;
	if (how == WCN_POWER_OFF) {
		wcn_gpio_out(w, WCN_GPIO_RESET, 0);
		wcn_gpio_out(w, WCN_GPIO_CHIP_EN, 0);
		w->cpu_running = false;
		w->state = "chip powered off by /dev/wcn";
		return 0;
	}
	w->cpu_running = false;
	w->fw_size = 0;
	wcn_gpio_out(w, WCN_GPIO_CHIP_EN, 0);
	msleep(100);
	wcn_gpio_out(w, WCN_GPIO_CHIP_EN, 1);
	wcn_gpio_out(w, WCN_GPIO_RESET, 0);
	wcn_gpio_out(w, WCN_GPIO_CHIP_EN, 0);
	msleep(100);
	wcn_gpio_out(w, WCN_GPIO_CHIP_EN, 1);
	usleep_range(2000, 3000);
	wcn_gpio_out(w, WCN_GPIO_RESET, 0);
	usleep_range(2000, 3000);
	wcn_gpio_out(w, WCN_GPIO_RESET, 1);
	usleep_range(2000, 3000);
	msleep(20);

	sdio_claim_host(w->func);
	ret = mmc_hw_reset(w->func->card);	/* CMD5 ... CMD7, bus width, clock */
	sdio_release_host(w->func);
	if (ret < 0) {
		w->state = "power cycle: SDIO re-init failed";
		return ret;
	}
	ret = wcn_func_setup(w);
	if (ret) {
		w->state = "power cycle: function 1 set-up failed";
		return ret;
	}
	ret = wcn_read32(w, REG_CHIP_ID, &w->chip_id);
	w->state = ret ? "power cycle: chip id read failed" : "powered, no firmware";
	return ret;
}

/* ---- /dev/wcn ---- */

static int wcn_io_cmd52(struct wcn *w, struct wcn_cmd52 *c)
{
	int ret = 0;

	if (c->addr > 0x1ffff || c->func > 1)
		return -EINVAL;
	sdio_claim_host(w->func);
	if (c->func == 0) {
		if (c->write)
			sdio_f0_writeb(w->func, c->val, c->addr, &ret);
		else
			c->val = sdio_f0_readb(w->func, c->addr, &ret);
	} else if (c->write) {
		sdio_writeb(w->func, c->val, c->addr, &ret);
	} else {
		c->val = sdio_readb(w->func, c->addr, &ret);
	}
	sdio_release_host(w->func);
	return ret;
}

/* function 0 has no sdio_func of its own: straight to the MMC core */
int mmc_io_rw_extended(struct mmc_card *card, int write, unsigned int fn,
		       unsigned int addr, int incr_addr, u8 *buf,
		       unsigned int blocks, unsigned int blksz);

static int wcn_io_cmd53(struct wcn *w, struct wcn_cmd53 *c)
{
	int ret = 0;

	if (c->addr > 0x1ffff || c->func > 1 || !c->len || c->len > WCN_IO_MAX)
		return -EINVAL;
	if (c->func == 0 && c->len > 512)
		return -EINVAL;
	if (c->write && copy_from_user(w->buf, u64_to_user_ptr(c->buf), c->len))
		return -EFAULT;
	sdio_claim_host(w->func);
	if (c->func == 0) {
#ifdef MODULE
		ret = -EOPNOTSUPP;
#else
		ret = mmc_io_rw_extended(w->func->card, c->write, 0, c->addr,
					 c->incr, w->buf, 0, c->len);
#endif
	} else if (c->write) {
		ret = c->incr ? sdio_memcpy_toio(w->func, c->addr, w->buf, c->len)
			      : sdio_writesb(w->func, c->addr, w->buf, c->len);
	} else {
		ret = c->incr ? sdio_memcpy_fromio(w->func, w->buf, c->addr, c->len)
			      : sdio_readsb(w->func, w->buf, c->addr, c->len);
	}
	sdio_release_host(w->func);
	if (!ret && !c->write && copy_to_user(u64_to_user_ptr(c->buf), w->buf, c->len))
		ret = -EFAULT;
	return ret;
}

static int wcn_io_dt(struct wcn *w, struct wcn_dt *d)
{
	int ret;

	if (!d->len || d->len > WCN_IO_MAX)
		return -EINVAL;
	if (d->write) {
		if (copy_from_user(w->buf, u64_to_user_ptr(d->buf), d->len))
			return -EFAULT;
		sdio_claim_host(w->func);
		ret = wcn_set_addr(w, d->addr);
		if (!ret)
			ret = sdio_memcpy_toio(w->func, F1_DT_ADDR, w->buf, d->len);
		sdio_release_host(w->func);
		return ret;
	}
	sdio_claim_host(w->func);
	ret = wcn_set_addr(w, d->addr);
	if (!ret)
		ret = sdio_memcpy_fromio(w->func, w->buf, F1_DT_ADDR, d->len);
	sdio_release_host(w->func);
	if (!ret && copy_to_user(u64_to_user_ptr(d->buf), w->buf, d->len))
		ret = -EFAULT;
	return ret;
}

static int wcn_io_pt(struct wcn *w, struct wcn_pt *p)
{
	u32 n;
	int ret;

	if (!p->len || p->len > WCN_IO_MAX)
		return -EINVAL;
	if (p->write) {
		n = round_up(p->len, 512);
		if (n > WCN_IO_MAX)
			return -EINVAL;
		memset(w->buf, 0, n);
		if (copy_from_user(w->buf, u64_to_user_ptr(p->buf), p->len))
			return -EFAULT;
		sdio_claim_host(w->func);
		ret = sdio_writesb(w->func, F1_PT_ADDR, w->buf, n);
		sdio_release_host(w->func);
		return ret;
	}
	if (p->len % 512)
		return -EINVAL;
	sdio_claim_host(w->func);
	ret = sdio_readsb(w->func, w->buf, F1_PT_ADDR, p->len);
	sdio_release_host(w->func);
	if (!ret && copy_to_user(u64_to_user_ptr(p->buf), w->buf, p->len))
		ret = -EFAULT;
	return ret;
}

static int wcn_io_pin(struct wcn *w, struct wcn_pin *p)
{
	void __iomem *bank;
	u32 bit = BIT(WCN_GPIO_INT & 15), other = 0;
	unsigned long flags;
	int i, ret = wcn_gpio_map(w);

	if (ret)
		return ret;
	bank = wcn_bank(w, WCN_GPIO_INT);
	p->level = !!(readl_relaxed(bank + GPIO_DATA) & bit);
	p->ris = !!(readl_relaxed(bank + GPIO_RIS) & bit);
	p->mis = !!(readl_relaxed(bank + GPIO_MIS) & bit);
	p->ie = !!(readl_relaxed(bank + GPIO_IE) & bit);
	for (i = 0; i < 8; i++) {
		u32 m = readl_relaxed(w->gpio + i * GPIO_BANK + GPIO_MIS);

		if (i == (WCN_GPIO_INT >> 4))
			m &= ~bit;
		other |= m;
	}
	p->others = other;
	spin_lock_irqsave(&w->irq_lock, flags);
	p->events = w->events_total;
	spin_unlock_irqrestore(&w->irq_lock, flags);
	p->mode = w->irq_mode;
	p->irq_ok = w->irq_ok;
	return 0;
}

static long wcn_ioctl(struct file *f, unsigned int cmd, unsigned long arg)
{
	struct wcn *w = wcn_dev;
	void __user *up = (void __user *)arg;
	union {
		struct wcn_cmd52 c52;
		struct wcn_cmd53 c53;
		struct wcn_dt dt;
		struct wcn_pt pt;
		struct wcn_pin pin;
		struct wcn_info info;
	} u;
	u32 v;
	long ret;

	if (!w)
		return -ENODEV;
	if (_IOC_TYPE(cmd) != WCN_IOC_MAGIC)
		return -ENOTTY;
	if ((_IOC_DIR(cmd) & _IOC_WRITE) && _IOC_SIZE(cmd) > sizeof(u))
		return -EINVAL;
	if (_IOC_DIR(cmd) & _IOC_WRITE) {
		if (copy_from_user(&u, up, _IOC_SIZE(cmd)))
			return -EFAULT;
	} else {
		memset(&u, 0, sizeof(u));
	}

	if (mutex_lock_interruptible(&w->io))
		return -ERESTARTSYS;
	switch (cmd) {
	case WCN_IOC_CMD52:
		ret = wcn_io_cmd52(w, &u.c52);
		break;
	case WCN_IOC_CMD53:
		ret = wcn_io_cmd53(w, &u.c53);
		break;
	case WCN_IOC_DT:
		ret = wcn_io_dt(w, &u.dt);
		break;
	case WCN_IOC_PT:
		ret = wcn_io_pt(w, &u.pt);
		break;
	case WCN_IOC_IRQ:
		memcpy(&v, &u, sizeof(v));
		ret = wcn_irq_config(w, v);
		break;
	case WCN_IOC_IRQ_ARM:
		wcn_irq_arm(w);
		ret = 0;
		break;
	case WCN_IOC_PIN:
		ret = wcn_io_pin(w, &u.pin);
		break;
	case WCN_IOC_CPU:
		memcpy(&v, &u, sizeof(v));
		ret = wcn_cpu_hold(w, !v);
		break;
	case WCN_IOC_RELOAD:
		memcpy(&v, &u, sizeof(v));
		ret = wcn_cpu_hold(w, true);
		if (!ret)
			ret = wcn_load(w, v & WCN_RELOAD_START);
		break;
	case WCN_IOC_POWER:
		memcpy(&v, &u, sizeof(v));
		ret = v > WCN_POWER_CYCLE ? -EINVAL : wcn_power(w, v);
		break;
	case WCN_IOC_INFO:
		u.info.chip_id = w->chip_id;
		u.info.fw_size = w->fw_size;
		u.info.cpu_running = w->cpu_running;
		u.info.version = 1;
		strscpy(u.info.state, w->state, sizeof(u.info.state));
		ret = 0;
		break;
	default:
		ret = -ENOTTY;
	}
	mutex_unlock(&w->io);

	if (!ret && (_IOC_DIR(cmd) & _IOC_READ) &&
	    (cmd == WCN_IOC_CMD52 || cmd == WCN_IOC_PIN || cmd == WCN_IOC_INFO) &&
	    copy_to_user(up, &u, _IOC_SIZE(cmd)))
		ret = -EFAULT;
	return ret;
}

static ssize_t wcn_read(struct file *f, char __user *ubuf, size_t len, loff_t *off)
{
	struct wcn *w = wcn_dev;
	unsigned long flags;
	u32 n;

	if (!w)
		return -ENODEV;
	if (len < sizeof(n))
		return -EINVAL;
	for (;;) {
		spin_lock_irqsave(&w->irq_lock, flags);
		n = w->events;
		w->events = 0;
		spin_unlock_irqrestore(&w->irq_lock, flags);
		if (n)
			break;
		if (f->f_flags & O_NONBLOCK)
			return -EAGAIN;
		if (wait_event_interruptible(w->wq, READ_ONCE(w->events)))
			return -ERESTARTSYS;
	}
	if (copy_to_user(ubuf, &n, sizeof(n)))
		return -EFAULT;
	return sizeof(n);
}

static __poll_t wcn_poll(struct file *f, poll_table *wait)
{
	struct wcn *w = wcn_dev;

	if (!w)
		return EPOLLERR;
	poll_wait(f, &w->wq, wait);
	return READ_ONCE(w->events) ? EPOLLIN | EPOLLRDNORM : 0;
}

static const struct file_operations wcn_fops = {
	.owner = THIS_MODULE,
	.unlocked_ioctl = wcn_ioctl,
	.compat_ioctl = compat_ptr_ioctl,
	.read = wcn_read,
	.poll = wcn_poll,
	.llseek = noop_llseek,
};

static ssize_t chip_id_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct wcn *w = dev_get_drvdata(dev);

	return sysfs_emit(buf, "%08x\n", w->chip_id);
}
static DEVICE_ATTR_RO(chip_id);

static ssize_t state_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct wcn *w = dev_get_drvdata(dev);

	return sysfs_emit(buf, "%s\n", w->state);
}
static DEVICE_ATTR_RO(state);

static struct attribute *wcn_attrs[] = {
	&dev_attr_chip_id.attr,
	&dev_attr_state.attr,
	NULL
};
ATTRIBUTE_GROUPS(wcn);

static int wcn_probe(struct sdio_func *func, const struct sdio_device_id *id)
{
	struct device *host = mmc_dev(func->card->host);
	struct wcn *w;
	int ret;

	/* any SDIO card matches the table: take only the chip on SDIO1 */
	if (!host->of_node ||
	    !of_device_is_compatible(host->of_node, "itel,ums9117-sdio-wcn"))
		return -ENODEV;
	dev_info(&func->dev, "SDIO function %u, vendor %04x device %04x class %02x\n",
		 func->num, func->vendor, func->device, func->class);
	if (func->num != 1)
		return -ENODEV;

	w = devm_kzalloc(&func->dev, sizeof(*w), GFP_KERNEL);
	if (!w)
		return -ENOMEM;
	w->buf = devm_kmalloc(&func->dev, WCN_CHUNK, GFP_KERNEL);
	if (!w->buf)
		return -ENOMEM;
	w->func = func;
	w->state = "starting";
	mutex_init(&w->io);
	spin_lock_init(&w->irq_lock);
	init_waitqueue_head(&w->wq);
	w->irq = of_irq_get(host->of_node, 1);	/* the GPIO block, 2nd interrupt of the node */
	if (w->irq < 0)
		w->irq = 0;
	INIT_WORK(&w->work, wcn_work);
	sdio_set_drvdata(func, w);
	/* the address registers are outside the range Linux lets a driver write */
	func->card->quirks |= MMC_QUIRK_LENIENT_FN0;

	w->misc.minor = MISC_DYNAMIC_MINOR;
	w->misc.name = "wcn";
	w->misc.fops = &wcn_fops;
	w->misc.mode = 0600;
	ret = misc_register(&w->misc);
	if (ret)
		dev_warn(&func->dev, "no /dev/wcn: %d\n", ret);
	else
		wcn_dev = w;
	schedule_work(&w->work);
	return 0;
}

static void wcn_remove(struct sdio_func *func)
{
	struct wcn *w = sdio_get_drvdata(func);

	if (wcn_dev == w) {
		misc_deregister(&w->misc);
		wcn_dev = NULL;
	}
	if (w->irq_ok)
		free_irq(w->irq, w);
	cancel_work_sync(&w->work);
	sdio_claim_host(func);
	sdio_disable_func(func);
	sdio_release_host(func);
}

static const struct sdio_device_id wcn_ids[] = {
	{ SDIO_DEVICE(SDIO_ANY_ID, SDIO_ANY_ID) },
	{ }
};
MODULE_DEVICE_TABLE(sdio, wcn_ids);

static struct sdio_driver wcn_driver = {
	.name = "ums9117-wcn",
	.id_table = wcn_ids,
	.probe = wcn_probe,
	.remove = wcn_remove,
	.drv = {
		.dev_groups = wcn_groups,
	},
};
module_sdio_driver(wcn_driver);

MODULE_DESCRIPTION("itel IT9220 Marlin2 (Wi-Fi/BT/FM) bring-up over SDIO1 and /dev/wcn");
MODULE_FIRMWARE(WCN_FIRMWARE);
MODULE_LICENSE("GPL");
