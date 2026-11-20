/* WeaverOS standalone: PMIC RTC, battery voltage and charger detect.
 *
 * Registers recovered from this phone's stock KernelImg (PAC build
 * 20240919) and matched against Linux's sc27xx drivers (sc2720 variant);
 * see docs/device.md (SD card, RTC and battery). ADI address = 0x40608000 + Linux offset.
 * Every wait is bounded; a failure returns -1 and the shell shows "--".
 */
#include <stdint.h>

extern uint32_t adi_read(uint32_t addr);
extern void adi_write(uint32_t addr, uint32_t value);
extern uint32_t sys_timer_ms(void);

/* ---------------------------------------------------------------- RTC */
#define RTC_SEC      0x40608200u /* counters: sec, min, hour, day */
#define RTC_SEC_UPD  0x40608210u /* update registers, same order */
#define RTC_INT_RAW  0x40608234u
#define RTC_INT_CLR  0x40608238u
#define RTC_UPD_DONE 0xf00u      /* sec/min/hour/day update finished */

static void rtc_read_once(uint32_t v[4]) {
	v[0] = adi_read(RTC_SEC) & 0x3f;
	v[1] = adi_read(RTC_SEC + 4) & 0x3f;
	v[2] = adi_read(RTC_SEC + 8) & 0x1f;
	v[3] = adi_read(RTC_SEC + 12) & 0xffff;
}

/* Days on the RTC's own counter and seconds into that day. */
int wos_rtc_read(uint32_t *days, uint32_t *sod) {
	uint32_t a[4], b[4];
	int i;
	for (i = 0; i < 3; i++) {
		rtc_read_once(a);
		rtc_read_once(b);
		/* Same value twice: no roll-over between the four reads. */
		if (a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3]) {
			if (a[0] > 59 || a[1] > 59 || a[2] > 23) return -1;
			*days = a[3];
			*sod = (a[2] * 60 + a[1]) * 60 + a[0];
			return 0;
		}
	}
	return -1;
}

int wos_rtc_write(uint32_t days, uint32_t sod) {
	uint32_t t0;
	if (days > 0xffff || sod >= 86400) return -1;
	adi_write(RTC_INT_CLR, RTC_UPD_DONE);
	adi_write(RTC_SEC_UPD, sod % 60);
	adi_write(RTC_SEC_UPD + 4, sod / 60 % 60);
	adi_write(RTC_SEC_UPD + 8, sod / 3600);
	adi_write(RTC_SEC_UPD + 12, days);
	/* The PMIC takes about 125 ms to latch the new time. */
	t0 = sys_timer_ms();
	while ((adi_read(RTC_INT_RAW) & RTC_UPD_DONE) != RTC_UPD_DONE)
		if (sys_timer_ms() - t0 > 300) return -1;
	adi_write(RTC_INT_CLR, RTC_UPD_DONE);
	return 0;
}

/* ------------------------------------------------------------- efuse */
#define ANA_MODULE_EN 0x40608c08u
#define EFUSE_DATA    0x40608304u
#define EFUSE_BLOCK   0x4060830cu
#define EFUSE_CTRL    0x40608310u
#define EFUSE_STATUS  0x40608314u

static int wait_bit(uint32_t addr, uint32_t bit, uint32_t ms) {
	uint32_t t0 = sys_timer_ms();
	while (!(adi_read(addr) & bit))
		if (sys_timer_ms() - t0 > ms) return -1;
	return 0;
}

static int efuse_read(uint32_t block) {
	int value = -1;
	adi_write(ANA_MODULE_EN, adi_read(ANA_MODULE_EN) | 0x40);
	adi_write(EFUSE_CTRL, adi_read(EFUSE_CTRL) | 4);
	if (!wait_bit(EFUSE_STATUS, 4, 20)) {
		adi_write(EFUSE_BLOCK, block);
		adi_write(EFUSE_CTRL, adi_read(EFUSE_CTRL) | 2);
		if (!wait_bit(EFUSE_STATUS, 0x10, 20)) value = adi_read(EFUSE_DATA) & 0xffff;
	}
	adi_write(EFUSE_CTRL, adi_read(EFUSE_CTRL) | 4);
	adi_write(ANA_MODULE_EN, adi_read(ANA_MODULE_EN) & ~0x40u);
	return value;
}

/* --------------------------------------------------------- battery ADC */
#define ADC_CTL     0x40608404u
#define ADC_CH_CFG  0x40608408u
#define ADC_DATA    0x40608450u
#define ADC_INT_CLR 0x40608458u
#define ADC_INT_RAW 0x40608460u
#define ADC_VBAT    5u
#define ADC_SCALE   3u /* bits 10:9; Linux sc2720 table for channel 5 */

static int adc_cal = -1;              /* 0 untried, 1 from efuse */
static int adc3600 = (128 + 605) * 4; /* raw at 3600 mV, typical part */
static int adc4200 = (128 + 728) * 4; /* raw at 4200 mV */

static void adc_calibrate(void) {
	int v = efuse_read(0x12);
	adc_cal = 0;
	if (v >= 0 && v != 0) {
		adc4200 = ((v & 0xff) + 728) * 4;
		adc3600 = ((v >> 8 & 0xff) + 605) * 4;
		adc_cal = 1;
	}
}

static int adc_raw(void) {
	uint32_t t0, v;
	adi_write(ADC_CTL, adi_read(ADC_CTL) | 1); /* enable (stock left it on) */
	adi_write(ADC_INT_CLR, adi_read(ADC_INT_CLR) | 1);
	v = adi_read(ADC_CH_CFG);
	v = (v & ~0x61fu) | ADC_VBAT | ADC_SCALE << 9;
	adi_write(ADC_CH_CFG, v);
	adi_write(ADC_CTL, adi_read(ADC_CTL) | 2); /* start */
	t0 = sys_timer_ms();
	while (!(adi_read(ADC_INT_RAW) & 1) && (adi_read(ADC_CTL) & 2))
		if (sys_timer_ms() - t0 > 10) {
			adi_write(ADC_CTL, adi_read(ADC_CTL) & ~2u);
			return -1;
		}
	v = adi_read(ADC_DATA) & 0xfff;
	adi_write(ADC_INT_CLR, adi_read(ADC_INT_CLR) | 1);
	return (int)v;
}

static int last_raw = -1;

/* Battery voltage in mV (median of three conversions), or -1. */
int wos_battery_mv(void) {
	int r[3], i, t, mv;
	if (adc_cal < 0) adc_calibrate();
	for (i = 0; i < 3; i++)
		if ((r[i] = adc_raw()) < 0) return -1;
	if (r[0] > r[1]) t = r[0], r[0] = r[1], r[1] = t;
	if (r[1] > r[2]) t = r[1], r[1] = r[2], r[2] = t;
	if (r[0] > r[1]) t = r[0], r[0] = r[1], r[1] = t;
	last_raw = r[1];
	if (adc4200 <= adc3600) return -1;
	mv = 3600 + 600 * (r[1] - adc3600) / (adc4200 - adc3600);
	/* Outside what a 1-cell Li-ion can show: the reading is wrong. */
	return mv < 2800 || mv > 4600 ? -1 : mv;
}
int wos_battery_raw(void) { return last_raw; }
int wos_battery_calibrated(void) { return adc_cal; }

/* ------------------------------------------------------------- charger */
#define ANA_CHGR_STATUS 0x40608e14u

int wos_charger_present(void) {
	return (adi_read(ANA_CHGR_STATUS) >> 3) & 1;
}
