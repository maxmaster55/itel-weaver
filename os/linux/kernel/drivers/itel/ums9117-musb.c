// SPDX-License-Identifier: GPL-2.0-only
/*
 * USB device port of the itel IT9220 (Unisoc UMS9117): glue for the
 * Mentor MUSB core at 0x20200000 (drivers/usb/musb), peripheral only, PIO.
 *
 * The power-up is the stock kernel's plug-in path, read from its KernelImg
 * (docs/linux.md has the addresses of the stock code):
 *
 *   AHB_EB bit 4 on (0x20e01000 = 0x10), 10 ms
 *   AHB_RST bits 4..6 pulsed (0x20e01004 = 0x70, 10 ms, 0x20e02004 = 0x70)
 *   0x402e10b0 = 0x800, 0x40431024 = 0x200, 0x40431018 = 0x08000000
 *   0x20e03024 |= 0x01400000, 0x20e03028 |= 0x60000000, 0x20e03030 = 0x17c0
 *   PHY out of power-down (0x402e2024 = 0x30000, 0x403e2010 = 1), 5 ms
 *   PMIC LDO "vddusb" off (ADI 0x40608d30 bit 0 set), 10 ms, on (cleared)
 *
 * Stock then writes POWER = 0x60 (SOFTCONN | HSENAB), INTRUSBE = 0xf7 and
 * INTRTXE = 1, which is what the musb core does when a gadget connects.
 *
 * Any access to the MUSB registers while AHB_EB bit 4 is clear aborts the
 * CPU (docs/boot-flash-recovery.md). So the clock is switched on in probe, before the musb-hdrc
 * device exists, it is read back before the core may touch a register, and
 * it is only switched off after that device is gone. It stays on while the
 * driver is bound, cable or not.
 *
 * Stock moves bulk data with Unisoc's own DMA (0x20201be0 + channel * 32)
 * and only reads the EP0 FIFO by hand, one byte at a time. Here everything
 * goes through the FIFOs, and with byte accesses only, the one width stock
 * is known to use.
 */
#include <linux/delay.h>
#include <linux/hrtimer.h>
#include <linux/interrupt.h>
#include <linux/io.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/platform_device.h>
#include <linux/usb/musb.h>

#include "../usb/musb/musb_core.h"
#include "ums9117-adi.h"

/* AHB block (0x20e00000): +0x1000 sets bits, +0x2000 clears them */
#define AHB_EB			0x0000
#define AHB_RST			0x0004
#define AHB_SET			0x1000
#define AHB_CLR			0x2000
#define AHB_EB_USB		0x10
#define AHB_RST_USB		0x70
#define AHB_OTG_PHY_TUNE	0x3024
#define AHB_OTG_PHY_TUNE_BITS	0x01400000
#define AHB_OTG_PHY_TEST	0x3028
#define AHB_OTG_PHY_TEST_BITS	0x60000000
#define AHB_OTG_CTRL0		0x3030
#define AHB_OTG_CTRL0_VAL	0x17c0

/* AON APB block (0x402e0000), same set/clear aliases */
#define AON_PWR_CTRL		0x0024
#define AON_PWR_CTRL_PHY_PD	0x30000
#define AON_EB2			0x00b0
#define AON_EB2_USB		0x800

/* two more set/clear blocks stock writes; their names are not known */
#define G43_REG18		0x0018		/* 0x40430018 */
#define G43_REG18_USB		0x08000000
#define G43_REG24		0x0024		/* 0x40430024 */
#define G43_REG24_USB		0x200
#define G3E_REG10		0x0010		/* 0x403e0010 */
#define G3E_REG10_PHY_PD	1

/* PMIC, by ADI alias */
#define PMIC_LDO_USB_PD		0x40608d30u	/* bit 0 set = vddusb off */
#define PMIC_CHG_STATUS		0x40608e14u	/* bit 3 = charger/VBUS in */

enum { R_MUSB, R_AHB, R_AON, R_G43, R_G3E, R_ADI, R_COUNT };

