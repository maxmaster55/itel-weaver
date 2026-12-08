// SPDX-License-Identifier: GPL-2.0-only
/*
 * itel IT9220 (Unisoc UMS9117): the SC2720 PMIC over the ADI bus.
 *
 *   rtc0                      RTC counters (local time, like stock)
 *   power_supply battery      voltage from ADC channel 5, efuse calibrated
 *   power_supply charger      charger present (ANA_CHGR_STATUS bit 3)
 *   leds white:flash          flashlight
 *   leds white:kbd_backlight  keypad light, 1..15
 *   leds vibrator             vibration motor, drive 1..7, auto-off
 *   poweroff, reboot          PMIC power-down bit, PMIC watchdog
 *   watchdog (sysfs)          freeze watchdog, off at boot (docs/modem.md section 8)
 *   input "itel headset"      jack (SW_HEADPHONE_INSERT) and button (KEY_MEDIA),
 *                             polled from the PMIC EIC; sysfs "headset"
 *
 * Every sequence is the one the bare-metal WeaverOS build uses on this
 * phone: os/phone/pmic.c (RTC, ADC, efuse, charger; docs/device.md), torch.c
 * (docs/device.md), haptics.c (docs/device.md), fpdoom sys_wdg_reset (restart). Power off
 * is the end of stock POWER_PowerOff (sub_8107a326: ADI 0x40608c20 |= 1,
 * the SC27xx "power down" bit). ADI address = 0x40608000 + the offset
 * Linux's sc27xx drivers use.
 *
 * The RTC holds local time, as stock MOCOR and the bare-metal build keep
 * it, so the kernel does not set its clock from it (RTC_HCTOSYS is off):
 * the WeaverOS interface reads /dev/rtc0 and applies the time zone. Its day
 * counter's epoch is not proven (stock dates work from 1980, Linux's
 * rtc-sc27xx counts from 1970): the first read picks 1980, 1970 or 2000,
 * whichever gives a year in RTC_YEAR_MIN..RTC_YEAR_MAX, and writes keep
 * that epoch. The candidates are at least 10 years apart, so a window of
 * 10 years matches at most one of them (a wider one took a 1970 counter
 * for a 1980 one, 10 years ahead). After 2033 the counter is only trusted
 * once the time has been set from the interface.
 */
#include <linux/delay.h>
#include <linux/devm-helpers.h>
#include <linux/input.h>
#include <linux/kthread.h>
#include <linux/leds.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/of.h>
#include <linux/platform_device.h>
#include <linux/power_supply.h>
#include <linux/reboot.h>
#include <linux/rtc.h>
#include <linux/sched.h>
#include <linux/wait.h>
#include <linux/workqueue.h>
#include <uapi/linux/sched/types.h>

#include "ums9117-adi.h"

static unsigned int vibra_max_ms = 5000;
module_param(vibra_max_ms, uint, 0644);
MODULE_PARM_DESC(vibra_max_ms, "Switch the motor off after this long (0 = never)");

/* analog module and clock enables (stock analog init 0x80f46e4c) */
#define ANA_MODULE_EN		0x40608c08u
#define ANA_RTC_EN		0x40608c10u
#define ANA_POWER_PD		0x40608c20u	/* bit 0: power down (stock sub_8107a326) */

/* RTC */
#define RTC_SEC			0x40608200u	/* sec, min, hour, day counters */
#define RTC_SEC_UPD		0x40608210u	/* update registers, same order */
#define RTC_INT_RAW		0x40608234u
#define RTC_INT_CLR		0x40608238u
#define RTC_UPD_DONE		0xf00u
#define Y2K_UNIX		946684800LL
/* days from each candidate epoch to 2000-01-01: 1980, 1970, 2000 */
static const int rtc_epochs[] = { 7305, 10957, 0 };
#define RTC_YEAR_MIN		2024
#define RTC_YEAR_MAX		2033	/* < RTC_YEAR_MIN + 10: see above */

/* efuse (battery ADC calibration) */
#define EFUSE_DATA		0x40608304u
#define EFUSE_BLOCK		0x4060830cu
#define EFUSE_CTRL		0x40608310u
#define EFUSE_STATUS		0x40608314u

/* ADC */
#define ADC_CTL			0x40608404u
#define ADC_CH_CFG		0x40608408u
#define ADC_DATA		0x40608450u
#define ADC_INT_CLR		0x40608458u
#define ADC_INT_RAW		0x40608460u
#define ADC_VBAT		5u
#define ADC_SCALE		3u		/* bits 10:9, Linux sc2720 table */

#define ANA_CHGR_STATUS		0x40608e14u	/* bit 3: charger present */

/* LEDs and motor */
#define ANA_FLASH_CTRL		0x40608df4u
#define FLASH_ENABLE		0x8000u
#define ANA_KPLED_CTRL		0x40608df8u
#define KPLED_PD		0x0800u
#define ANA_VIBR_CTRL		0x40608e00u
#define VIBR_PD			0x0300u
#define VIBR_LEVEL_MASK		0x0007u

/* PMIC watchdog (fpdoom sys_wdg_reset) */
#define WDG_BASE		0x40608040u
#define WDG_LOAD_LOW		(WDG_BASE + 0x00)
#define WDG_LOAD_HIGH		(WDG_BASE + 0x04)
#define WDG_CTRL		(WDG_BASE + 0x08)
#define WDG_LOCK		(WDG_BASE + 0x20)
#define WDG_UNLOCK_KEY		0xe551u
#define WDG_RESET_TICKS		(0x8000 / 2)	/* 32768 Hz: 0.5 s */

