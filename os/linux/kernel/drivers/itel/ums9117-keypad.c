// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117) keypad and power (red) key, polled.
 *
 * Keypad controller at 0x40250000 (fpdoom keypad_base_t). Every 20 ms the
 * raw event register is read: bits 0-3 are presses, 4-7 releases, and the
 * matching byte of key_status holds the key's position (bits 6:4, 2:0).
 * The (transposed) position indexes the stock kernel's own keymap (u16[64] at KernelImg
 * file offset 0xaeb940, see docs/linux.md), translated to Linux keys.
 *
 * The red key is the PMIC power button: EIC debounced data bit 1, read over
 * the ADI bus (0 = pressed), as fpdoom does.
 */
#include <linux/delay.h>
#include <linux/devm-helpers.h>
#include <linux/input.h>
#include <linux/io.h>
#include <linux/jiffies.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/platform_device.h>
#include <linux/workqueue.h>

#include "ums9117-adi.h"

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

#define EIC_DATA	0x40608280u	/* EIC_DBNC_DATA, bit 1 = power key (0 = down) */
#define EIC_DMSK	0x40608284u
#define RED_BACKOFF_MIN_MS	500u
#define RED_BACKOFF_MAX_MS	5000u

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

#define KPD_POLL_ACTIVE_MS	20
#define KPD_POLL_IDLE_MS	80
#define KPD_POLL_DEEP_MS	160
#define KPD_IDLE_AFTER_MS	5000
#define KPD_DEEP_AFTER_MS	30000

struct ukpd {
	struct device *dev;
	void __iomem *kpd, *apb;
	struct ums9117_adi adi;
	struct input_dev *input;
	struct delayed_work poll_work;
	unsigned long last_activity;
	bool red_down;
	bool red_backed_off;	/* ADI timed out repeatedly: poll slowly until it recovers */
	unsigned int red_fails;
	unsigned long red_retry_at;
};

static void adi_or(struct ukpd *k, u32 addr, u32 val)
{
	ums9117_adi_update(&k->adi, addr, 0, val);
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
	ums9117_adi_write(&k->adi, 0x40608298, 0);
	adi_or(k, 0x40608c08, 8);
	adi_or(k, 0x40608e40, 1);
	adi_or(k, 0x40608c10, 8);
	adi_or(k, EIC_DMSK, 1u << 1);
}

static void ukpd_poll(struct work_struct *work)
{
	struct ukpd *k = container_of(to_delayed_work(work), struct ukpd, poll_work);
	struct input_dev *input = k->input;
	u32 event, status;
	bool red, active = false;
	int i;
	unsigned int next_ms;

	event = readl_relaxed(k->kpd + KPD_INT_RAW) & 0xff;
	if (event) {
		active = true;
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

	if (k->red_backed_off && time_before(jiffies, k->red_retry_at))
		goto out;
	{
		u32 eic;

		/* Back off exponentially on repeated ADI timeouts rather than
		 * hammering a contended bus every 20 ms, and recover
		 * automatically once ADI answers again. */
		if (ums9117_adi_read_checked(&k->adi, EIC_DATA, &eic)) {
			if (k->red_fails < 32)
				k->red_fails++;
			if (k->red_fails >= 5) {
				unsigned int shift = min(k->red_fails - 5, 4u);
				unsigned int delay_ms = min(RED_BACKOFF_MIN_MS << shift,
							    RED_BACKOFF_MAX_MS);

				k->red_retry_at = jiffies + msecs_to_jiffies(delay_ms);
				if (!k->red_backed_off) {
					k->red_backed_off = true;
					dev_warn(k->dev,
						 "ADI not answering, backing off red key polling\n");
				}
			}
			goto out;
		}
		if (k->red_backed_off) {
			k->red_backed_off = false;
			dev_info(k->dev, "ADI answered again, red key polling resumed\n");
		}
		k->red_fails = 0;
		red = !(eic & 2);
	}
	if (red != k->red_down) {
		k->red_down = red;
		active = true;
		input_report_key(input, KEY_ITEL_RED, red);
	}
out:
	input_sync(input);
	if (active || k->red_down)
		k->last_activity = jiffies;
	if (time_before(jiffies, k->last_activity + msecs_to_jiffies(KPD_IDLE_AFTER_MS)))
		next_ms = KPD_POLL_ACTIVE_MS;
	else if (time_before(jiffies, k->last_activity + msecs_to_jiffies(KPD_DEEP_AFTER_MS)))
		next_ms = KPD_POLL_IDLE_MS;
	else
		next_ms = KPD_POLL_DEEP_MS;
	schedule_delayed_work(&k->poll_work, msecs_to_jiffies(next_ms));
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
	k->adi.base = map_reg(pdev, 2);
	if (!k->kpd || !k->apb || !k->adi.base)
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

	ret = input_register_device(input);
	if (ret)
		return ret;
	k->last_activity = jiffies;
	ret = devm_delayed_work_autocancel(dev, &k->poll_work, ukpd_poll);
	if (ret)
		return ret;
	schedule_delayed_work(&k->poll_work, msecs_to_jiffies(KPD_POLL_ACTIVE_MS));
	dev_info(dev, "keypad ready (%lu ADI timeouts)\n", k->adi.timeouts);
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