struct umusb {
	struct device *dev;
	struct platform_device *musb;
	void __iomem *ahb, *aon, *g43, *g3e;
	struct ums9117_adi adi;
	bool on;
	struct musb *core;		/* set by umusb_init, cleared by umusb_exit */
	struct hrtimer poll;
	unsigned long poll_until;	/* jiffies deadline for 1 ms IN-completion poll */
};

static bool umusb_clocked(struct umusb *u)
{
	return readl(u->ahb + AHB_EB) & AHB_EB_USB;
}

/* stock sub_80f4f0ec without its last call (the MUSB register writes) */
static int umusb_power_on(struct umusb *u)
{
	u32 v;

	writel(AHB_EB_USB, u->ahb + AHB_SET + AHB_EB);
	usleep_range(10000, 11000);
	writel(AHB_RST_USB, u->ahb + AHB_SET + AHB_RST);
	usleep_range(10000, 11000);
	writel(AHB_RST_USB, u->ahb + AHB_CLR + AHB_RST);

	writel(AON_EB2_USB, u->aon + AHB_SET + AON_EB2);
	writel(G43_REG24_USB, u->g43 + AHB_SET + G43_REG24);
	writel(G43_REG18_USB, u->g43 + AHB_SET + G43_REG18);
	v = readl(u->ahb + AHB_OTG_PHY_TUNE);
	writel(v | AHB_OTG_PHY_TUNE_BITS, u->ahb + AHB_OTG_PHY_TUNE);
	v = readl(u->ahb + AHB_OTG_PHY_TEST);
	writel(v | AHB_OTG_PHY_TEST_BITS, u->ahb + AHB_OTG_PHY_TEST);
	writew(AHB_OTG_CTRL0_VAL, u->ahb + AHB_OTG_CTRL0);
	writel(AON_PWR_CTRL_PHY_PD, u->aon + AHB_CLR + AON_PWR_CTRL);
	writel(G3E_REG10_PHY_PD, u->g3e + AHB_CLR + G3E_REG10);
	usleep_range(5000, 6000);

	/* the 3.3 V supply of the PHY: off, 10 ms, on */
	ums9117_adi_update(&u->adi, PMIC_LDO_USB_PD, 0, 1);
	usleep_range(10000, 11000);
	if (ums9117_adi_update(&u->adi, PMIC_LDO_USB_PD, 1, 0))
		dev_warn(u->dev, "PMIC not answering, vddusb may be off\n");
	usleep_range(10000, 11000);	/* not in stock: let the supply settle */

	if (!umusb_clocked(u)) {
		dev_err(u->dev, "USB clock did not switch on (AHB_EB %08x)\n",
			readl(u->ahb + AHB_EB));
		return -EIO;
	}
	WRITE_ONCE(u->on, true);
	return 0;
}

/* stock unplug path: sub_80f40e82, then sub_80f40146 */
static void umusb_power_off(struct umusb *u)
{
	u32 v;

	WRITE_ONCE(u->on, false);
	writel(AON_PWR_CTRL_PHY_PD, u->aon + AHB_SET + AON_PWR_CTRL);
	writel(G3E_REG10_PHY_PD, u->g3e + AHB_SET + G3E_REG10);
	writel(AHB_EB_USB, u->ahb + AHB_CLR + AHB_EB);
	v = readl(u->ahb + AHB_OTG_PHY_TUNE);
	writel(v & ~AHB_OTG_PHY_TUNE_BITS, u->ahb + AHB_OTG_PHY_TUNE);
	v = readl(u->ahb + AHB_OTG_PHY_TEST);
	writel(v & ~AHB_OTG_PHY_TEST_BITS, u->ahb + AHB_OTG_PHY_TEST);
	ums9117_adi_update(&u->adi, PMIC_LDO_USB_PD, 0, 1);
}

/*
 * On the phone, a finished IN packet often raises no interrupt: the next
 * bytes of the serial console only came out when the PC sent something,
 * since every interrupt reads INTRTX too. Until the cause is known, the
 * status registers are also polled once a millisecond while a USB host
 * connection is active, which completes those transfers in time. The
 * registers are read-to-clear, so the poll and the real interrupt never
 * handle the same event twice. When no gadget is connected, or the link is
 * suspended or disconnected (including unplugged / wall charger), the timer
 * stays stopped so it does not wake the CPU 1000 times a second.
 */