#define BATT_CACHE_MS		2000

/*
 * Headset jack. Stock's product GPIO table (kernel 0x8194c510, copied to RAM
 * 0x81ce5b58 by id) has id 0x11 (_GPIO_HeadsetDetectIntHandler_GPIO
 * 0x80eb5018) = type 3, number 12, valid level 1, and id 0x12 (the button
 * handler 0x80eb5128) = type 3, number 3, level 1. Type 3 is the PMIC EIC
 * (0x80f3f5f2 -> 0x80f511c0): base 0x40608280 from RAM 0x81c36af0, the
 * Linux sc27xx-eic layout. A read sets the data mask bit (+0x04) and reads
 * the data bit (+0x00); the init 0x80f5136e enables the EIC module and its
 * clock (0x40608c08, 0x40608c10 bit 3). Stock takes interrupts; this polls.
 */
#define EIC_DATA		0x40608280u
#define EIC_DMSK		0x40608284u
#define EIC_HS_DET		BIT(12)
#define EIC_HS_BTN		BIT(3)
#define ANA_EN_EIC		0x0008u
#define HS_POLL_MS		150
#define HS_POLL_IDLE_MS		500

struct upmic {
	struct device *dev;
	struct ums9117_adi adi;
	struct mutex lock;		/* multi-register sequences */

	struct rtc_device *rtc;
	int rtc_epoch;			/* days to 2000-01-01, -1 = not known */

	struct power_supply *bat, *chg;
	int adc3600, adc4200;		/* raw at 3600 / 4200 mV */
	bool adc_cal;
	int mv;				/* last voltage, -1 = unreadable */
	unsigned long mv_at;		/* jiffies of that reading */

	struct led_classdev torch, kbd, vibra;
	struct delayed_work vibra_off;
	unsigned long vibra_deadline;

	struct input_dev *hs;		/* headset jack and button */
	struct delayed_work hs_poll;
	int hs_raw;			/* last EIC data, -1 = never read */
	bool hs_cand;			/* jack level seen last poll */
	unsigned int hs_same;		/* polls in a row with hs_cand */
	bool hs_in, hs_btn, hs_nomic;
	unsigned long hs_in_at, hs_btn_at;
	unsigned int hs_presses;	/* button presses since boot */
	unsigned long hs_reads, hs_errs;

	struct mutex wdg_lock;		/* freeze watchdog, separate from p->lock */
	struct task_struct *wdg_thread;
	wait_queue_head_t wdg_wait;
	unsigned int wdg_s;		/* its timeout in seconds, 0 = off */
	bool wdg_starve;		/* test: stop feeding, let it reset */
	bool wdg_kick;			/* wake feeder to reload/re-evaluate */
};

/* the 16-bit register value, or -ETIMEDOUT: a failed read is never data */
static int rd(struct upmic *p, u32 addr)
{
	u32 v;
	int ret = ums9117_adi_read_checked(&p->adi, addr, &v);

	return ret ? ret : (int)v;
}

static int wr(struct upmic *p, u32 addr, u32 val)
{
	return ums9117_adi_write(&p->adi, addr, val);
}

static int set_bits(struct upmic *p, u32 addr, u32 bits)
{
	return ums9117_adi_update(&p->adi, addr, 0, bits);
}

static int clear_bits(struct upmic *p, u32 addr, u32 bits)
{
	return ums9117_adi_update(&p->adi, addr, bits, 0);
}

/* poll an ADI register bit, bounded; a failed read ends it */
static int wait_bit(struct upmic *p, u32 addr, u32 bit, unsigned int ms)
{
	ktime_t end = ktime_add_ms(ktime_get(), ms);
	int v;

	while ((v = rd(p, addr)) >= 0 && !(v & bit))
		if (ktime_after(ktime_get(), end))
			return -ETIMEDOUT;
	return v < 0 ? v : 0;
}

/* ---- RTC (os/phone/pmic.c wos_rtc_read / wos_rtc_write) ---- */

static int rtc_read_once(struct upmic *p, u32 v[4])
{
	static const u32 mask[4] = { 0x3f, 0x3f, 0x1f, 0xffff };
	int i, r;

	for (i = 0; i < 4; i++) {
		r = rd(p, RTC_SEC + 4 * i);
		if (r < 0)
			return r;
		v[i] = r & mask[i];
	}
	return 0;
}

static int upmic_rtc_counters(struct upmic *p, u32 *days, u32 *sod)
{
	u32 a[4], b[4];
	int i, ret;

	for (i = 0; i < 3; i++) {
		ret = rtc_read_once(p, a);
		if (!ret)
			ret = rtc_read_once(p, b);
		if (ret)
			return ret;
		/* the same value twice: no roll-over between the four reads */
		if (!memcmp(a, b, sizeof(a))) {
			if (a[0] > 59 || a[1] > 59 || a[2] > 23)
				return -EINVAL;
			*days = a[3];
			*sod = (a[2] * 60 + a[1]) * 60 + a[0];
			return 0;
		}
	}
	return -EIO;
}

