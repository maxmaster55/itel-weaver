// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117) keypad and power (red) key, polled.
 *
 * Keypad controller at 0x40250000 (fpdoom keypad_base_t). Every 20 ms the
 * raw event register is read: bits 0-3 are presses, 4-7 releases, and the
 * matching byte of key_status holds the key's position (bits 6:4, 2:0).
 * The (transposed) position indexes the stock kernel's own keymap (u16[64] at KernelImg
 * file offset 0xaeb940, see docs/40-linux.md), translated to Linux keys.
 *
 * The red key is the PMIC power button: EIC debounced data bit 1, read over
 * the ADI bus (0 = pressed), as fpdoom does.
 */
#include <linux/delay.h>
#include <linux/input.h>
#include <linux/io.h>
#include <linux/ktime.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/platform_device.h>

#define KPD_CTRL	0x00
#define KPD_INT_EN	0x04
#define KPD_INT_RAW	0x08
#define KPD_INT_CLR	0x10
#define KPD_POLARITY	0x18
#define KPD_DEBOUNCE	0x1c
#define KPD_CLK_DIV	0x28
#define KPD_STATUS	0x2c

/* echo 1 > /sys/module/ums9117_keypad/parameters/debug: log every key
 * position and the key it became (dmesg), to check the map on a phone */
static bool debug;
module_param(debug, bool, 0644);

#define ADI_PHYS	0x40600000u
#define EIC_DATA	0x40608280u	/* EIC_DBNC_DATA, bit 1 = power key (0 = down) */
#define EIC_DMSK	0x40608284u

/*
 * The stock keymap, in the stock table's own order: index = c * 8 + r.
 * The keypad controller reports the transposed position, pos = r * 8 + c
 * (fpdoom sys_getkeymap builds its lookup as dest[j * 8 + i] =
 * keymap[i * 8 + j]); stock_key() does that swap. The first image used the
 * table untransposed and every key came out wrong (2026-11-13).
 */
static const unsigned short stock_map[64] = {
	[0] = KEY_BACKSPACE,	/* left soft key */
	[1] = KEY_2,
	[2] = KEY_SPACE,	/* right soft key */
	[3] = KEY_DOWN,
	[4] = KEY_8,
	[8] = KEY_1,
	[9] = KEY_3,
	[10] = KEY_TAB,		/* green (dial) key */
	[11] = KEY_LEFT,
	[12] = KEY_9,
	[16] = KEY_UP,
	[17] = KEY_4,
	[18] = KEY_6,
	[19] = KEY_RIGHT,
	[20] = KEY_7,
	[24] = KEY_KPASTERISK,	/* * */
	[25] = KEY_5,
	[26] = KEY_NUMERIC_POUND, /* # */
	[27] = KEY_ENTER,	/* centre (OK) */
	[28] = KEY_0,
};

static unsigned short stock_key(unsigned int pos)
{
	return stock_map[(pos & 7) * 8 + (pos >> 3 & 7)];
}
#define KEY_ITEL_RED KEY_ESC

struct ukpd {
	struct device *dev;
	void __iomem *kpd, *apb, *adi;
	struct input_dev *input;
	bool red_down;
	bool red_off;		/* the ADI never answered: stop asking */
	unsigned int red_fails;
	unsigned long adi_timeouts;
};

static u32 adi_read(struct ukpd *k, u32 addr)
{
	int tries;
	s32 a = 0;

	for (tries = 0; tries < 5; tries++) {
		ktime_t end = ktime_add_us(ktime_get(), 5000);

		writel_relaxed(addr, k->adi + 0x28);
		while ((a = readl_relaxed(k->adi + 0x2c)) < 0)
			if (ktime_after(ktime_get(), end))
				break;
		if (a >= 0 && ((u32)a >> 16 & 0x7fff) == (addr >> 2 & 0x7fff))
			return (u16)a;
	}
	k->adi_timeouts++;
	return a < 0 ? 0xffff : (u16)a;
}

static void adi_write(struct ukpd *k, u32 addr, u32 val)
{
	ktime_t end = ktime_add_us(ktime_get(), 10000);

	while (readl_relaxed(k->adi + 0x30) & 0x800)
		if (ktime_after(ktime_get(), end)) {
			k->adi_timeouts++;
			break;
		}
	writel_relaxed(val, k->adi + (addr - ADI_PHYS));
}

static void adi_or(struct ukpd *k, u32 addr, u32 val)
{
	unsigned long before = k->adi_timeouts;
	u32 v = adi_read(k, addr);

	if (k->adi_timeouts == before)	/* never write back a failed read */
		adi_write(k, addr, v | val);
}