#define UMUSB_POLL_NS		(1000 * 1000)
#define UMUSB_POLL_WINDOW_MS	100

static bool umusb_should_poll(struct umusb *u, struct musb *musb)
{
	return READ_ONCE(u->on) && musb && musb->is_initialized &&
	       musb->softconnect &&
	       time_before(jiffies, READ_ONCE(u->poll_until));
}

static void umusb_kick_poll(struct umusb *u, struct musb *musb)
{
	if (!READ_ONCE(u->on) || !musb || !musb->is_initialized || !musb->softconnect)
		return;
	WRITE_ONCE(u->poll_until, jiffies + msecs_to_jiffies(UMUSB_POLL_WINDOW_MS));
	if (READ_ONCE(u->core) == musb && !hrtimer_active(&u->poll))
		hrtimer_start(&u->poll, ns_to_ktime(UMUSB_POLL_NS),
			      HRTIMER_MODE_REL);
}

static irqreturn_t umusb_interrupt(int irq, void *hci)
{
	struct musb *musb = hci;
	struct umusb *u = dev_get_drvdata(musb->controller->parent);
	irqreturn_t ret = IRQ_NONE;
	unsigned long flags;
	bool had_event;

	spin_lock_irqsave(&musb->lock, flags);
	musb->int_usb = musb_readb(musb->mregs, MUSB_INTRUSB);
	musb->int_tx = musb_readw(musb->mregs, MUSB_INTRTX);
	musb->int_rx = musb_readw(musb->mregs, MUSB_INTRRX);
	/* device only: the core must never start a host session */
	musb->int_usb &= MUSB_INTR_SUSPEND | MUSB_INTR_RESUME |
			 MUSB_INTR_RESET | MUSB_INTR_SOF |
			 MUSB_INTR_DISCONNECT;
	had_event = musb->int_usb || musb->int_tx || musb->int_rx;
	if (had_event)
		ret = musb_interrupt(musb);
	spin_unlock_irqrestore(&musb->lock, flags);
	if (had_event)
		umusb_kick_poll(u, musb);
	return ret;
}

static enum hrtimer_restart umusb_poll(struct hrtimer *t)
{
	struct umusb *u = container_of(t, struct umusb, poll);
	struct musb *musb = READ_ONCE(u->core);

	if (!musb || !READ_ONCE(u->on) || !musb->is_initialized)
		return HRTIMER_NORESTART;
	umusb_interrupt(0, musb);
	if (!umusb_should_poll(u, musb))
		return HRTIMER_NORESTART;
	hrtimer_forward_now(t, ns_to_ktime(UMUSB_POLL_NS));
	return HRTIMER_RESTART;
}

/*
 * Measured on the phone (image 13a79c98, CDC ACM, one packet per length):
 * read byte by byte, a packet whose length is 2 or 3 mod 4 comes out with
 * its LAST byte wrong (a stale FIFO byte); lengths 0 or 1 mod 4 are always
 * right. So the FIFO hands out a final partial word of 2 or 3 bytes wrongly
 * to byte reads. The same fault broke CDC ECM (UDP: last byte 0x0a read as
 * 0x74, ICMP checksum errors, ARP requests never answered).
 *
 * tail_mode picks how such a tail is read (writable at run time so one
 * image can test all three): 0 = bytes (the old way), 1 = one 32-bit read,
 * 2 = a 16-bit read then a byte. Whole words and a 1-byte tail stay byte
 * reads, which the phone showed correct.
 */
static int tail_mode = 1;
module_param(tail_mode, int, 0644);
MODULE_PARM_DESC(tail_mode, "RX FIFO tail of 2-3 bytes: 0 bytes, 1 word, 2 half+byte");