static int upmic_rtc_read(struct device *dev, struct rtc_time *tm)
{
	struct upmic *p = dev_get_drvdata(dev);
	u32 days, sod;
	int i, ret;

	mutex_lock(&p->lock);
	ret = upmic_rtc_counters(p, &days, &sod);
	if (ret) {
		mutex_unlock(&p->lock);
		return ret;
	}

	for (i = 0; i < ARRAY_SIZE(rtc_epochs); i++) {
		int off = p->rtc_epoch >= 0 ? p->rtc_epoch : rtc_epochs[i];
		long long d = (long long)days - off;
		time64_t t = Y2K_UNIX + d * 86400 + sod;

		if (d >= 0) {
			rtc_time64_to_tm(t, tm);
			if (p->rtc_epoch >= 0 ||
			    (tm->tm_year + 1900 >= RTC_YEAR_MIN &&
			     tm->tm_year + 1900 <= RTC_YEAR_MAX)) {
				if (p->rtc_epoch < 0) {
					p->rtc_epoch = off;
					dev_info(dev, "RTC day counter epoch: %d days before 2000\n", off);
				}
				mutex_unlock(&p->lock);
				return 0;
			}
		}
		if (p->rtc_epoch >= 0)
			break;
	}
	mutex_unlock(&p->lock);
	return -EINVAL;		/* never set: userspace falls back to its own time */
}

static int upmic_rtc_set(struct device *dev, struct rtc_time *tm)
{
	struct upmic *p = dev_get_drvdata(dev);
	int epoch = p->rtc_epoch >= 0 ? p->rtc_epoch : rtc_epochs[0];
	time64_t t = rtc_tm_to_time64(tm) - Y2K_UNIX;
	long long days;
	u32 sod;
	ktime_t end;
	int ret = 0;

	if (t < 0)
		return -EINVAL;
	days = div_u64(t, 86400) + epoch;
	sod = t - div_u64(t, 86400) * 86400;
	if (days > 0xffff)
		return -EINVAL;

	mutex_lock(&p->lock);
	ret = wr(p, RTC_INT_CLR, RTC_UPD_DONE);
	if (!ret)
		ret = wr(p, RTC_SEC_UPD, sod % 60);
	if (!ret)
		ret = wr(p, RTC_SEC_UPD + 4, sod / 60 % 60);
	if (!ret)
		ret = wr(p, RTC_SEC_UPD + 8, sod / 3600);
	if (!ret)
		ret = wr(p, RTC_SEC_UPD + 12, days);
	/* the PMIC takes about 125 ms to latch the new time */
	end = ktime_add_ms(ktime_get(), 300);
	while (!ret) {
		int raw = rd(p, RTC_INT_RAW);

		if (raw < 0)
			ret = raw;
		else if ((raw & RTC_UPD_DONE) == RTC_UPD_DONE)
			break;
		else if (ktime_after(ktime_get(), end))
			ret = -ETIMEDOUT;
		else
			usleep_range(5000, 10000);
	}
	wr(p, RTC_INT_CLR, RTC_UPD_DONE);
	if (!ret)
		p->rtc_epoch = epoch;
	mutex_unlock(&p->lock);
	return ret;
}

static const struct rtc_class_ops upmic_rtc_ops = {
	.read_time = upmic_rtc_read,
	.set_time = upmic_rtc_set,
};

/* ---- battery (os/phone/pmic.c) ---- */

static int efuse_read(struct upmic *p, u32 block)
{
	int value = -1;

	if (set_bits(p, ANA_MODULE_EN, 0x40) || set_bits(p, EFUSE_CTRL, 4))
		goto out;
	if (!wait_bit(p, EFUSE_STATUS, 4, 20) && !wr(p, EFUSE_BLOCK, block) &&
	    !set_bits(p, EFUSE_CTRL, 2) && !wait_bit(p, EFUSE_STATUS, 0x10, 20))
		value = rd(p, EFUSE_DATA);	/* -ETIMEDOUT when it failed */
out:
	set_bits(p, EFUSE_CTRL, 4);
	clear_bits(p, ANA_MODULE_EN, 0x40);
	return value;
}

static void adc_calibrate(struct upmic *p)
{
	int v = efuse_read(p, 0x12);

	p->adc4200 = (128 + 728) * 4;	/* typical part */
	p->adc3600 = (128 + 605) * 4;
	p->adc_cal = false;
	if (v > 0) {
		p->adc4200 = ((v & 0xff) + 728) * 4;
		p->adc3600 = ((v >> 8 & 0xff) + 605) * 4;
		p->adc_cal = true;
	}
}

static int adc_raw(struct upmic *p)
{
	ktime_t end;
	int v, raw, ctl;

	if (set_bits(p, ADC_CTL, 1) ||	/* enable (stock left it on) */
	    set_bits(p, ADC_INT_CLR, 1))
		return -EIO;
	v = rd(p, ADC_CH_CFG);
	if (v < 0 || wr(p, ADC_CH_CFG, (v & ~0x61fu) | ADC_VBAT | ADC_SCALE << 9) ||
	    set_bits(p, ADC_CTL, 2))	/* start */
		return -EIO;
	end = ktime_add_ms(ktime_get(), 10);
	for (;;) {
		raw = rd(p, ADC_INT_RAW);
		ctl = rd(p, ADC_CTL);
		if (raw < 0 || ctl < 0 || ktime_after(ktime_get(), end)) {
			clear_bits(p, ADC_CTL, 2);
			return -EIO;
		}
		if ((raw & 1) || !(ctl & 2))
			break;
	}
	v = rd(p, ADC_DATA);
	set_bits(p, ADC_INT_CLR, 1);
	return v < 0 ? -EIO : (v & 0xfff);
}