static void ukpd_hw_init(struct ukpd *k)
{
	u32 ctrl, row = 0, col = 0;
	int i;

	for (i = 0; i < 64; i++)	/* fpdoom keypad_init: i = c * 8 + r */
		if (stock_map[i]) {
			col |= 1u << (i >> 3);
			row |= 1u << (i & 7);
		}
	row &= 0xfc;
	col &= 0xfc;

	writel_relaxed(0x100, k->apb + 0x1000);	/* keypad clock on */
	writel_relaxed(2, k->apb + 0x1010);
	writel_relaxed(0x100, k->apb + 0x1008);	/* reset */
	udelay(100);
	writel_relaxed(0x100, k->apb + 0x2008);
	udelay(100);

	writel_relaxed(0xfff, k->kpd + KPD_INT_CLR);
	writel_relaxed(1, k->kpd + KPD_CLK_DIV);
	writel_relaxed(16, k->kpd + KPD_DEBOUNCE);
	writel_relaxed(0xfff, k->kpd + KPD_INT_EN);
	writel_relaxed(0xffff, k->kpd + KPD_POLARITY);
	ctrl = readl_relaxed(k->kpd + KPD_CTRL);
	ctrl |= 1;		/* enable */
	ctrl &= ~2u;		/* no sleep */
	ctrl |= 4;		/* long key */
	ctrl &= ~0xfcfc00u;
	ctrl |= row << 16 | col << 8;
	writel_relaxed(ctrl, k->kpd + KPD_CTRL);

	/* power key through the EIC (fpdoom eic_enable) */
	adi_or(k, 0x406080c8, 0x10);
	adi_write(k, 0x40608298, 0);
	adi_or(k, 0x40608c08, 8);
	adi_or(k, 0x40608e40, 1);
	adi_or(k, 0x40608c10, 8);
	adi_or(k, EIC_DMSK, 1u << 1);
}

static void ukpd_poll(struct input_dev *input)
{
	struct ukpd *k = input_get_drvdata(input);
	u32 event, status;
	bool red;
	int i;

	event = readl_relaxed(k->kpd + KPD_INT_RAW) & 0xff;
	if (event) {
		status = readl_relaxed(k->kpd + KPD_STATUS);
		writel_relaxed(0xfff, k->kpd + KPD_INT_CLR);
		if (!(status & 8)) {
			for (i = 0; i < 8; i++) {
				u32 b, pos;

				if (!(event >> i & 1))
					continue;
				b = status >> (i & 3) * 8;
				pos = (b & 0x70) >> 1 | (b & 7);
				if (debug)
					dev_info(k->dev, "pos %u (status %08x) -> key %u %s\n",
						 pos, status, stock_key(pos), i < 4 ? "down" : "up");
				if (stock_key(pos)) {
					input_report_key(input, stock_key(pos), i < 4);
				} else {
					input_event(input, EV_MSC, MSC_SCAN, pos);
					dev_dbg(k->dev, "unmapped key position %u\n", pos);
				}
			}
		}
	}

	if (k->red_off)
		goto out;
	{
		unsigned long before = k->adi_timeouts;
		u32 eic = adi_read(k, EIC_DATA);

		/* a failed read costs up to 25 ms of busy wait: give up on the
		 * red key after a few in a row rather than eat the CPU */
		if (k->adi_timeouts != before) {
			if (++k->red_fails >= 5) {
				k->red_off = true;
				dev_warn(k->dev, "ADI not answering, red key disabled\n");
			}
			goto out;
		}
		k->red_fails = 0;
		red = !(eic & 2);
	}
	if (red != k->red_down) {
		k->red_down = red;
		input_report_key(input, KEY_ITEL_RED, red);
	}
out:
	input_sync(input);
}

static void __iomem *map_reg(struct platform_device *pdev, int i)
{
	struct resource *r = platform_get_resource(pdev, IORESOURCE_MEM, i);

	if (!r)
		return NULL;
	return devm_ioremap(&pdev->dev, r->start, resource_size(r));
}

static int ukpd_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct input_dev *input;
	struct ukpd *k;
	int i, ret;

	k = devm_kzalloc(dev, sizeof(*k), GFP_KERNEL);
	if (!k)
		return -ENOMEM;
	k->dev = dev;
	k->kpd = map_reg(pdev, 0);
	k->apb = map_reg(pdev, 1);
	k->adi = map_reg(pdev, 2);
	if (!k->kpd || !k->apb || !k->adi)
		return -ENOMEM;

	input = devm_input_allocate_device(dev);
	if (!input)
		return -ENOMEM;
	k->input = input;
	input->name = "itel IT9220 keypad";
	input->phys = "ums9117-keypad/input0";
	input->id.bustype = BUS_HOST;
	input_set_drvdata(input, k);
	__set_bit(EV_KEY, input->evbit);
	__set_bit(EV_REP, input->evbit);
	input_set_capability(input, EV_MSC, MSC_SCAN);
	for (i = 0; i < 64; i++)
		if (stock_map[i])
			__set_bit(stock_map[i], input->keybit);
	__set_bit(KEY_ITEL_RED, input->keybit);

	ukpd_hw_init(k);

	ret = input_setup_polling(input, ukpd_poll);
	if (ret)
		return ret;
	input_set_poll_interval(input, 20);
	ret = input_register_device(input);
	if (ret)
		return ret;
	dev_info(dev, "keypad ready (%lu ADI timeouts)\n", k->adi_timeouts);
	return 0;
}

static const struct of_device_id ukpd_of_match[] = {
	{ .compatible = "itel,ums9117-keypad" },
	{ }
};

static struct platform_driver ukpd_driver = {
	.probe = ukpd_probe,
	.driver = {
		.name = "ums9117-keypad",
		.of_match_table = ukpd_of_match,
		.suppress_bind_attrs = true,
	},
};
builtin_platform_driver(ukpd_driver);