static void umusb_read_fifo(struct musb_hw_ep *hw_ep, u16 len, u8 *dst)
{
	u16 head = len & ~3u, tail = len & 3u;
	u32 w;

	ioread8_rep(hw_ep->fifo, dst, head);
	dst += head;
	if (tail < 2 || tail_mode == 0) {
		ioread8_rep(hw_ep->fifo, dst, tail);
		return;
	}
	if (tail_mode == 2) {
		w = ioread16(hw_ep->fifo);
		dst[0] = w;
		dst[1] = w >> 8;
		if (tail == 3)
			dst[2] = ioread8(hw_ep->fifo);
		return;
	}
	w = ioread32(hw_ep->fifo);
	dst[0] = w;
	dst[1] = w >> 8;
	if (tail == 3)
		dst[2] = w >> 16;
}

static void umusb_write_fifo(struct musb_hw_ep *hw_ep, u16 len, const u8 *src)
{
	struct musb *musb = hw_ep->musb;
	struct umusb *u = dev_get_drvdata(musb->controller->parent);

	iowrite8_rep(hw_ep->fifo, src, len);
	umusb_kick_poll(u, musb);
}

static void umusb_disable(struct musb *musb)
{
	struct umusb *u = dev_get_drvdata(musb->controller->parent);

	hrtimer_try_to_cancel(&u->poll);
}

static int umusb_init(struct musb *musb)
{
	struct umusb *u = dev_get_drvdata(musb->controller->parent);

	/* the core reads registers right after this: never with the clock off */
	if (!u->on || !umusb_clocked(u)) {
		dev_err(u->dev, "USB clock is off, not touching the controller\n");
		return -EIO;
	}
	/* stock programs TXFIFOSZ/TXFIFOADD itself: the FIFOs are dynamic */
	musb->dyn_fifo = true;
	musb->isr = umusb_interrupt;
	WRITE_ONCE(u->core, musb);
	dev_info(u->dev, "MUSB on: AHB_EB %08x, POWER %02x, DEVCTL %02x\n",
		 readl(u->ahb + AHB_EB), musb_readb(musb->mregs, MUSB_POWER),
		 musb_readb(musb->mregs, MUSB_DEVCTL));
	return 0;
}

static int umusb_exit(struct musb *musb)
{
	struct umusb *u = dev_get_drvdata(musb->controller->parent);

	WRITE_ONCE(u->core, NULL);
	hrtimer_cancel(&u->poll);
	return 0;
}

/*
 * Stock puts endpoint n's FIFOs at n * 1024 (TX) and n * 1024 + 512 (RX),
 * 512 bytes each, for endpoints up to 11: at least 23 KiB of FIFO RAM,
 * hence ram_bits 13 (32 KiB). The core packs this table from offset 64.
 *
 * Each endpoint works in one direction only (FIFO_RXTX: the core marks it
 * shared and lets a function use it either way, never both). On the phone,
 * endpoint 1 carrying both CDC ECM bulk IN and bulk OUT received damaged
 * data (ICMP checksum errors, ARP requests from the PC never answered),
 * while endpoints used one way worked; os/usbdbg, proven on the phone, also
 * keeps IN and OUT on separate endpoints. CDC ACM + CDC ECM need six:
 * two interrupt IN, two bulk IN, two bulk OUT; mass storage (two bulk) or
 * a keyboard and a mouse (two interrupt IN) come on top (usbmode), so all
 * eleven stock endpoints are offered.
 */
static struct musb_fifo_cfg umusb_fifo_cfg[] = {
	{ .hw_ep_num = 1, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 2, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 3, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 4, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 5, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 6, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 7, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 8, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 9, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 10, .style = FIFO_RXTX, .maxpacket = 512, },
	{ .hw_ep_num = 11, .style = FIFO_RXTX, .maxpacket = 512, },
};

static const struct musb_hdrc_config umusb_config = {
	.multipoint	= false,
	.num_eps	= 16,
	.ram_bits	= 13,
	.fifo_cfg	= umusb_fifo_cfg,
	.fifo_cfg_size	= ARRAY_SIZE(umusb_fifo_cfg),
};