/* battery voltage in mV (median of three conversions), or -1 */
static int battery_mv(struct upmic *p)
{
	int r[3], i, t, mv;

	mutex_lock(&p->lock);
	if (p->mv_at && time_before(jiffies, p->mv_at + msecs_to_jiffies(BATT_CACHE_MS))) {
		mv = p->mv;
		mutex_unlock(&p->lock);
		return mv;
	}

	for (i = 0; i < 3; i++) {
		r[i] = adc_raw(p);
		if (r[i] < 0)
			break;
	}

	mv = -1;
	if (i == 3 && p->adc4200 > p->adc3600) {
		if (r[0] > r[1])
			swap(r[0], r[1]);
		if (r[1] > r[2])
			swap(r[1], r[2]);
		if (r[0] > r[1])
			swap(r[0], r[1]);
		t = 3600 + 600 * (r[1] - p->adc3600) / (p->adc4200 - p->adc3600);
		/* outside what a 1-cell Li-ion can show: the reading is wrong */
		if (t >= 2800 && t <= 4600)
			mv = t;
	}
	p->mv = mv;
	p->mv_at = jiffies ? jiffies : 1;
	mutex_unlock(&p->lock);
	return mv;
}

/* open-circuit Li-ion curve, the same as os/phone */
static int battery_pct(int mv)
{
	static const int curve[][2] = {
		{ 3400, 0 }, { 3500, 5 }, { 3600, 15 }, { 3700, 30 }, { 3800, 50 },
		{ 3900, 65 }, { 4000, 80 }, { 4100, 90 }, { 4200, 100 },
	};
	int i;

	if (mv <= curve[0][0])
		return 0;
	for (i = 1; i < ARRAY_SIZE(curve); i++)
		if (mv <= curve[i][0])
			return curve[i - 1][1] + (curve[i][1] - curve[i - 1][1]) *
				(mv - curve[i - 1][0]) / (curve[i][0] - curve[i - 1][0]);
	return 100;
}

/* 1 = plugged in, 0 = not, -ETIMEDOUT = the status could not be read */
static int charger_present(struct upmic *p)
{
	int v = rd(p, ANA_CHGR_STATUS);

	return v < 0 ? v : (v >> 3 & 1);
}

static int upmic_bat_get(struct power_supply *psy, enum power_supply_property psp,
			 union power_supply_propval *val)
{
	struct upmic *p = power_supply_get_drvdata(psy);
	int mv, chg;

	switch (psp) {
	case POWER_SUPPLY_PROP_PRESENT:
		val->intval = 1;
		return 0;
	case POWER_SUPPLY_PROP_TECHNOLOGY:
		val->intval = POWER_SUPPLY_TECHNOLOGY_LION;
		return 0;
	case POWER_SUPPLY_PROP_STATUS:
		chg = charger_present(p);
		if (chg < 0)
			return -ENODATA;
		if (!chg) {
			val->intval = POWER_SUPPLY_STATUS_DISCHARGING;
			return 0;
		}
		mv = battery_mv(p);
		if (mv >= 4150)
			val->intval = POWER_SUPPLY_STATUS_FULL;
		else
			val->intval = POWER_SUPPLY_STATUS_CHARGING;
		return 0;
	case POWER_SUPPLY_PROP_VOLTAGE_NOW:
		mv = battery_mv(p);
		if (mv < 0)
			return -ENODATA;
		val->intval = mv * 1000;
		return 0;
	case POWER_SUPPLY_PROP_CAPACITY:
		mv = battery_mv(p);
		if (mv < 0)
			return -ENODATA;
		val->intval = battery_pct(mv);
		return 0;
	default:
		return -EINVAL;
	}
}

static const enum power_supply_property upmic_bat_props[] = {
	POWER_SUPPLY_PROP_STATUS,
	POWER_SUPPLY_PROP_PRESENT,
	POWER_SUPPLY_PROP_TECHNOLOGY,
	POWER_SUPPLY_PROP_VOLTAGE_NOW,
	POWER_SUPPLY_PROP_CAPACITY,
};

static const struct power_supply_desc upmic_bat_desc = {
	.name = "battery",
	.type = POWER_SUPPLY_TYPE_BATTERY,
	.properties = upmic_bat_props,
	.num_properties = ARRAY_SIZE(upmic_bat_props),
	.get_property = upmic_bat_get,
};

static int upmic_chg_get(struct power_supply *psy, enum power_supply_property psp,
			 union power_supply_propval *val)
{
	struct upmic *p = power_supply_get_drvdata(psy);
	int chg;

	if (psp != POWER_SUPPLY_PROP_ONLINE)
		return -EINVAL;
	chg = charger_present(p);
	if (chg < 0)
		return -ENODATA;
	val->intval = chg;
	return 0;
}

static const enum power_supply_property upmic_chg_props[] = {
	POWER_SUPPLY_PROP_ONLINE,
};

static const struct power_supply_desc upmic_chg_desc = {
	.name = "charger",
	.type = POWER_SUPPLY_TYPE_MAINS,
	.properties = upmic_chg_props,
	.num_properties = ARRAY_SIZE(upmic_chg_props),
	.get_property = upmic_chg_get,
};

/* ---- flashlight, keypad light, motor (torch.c, haptics.c) ---- */

static void ana_enable(struct upmic *p)
{
	set_bits(p, ANA_MODULE_EN, 0x200);
	set_bits(p, ANA_RTC_EN, 0x1080);
}

static int upmic_torch_set(struct led_classdev *led, enum led_brightness b)
{
	struct upmic *p = container_of(led, struct upmic, torch);
	int ret;

	mutex_lock(&p->lock);
	if (b) {
		ana_enable(p);
		/* stock's fixed current selection is 7 */
		ret = ums9117_adi_update(&p->adi, ANA_FLASH_CTRL, 0x800f,
					 FLASH_ENABLE | 7);
	} else {
		ret = ums9117_adi_update(&p->adi, ANA_FLASH_CTRL, FLASH_ENABLE, 0);
	}
	mutex_unlock(&p->lock);
	return ret;
}

static enum led_brightness upmic_torch_get(struct led_classdev *led)
{
	struct upmic *p = container_of(led, struct upmic, torch);

	int v = rd(p, ANA_FLASH_CTRL);

	return v >= 0 && (v & FLASH_ENABLE) ? 1 : 0;
}

static int upmic_kbd_set(struct led_classdev *led, enum led_brightness b)
{
	struct upmic *p = container_of(led, struct upmic, kbd);
	int ret;

	mutex_lock(&p->lock);
	if (b) {
		ana_enable(p);
		ret = ums9117_adi_update(&p->adi, ANA_KPLED_CTRL, 0xf000,
					 (u32)min_t(int, b, 15) << 12);
		if (!ret)
			ret = ums9117_adi_update(&p->adi, ANA_KPLED_CTRL, KPLED_PD, 0);
	} else {
		ret = ums9117_adi_update(&p->adi, ANA_KPLED_CTRL, 0, KPLED_PD);
	}
	mutex_unlock(&p->lock);
	return ret;
}

static int vibra_hw(struct upmic *p, int level)
{
	int ret;

	if (level) {
		ana_enable(p);
		/* stock ORs the level in; clear the old one first */
		ret = ums9117_adi_update(&p->adi, ANA_VIBR_CTRL, VIBR_LEVEL_MASK,
					 min(level, 7));
		if (!ret)
			ret = ums9117_adi_update(&p->adi, ANA_VIBR_CTRL, VIBR_PD, 0);
	} else {
		ret = ums9117_adi_update(&p->adi, ANA_VIBR_CTRL, 0, VIBR_PD);
	}
	return ret;
}

static int upmic_vibra_set(struct led_classdev *led, enum led_brightness b)
{
	struct upmic *p = container_of(led, struct upmic, vibra);
	unsigned int max_ms = READ_ONCE(vibra_max_ms);
	int ret;

	mutex_lock(&p->lock);
	ret = vibra_hw(p, b);
	if (b && max_ms) {
		p->vibra_deadline = jiffies + msecs_to_jiffies(max_ms);
		mod_delayed_work(system_wq, &p->vibra_off, msecs_to_jiffies(max_ms));
	} else {
		p->vibra_deadline = 0;
		cancel_delayed_work(&p->vibra_off);
	}
	mutex_unlock(&p->lock);
	return ret;
}

static void upmic_vibra_off(struct work_struct *work)
{
	struct upmic *p = container_of(to_delayed_work(work), struct upmic, vibra_off);

	mutex_lock(&p->lock);
	if (p->vibra.brightness && p->vibra_deadline) {
		if (time_after_eq(jiffies, p->vibra_deadline)) {
			vibra_hw(p, 0);
			p->vibra.brightness = 0;
			p->vibra_deadline = 0;
		} else {
			mod_delayed_work(system_wq, &p->vibra_off, p->vibra_deadline - jiffies);
		}
	}
	mutex_unlock(&p->lock);
}

static int upmic_add_led(struct upmic *p, struct led_classdev *led, const char *name,
			 unsigned int max, int (*set)(struct led_classdev *, enum led_brightness))
{
	led->name = name;
	led->max_brightness = max;
	led->brightness_set_blocking = set;
	led->flags = LED_CORE_SUSPENDRESUME;
	return devm_led_classdev_register(p->dev, led);
}

/* ---- headset jack and button ---- */

static void hs_button(struct upmic *p, bool down)
{
	if (down == p->hs_btn)
		return;
	p->hs_btn = down;
	if (down) {
		p->hs_btn_at = jiffies;
		p->hs_presses++;
	}
	input_report_key(p->hs, KEY_MEDIA, down);
	input_sync(p->hs);
}