static const struct musb_platform_ops umusb_ops = {
	.init		= umusb_init,
	.exit		= umusb_exit,
	.disable	= umusb_disable,
	.read_fifo	= umusb_read_fifo,
	.write_fifo	= umusb_write_fifo,
};

static const struct musb_hdrc_platform_data umusb_pdata = {
	.mode		= MUSB_PERIPHERAL,
	.config		= &umusb_config,
	.platform_ops	= &umusb_ops,
};

/* plain ioremap, no request: these blocks are shared with other drivers */
static void __iomem *umusb_map(struct platform_device *pdev, int i)
{
	struct resource *r = platform_get_resource(pdev, IORESOURCE_MEM, i);

	if (!r)
		return NULL;
	return devm_ioremap(&pdev->dev, r->start, resource_size(r));
}

static int umusb_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct resource res[2] = {};
	struct resource *mem;
	struct umusb *u;
	int irq, ret;
	u32 chg;

	u = devm_kzalloc(dev, sizeof(*u), GFP_KERNEL);
	if (!u)
		return -ENOMEM;
	u->dev = dev;
	mem = platform_get_resource(pdev, IORESOURCE_MEM, R_MUSB);
	irq = platform_get_irq(pdev, 0);
	if (irq < 0)
		return irq;
	u->ahb = umusb_map(pdev, R_AHB);
	u->aon = umusb_map(pdev, R_AON);
	u->g43 = umusb_map(pdev, R_G43);
	u->g3e = umusb_map(pdev, R_G3E);
	u->adi.base = umusb_map(pdev, R_ADI);
	if (!mem || !u->ahb || !u->aon || !u->g43 || !u->g3e || !u->adi.base)
		return -ENOMEM;
	platform_set_drvdata(pdev, u);
	hrtimer_init(&u->poll, CLOCK_MONOTONIC, HRTIMER_MODE_REL);
	u->poll.function = umusb_poll;

	ret = umusb_power_on(u);
	if (ret)
		goto err_off;
	if (ums9117_adi_read_checked(&u->adi, PMIC_CHG_STATUS, &chg))
		dev_info(dev, "cable state unknown (%lu ADI timeouts)\n",
			 u->adi.timeouts);
	else
		dev_info(dev, "cable %s (PMIC %04x)\n",
			 chg & 8 ? "in" : "out", chg);

	u->musb = platform_device_alloc("musb-hdrc", PLATFORM_DEVID_AUTO);
	if (!u->musb) {
		ret = -ENOMEM;
		goto err_off;
	}
	u->musb->dev.parent = dev;
	res[0] = *mem;
	res[0].parent = NULL;
	res[0].child = NULL;
	res[0].sibling = NULL;
	res[1] = DEFINE_RES_IRQ_NAMED(irq, "mc");
	ret = platform_device_add_resources(u->musb, res, ARRAY_SIZE(res));
	if (!ret)
		ret = platform_device_add_data(u->musb, &umusb_pdata,
					       sizeof(umusb_pdata));
	if (!ret)
		ret = platform_device_add(u->musb);
	if (ret) {
		platform_device_put(u->musb);
		goto err_off;
	}
	return 0;

err_off:
	umusb_power_off(u);
	return ret;
}

static void umusb_remove(struct platform_device *pdev)
{
	struct umusb *u = platform_get_drvdata(pdev);

	/* the core is gone before the clock goes */
	platform_device_unregister(u->musb);
	umusb_power_off(u);
}

static const struct of_device_id umusb_of_match[] = {
	{ .compatible = "itel,ums9117-musb" },
	{ }
};
MODULE_DEVICE_TABLE(of, umusb_of_match);

static struct platform_driver umusb_driver = {
	.probe		= umusb_probe,
	.remove_new	= umusb_remove,
	.driver		= {
		.name	= "ums9117-musb",
		.of_match_table = umusb_of_match,
	},
};
module_platform_driver(umusb_driver);

MODULE_DESCRIPTION("itel IT9220 (UMS9117) MUSB glue: USB device port");
MODULE_LICENSE("GPL");