static void upmic_hs_poll(struct work_struct *work)
{
	struct upmic *p = container_of(to_delayed_work(work), struct upmic, hs_poll);
	bool in = false, hs_in = false, btn, plug_changed = false;
	int v;

	mutex_lock(&p->lock);
	hs_in = p->hs_in;
	v = rd(p, EIC_DATA);
	if (v < 0) {
		p->hs_errs++;
		mutex_unlock(&p->lock);
		goto again;
	}
	p->hs_reads++;
	p->hs_raw = v;
	in = v & EIC_HS_DET;		/* valid level 1 */
	if (in != p->hs_cand) {
		p->hs_cand = in;
		p->hs_same = 0;
	}
	/* the jack must read the same twice in a row (300 ms) */
	if (++p->hs_same >= 2 && in != p->hs_in) {
		if (!in)
			hs_button(p, false);
		p->hs_in = in;
		p->hs_in_at = jiffies;
		p->hs_nomic = false;
		input_report_switch(p->hs, SW_HEADPHONE_INSERT, in);
		input_sync(p->hs);
		plug_changed = true;
	}
	hs_in = p->hs_in;
	/*
	 * The button counts only with the plug in and settled (1 s). Held for
	 * 5 s it is taken as a plug without a microphone (a 3-pole headset ties
	 * that contact) and ignored until the next plug-in.
	 */
	btn = p->hs_in && !p->hs_nomic && (v & EIC_HS_BTN) &&
	      time_after(jiffies, p->hs_in_at + HZ);
	if (btn && p->hs_btn && time_after(jiffies, p->hs_btn_at + 5 * HZ)) {
		p->hs_nomic = true;
		p->hs_presses--;
		btn = false;
	}
	hs_button(p, btn);
	mutex_unlock(&p->lock);

	if (plug_changed) {
		sysfs_notify(&p->dev->kobj, NULL, "headset");
		kobject_uevent(&p->dev->kobj, KOBJ_CHANGE);
		dev_info(p->dev, "headset %s\n", in ? "in" : "out");
	}
again:
	schedule_delayed_work(&p->hs_poll,
			      msecs_to_jiffies((hs_in || plug_changed) ? HS_POLL_MS : HS_POLL_IDLE_MS));
}

/*
 * "plugged button presses raw": e.g. "1 0 3 0x1000". plugged and button are
 * 0/1, presses counts button presses since boot (a reader compares it with
 * the last value), raw is the EIC data register (-1 before the first read).
 * poll() on this file wakes on plug and unplug.
 */
static ssize_t headset_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct upmic *p = dev_get_drvdata(dev);
	ssize_t n;

	mutex_lock(&p->lock);
	n = sysfs_emit(buf, "%d %d %u %#x%s\n", p->hs_in, p->hs_btn, p->hs_presses,
		       p->hs_raw, p->hs_nomic ? " nomic" : "");
	mutex_unlock(&p->lock);
	return n;
}
static DEVICE_ATTR_RO(headset);

static int upmic_hs_init(struct upmic *p)
{
	int ret;

	p->hs_raw = -1;
	p->hs = devm_input_allocate_device(p->dev);
	if (!p->hs)
		return -ENOMEM;
	p->hs->name = "itel headset";
	p->hs->phys = "ums9117-pmic/eic";
	p->hs->id.bustype = BUS_HOST;
	input_set_capability(p->hs, EV_SW, SW_HEADPHONE_INSERT);
	input_set_capability(p->hs, EV_KEY, KEY_MEDIA);
	ret = input_register_device(p->hs);
	if (ret)
		return ret;
	/* 0x80f5136e: EIC module and clock on; the two data mask bits */
	set_bits(p, ANA_MODULE_EN, ANA_EN_EIC);
	set_bits(p, ANA_RTC_EN, ANA_EN_EIC);
	set_bits(p, EIC_DMSK, EIC_HS_DET | EIC_HS_BTN);
	ret = devm_delayed_work_autocancel(p->dev, &p->hs_poll, upmic_hs_poll);
	if (ret)
		return ret;
	schedule_delayed_work(&p->hs_poll, msecs_to_jiffies(HS_POLL_MS));
	return 0;
}

/* ---- power off and restart ---- */

static void outputs_off(struct upmic *p)
{
	vibra_hw(p, 0);
	ums9117_adi_update(&p->adi, ANA_FLASH_CTRL, FLASH_ENABLE, 0);
	ums9117_adi_update(&p->adi, ANA_KPLED_CTRL, 0, KPLED_PD);
}

/*
 * Freeze watchdog. Modem bring-up can hang the whole phone (docs/gsm-dsp.md, docs/modem.md);
 * with this armed the PMIC restarts it, and the stock boot chain brings Linux
 * back in about 17 s. Off at boot (the loader stops the watchdog), so a
 * broken feed can never make a boot loop:
 *
 *   echo 8 > /sys/devices/platform/40600000.pmic/watchdog    arm, 8 s
 *   echo 0 > .../watchdog                                    off
 *   echo 1 > .../watchdog_starve                             test: stop feeding
 *
 * A dedicated RT kthread (FIFO 60: above mocord FIFO 50 and CFS, below
 * mocirq FIFO 80) reloads the counter four times per timeout under its own
 * wdg_lock, so mocord bursts and 300 ms RTC writes cannot starve feeding
 * into a spurious reset. Register use as upmic_restart below and
 * os/linux/loader wdg_stop.
 */
#define WDG_HZ		0x8000u
#define WDG_MAX_S	120u
#define UPMIC_WDG_PRIO	60

static void wdg_load(struct upmic *p, u32 ticks)
{
	wr(p, WDG_LOCK, WDG_UNLOCK_KEY);
	wr(p, WDG_LOAD_LOW, ticks & 0xffff);
	wr(p, WDG_LOAD_HIGH, ticks >> 16);
	wr(p, WDG_LOCK, ~WDG_UNLOCK_KEY & 0xffff);
}

static void wdg_off(struct upmic *p)
{
	wr(p, WDG_LOCK, WDG_UNLOCK_KEY);
	wr(p, WDG_LOAD_LOW, 0xffff);
	wr(p, WDG_LOAD_HIGH, 0xffff);
	ums9117_adi_update(&p->adi, WDG_CTRL, 0xb, 0);	/* stop, no irq, no reset */
	wr(p, WDG_LOCK, ~WDG_UNLOCK_KEY & 0xffff);
}

static int wdg_on(struct upmic *p, unsigned int secs)
{
	int ret = set_bits(p, ANA_MODULE_EN, 4);

	if (!ret)
		ret = set_bits(p, ANA_RTC_EN, 4);
	if (ret)
		return ret;
	wr(p, WDG_LOCK, WDG_UNLOCK_KEY);
	udelay(100);
	ret = set_bits(p, WDG_CTRL, 9);			/* irq + reset enable */
	if (!ret)
		ret = set_bits(p, WDG_CTRL, 4);
	wr(p, WDG_LOAD_LOW, (secs * WDG_HZ) & 0xffff);
	wr(p, WDG_LOAD_HIGH, (secs * WDG_HZ) >> 16);
	if (!ret)
		ret = set_bits(p, WDG_CTRL, 2);		/* run */
	wr(p, WDG_LOCK, ~WDG_UNLOCK_KEY & 0xffff);
	if (ret)
		wdg_off(p);
	return ret;
}

static int upmic_wdg_thread(void *data)
{
	struct upmic *p = data;
	unsigned int secs;
	bool starve;

	while (!kthread_should_stop()) {
		mutex_lock(&p->wdg_lock);
		secs = p->wdg_s;
		starve = p->wdg_starve;
		WRITE_ONCE(p->wdg_kick, false);
		if (secs && !starve)
			wdg_load(p, secs * WDG_HZ);
		mutex_unlock(&p->wdg_lock);

		if (secs && !starve) {
			wait_event_interruptible_timeout(p->wdg_wait,
				kthread_should_stop() || READ_ONCE(p->wdg_kick),
				msecs_to_jiffies(secs * 250));
		} else {
			wait_event_interruptible(p->wdg_wait,
				kthread_should_stop() || READ_ONCE(p->wdg_kick));
		}
	}
	return 0;
}

static void upmic_wdg_stop_thread(void *data)
{
	struct upmic *p = data;

	if (p->wdg_thread) {
		kthread_stop(p->wdg_thread);
		p->wdg_thread = NULL;
	}
}

static ssize_t watchdog_show(struct device *dev, struct device_attribute *attr, char *buf)
{
	struct upmic *p = dev_get_drvdata(dev);
	unsigned int secs;

	mutex_lock(&p->wdg_lock);
	secs = p->wdg_s;
	mutex_unlock(&p->wdg_lock);
	return sysfs_emit(buf, "%u\n", secs);
}

static ssize_t watchdog_store(struct device *dev, struct device_attribute *attr,
			      const char *buf, size_t len)
{
	struct upmic *p = dev_get_drvdata(dev);
	unsigned int secs, cur;
	int ret = kstrtouint(buf, 0, &secs);

	if (ret)
		return ret;
	if (secs == 1 || secs > WDG_MAX_S)
		return -EINVAL;
	mutex_lock(&p->wdg_lock);
	p->wdg_starve = false;
	if (secs) {
		ret = wdg_on(p, secs);
		p->wdg_s = ret ? 0 : secs;
	} else {
		wdg_off(p);
		p->wdg_s = 0;
	}
	cur = p->wdg_s;
	WRITE_ONCE(p->wdg_kick, true);
	mutex_unlock(&p->wdg_lock);
	wake_up(&p->wdg_wait);
	dev_info(dev, "freeze watchdog: %u s%s\n", cur, ret ? " (arming failed)" : "");
	return ret ? ret : len;
}
static DEVICE_ATTR_RW(watchdog);

static ssize_t watchdog_starve_store(struct device *dev, struct device_attribute *attr,
				     const char *buf, size_t len)
{
	struct upmic *p = dev_get_drvdata(dev);
	bool on;
	int ret = kstrtobool(buf, &on);

	if (ret)
		return ret;
	mutex_lock(&p->wdg_lock);
	p->wdg_starve = on;
	WRITE_ONCE(p->wdg_kick, true);
	mutex_unlock(&p->wdg_lock);
	wake_up(&p->wdg_wait);
	return len;
}
static DEVICE_ATTR_WO(watchdog_starve);

static struct attribute *upmic_attrs[] = {
	&dev_attr_watchdog.attr,
	&dev_attr_watchdog_starve.attr,
	&dev_attr_headset.attr,
	NULL
};
ATTRIBUTE_GROUPS(upmic);

static int upmic_power_off(struct sys_off_data *data)
{
	struct upmic *p = data->cb_data;

	if (p->wdg_s)
		wdg_off(p);
	outputs_off(p);
	ums9117_adi_update(&p->adi, ANA_POWER_PD, 0, 1);
	mdelay(1000);
	dev_emerg(p->dev, "power-down bit did not switch the phone off\n");
	return NOTIFY_DONE;
}

static int upmic_restart(struct sys_off_data *data)
{
	struct upmic *p = data->cb_data;

	outputs_off(p);
	/* fpdoom sys_wdg_reset: arm the PMIC watchdog with a short timeout */
	ums9117_adi_update(&p->adi, ANA_MODULE_EN, 0, 4);
	ums9117_adi_update(&p->adi, ANA_RTC_EN, 0, 4);
	ums9117_adi_write(&p->adi, WDG_LOCK, WDG_UNLOCK_KEY);
	udelay(100);
	ums9117_adi_update(&p->adi, WDG_CTRL, 0, 9);	/* irq + reset enable */
	ums9117_adi_update(&p->adi, WDG_CTRL, 0, 4);
	ums9117_adi_write(&p->adi, WDG_LOAD_LOW, WDG_RESET_TICKS & 0xffff);
	ums9117_adi_write(&p->adi, WDG_LOAD_HIGH, WDG_RESET_TICKS >> 16);
	ums9117_adi_update(&p->adi, WDG_CTRL, 0, 2);	/* run */
	ums9117_adi_write(&p->adi, WDG_LOCK, ~WDG_UNLOCK_KEY & 0xffff);
	mdelay(2000);
	dev_emerg(p->dev, "watchdog did not restart the phone\n");
	return NOTIFY_DONE;
}

/* ---- probe ---- */

static int upmic_probe(struct platform_device *pdev)
{
	struct device *dev = &pdev->dev;
	struct power_supply_config psy_cfg = {};
	struct resource *r;
	struct upmic *p;
	int ret, chg;

	p = devm_kzalloc(dev, sizeof(*p), GFP_KERNEL);
	if (!p)
		return -ENOMEM;
	p->dev = dev;
	p->rtc_epoch = -1;
	p->mv = -1;
	mutex_init(&p->lock);
	mutex_init(&p->wdg_lock);
	init_waitqueue_head(&p->wdg_wait);
	platform_set_drvdata(pdev, p);

	/* not requested: the keypad and SD drivers map the same ADI page */
	r = platform_get_resource(pdev, IORESOURCE_MEM, 0);
	if (!r || r->start != UMS9117_ADI_PHYS)
		return dev_err_probe(dev, -EINVAL, "reg must be the ADI at 0x%x\n",
				     UMS9117_ADI_PHYS);
	p->adi.base = devm_ioremap(dev, r->start, resource_size(r));
	if (!p->adi.base)
		return -ENOMEM;

	/* RTC */
	p->rtc = devm_rtc_allocate_device(dev);
	if (IS_ERR(p->rtc))
		return PTR_ERR(p->rtc);
	p->rtc->ops = &upmic_rtc_ops;
	ret = devm_rtc_register_device(p->rtc);
	if (ret)
		return ret;

	/* battery and charger */
	mutex_lock(&p->lock);
	adc_calibrate(p);
	mutex_unlock(&p->lock);
	psy_cfg.drv_data = p;
	p->chg = devm_power_supply_register(dev, &upmic_chg_desc, &psy_cfg);
	if (IS_ERR(p->chg))
		return PTR_ERR(p->chg);
	p->bat = devm_power_supply_register(dev, &upmic_bat_desc, &psy_cfg);
	if (IS_ERR(p->bat))
		return PTR_ERR(p->bat);

	/* LEDs and motor; the auto-off work is cancelled after they are gone */
	ret = devm_delayed_work_autocancel(dev, &p->vibra_off, upmic_vibra_off);
	if (ret)
		return ret;
	p->torch.brightness_get = upmic_torch_get;
	ret = upmic_add_led(p, &p->torch, "white:flash", 1, upmic_torch_set);
	if (!ret)
		ret = upmic_add_led(p, &p->kbd, "white:kbd_backlight", 15, upmic_kbd_set);
	if (!ret)
		ret = upmic_add_led(p, &p->vibra, "vibrator", 7, upmic_vibra_set);
	if (ret)
		return ret;

	{
		struct sched_attr attr = {
			.size = sizeof(attr),
			.sched_policy = SCHED_FIFO,
			.sched_priority = UPMIC_WDG_PRIO,
		};

		p->wdg_thread = kthread_create(upmic_wdg_thread, p, "ums9117-wdg");
		if (IS_ERR(p->wdg_thread))
			return PTR_ERR(p->wdg_thread);
		sched_setattr_nocheck(p->wdg_thread, &attr);
		wake_up_process(p->wdg_thread);
		ret = devm_add_action_or_reset(dev, upmic_wdg_stop_thread, p);
		if (ret)
			return ret;
	}

	/* headset: a failure leaves the rest of the PMIC working */
	ret = upmic_hs_init(p);
	if (ret)
		dev_warn(dev, "headset: %d\n", ret);

	/* power off and restart */
	ret = devm_register_sys_off_handler(dev, SYS_OFF_MODE_POWER_OFF,
					    SYS_OFF_PRIO_DEFAULT, upmic_power_off, p);
	if (!ret)
		ret = devm_register_sys_off_handler(dev, SYS_OFF_MODE_RESTART,
						    SYS_OFF_PRIO_DEFAULT, upmic_restart, p);
	if (ret)
		return ret;

	chg = charger_present(p);
	dev_info(dev, "PMIC ready (ADC %scalibrated, battery %d mV, charger %s, %lu ADI timeouts)\n",
		 p->adc_cal ? "" : "not ", battery_mv(p),
		 chg < 0 ? "unreadable" : chg ? "in" : "out", p->adi.timeouts);
	return 0;
}

static const struct of_device_id upmic_of_match[] = {
	{ .compatible = "itel,ums9117-pmic" },
	{ }
};
MODULE_DEVICE_TABLE(of, upmic_of_match);

static struct platform_driver upmic_driver = {
	.probe = upmic_probe,
	.driver = {
		.name = "ums9117-pmic",
		.of_match_table = upmic_of_match,
		.dev_groups = upmic_groups,
		.suppress_bind_attrs = true,
	},
};
module_platform_driver(upmic_driver);

MODULE_DESCRIPTION("itel IT9220 (UMS9117) SC2720 PMIC: RTC, battery, LEDs, power, headset");
MODULE_LICENSE("GPL");
