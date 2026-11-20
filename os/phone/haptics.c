#include <stdint.h>
#include "haptics.h"

/* Vibration motor and keypad backlight: two PMIC (SC2720) current drivers,
 * reached over ADI like the flashlight (torch.c). Recovered from the stock
 * kernel's analog_phy.c, the same file and table docs/device.md traces:
 *
 *   0x80f46e4c  analog init: module enable 0x40608c08 |= 0x200,
 *               RTC clock enable 0x40608c10 |= 0x80 and |= 0x1000
 *   0x80f46f50  keypad light(level): 0x40608df8 = (reg & 0x0fff) | level << 12,
 *               then clear bit 11 (power down); off = set bit 11. Level 1..15.
 *   0x80f46f98  vibrator(level): 0x40608e00 |= level (1..7), then clear bits
 *               8 and 9 (power down); off = set bits 8 and 9. Its trace says
 *               "Vibrator vlaue = %d V,POWER_ON" with level + 28, i.e. tenths
 *               of a volt: level 1 = 2.9 V, 7 = 3.5 V.
 *
 * Verified in firmware only (docs/device.md). The motor and the LEDs still need the
 * owner's test on the phone. */
extern uint32_t adi_read(uint32_t addr);
extern void adi_write(uint32_t addr, uint32_t value);

#define ANA_MODULE_ENABLE 0x40608c08u
#define ANA_RTC_ENABLE    0x40608c10u
#define ANA_KPLED_CTRL    0x40608df8u
#define KPLED_PD          0x0800u
#define ANA_VIBR_CTRL     0x40608e00u
#define VIBR_PD           0x0300u
#define VIBR_LEVEL_MASK   0x0007u

static void ana_enable(void)
{
    adi_write(ANA_MODULE_ENABLE, adi_read(ANA_MODULE_ENABLE) | 0x200u);
    adi_write(ANA_RTC_ENABLE, adi_read(ANA_RTC_ENABLE) | 0x1080u);
}

/* level 0 = off, 1..7 = drive strength. Returns 1 if the register reads
 * back as set. The caller bounds the time (weaver_vibrate_poll). */
int weaver_vibrate_set(int level)
{
    uint32_t v;
    if (level < 0) level = 0;
    if (level > 7) level = 7;
    if (level) {
        ana_enable();
        /* Stock ORs the level in; we also clear the old one, so a lower
         * level after a higher one takes effect. */
        v = (adi_read(ANA_VIBR_CTRL) & ~VIBR_LEVEL_MASK) | (uint32_t)level;
        adi_write(ANA_VIBR_CTRL, v);
        adi_write(ANA_VIBR_CTRL, adi_read(ANA_VIBR_CTRL) & ~VIBR_PD);
        return (adi_read(ANA_VIBR_CTRL) & (VIBR_PD | VIBR_LEVEL_MASK)) == (uint32_t)level;
    }
    adi_write(ANA_VIBR_CTRL, adi_read(ANA_VIBR_CTRL) | VIBR_PD);
    return (adi_read(ANA_VIBR_CTRL) & VIBR_PD) == VIBR_PD;
}

/* level 0 = off, 1..15 = LED current step. Returns 1 on a good readback. */
int weaver_keylight_set(int level)
{
    uint32_t v;
    if (level < 0) level = 0;
    if (level > 15) level = 15;
    if (level) {
        ana_enable();
        v = (adi_read(ANA_KPLED_CTRL) & 0x0fffu) | (uint32_t)level << 12;
        adi_write(ANA_KPLED_CTRL, v);
        adi_write(ANA_KPLED_CTRL, adi_read(ANA_KPLED_CTRL) & ~KPLED_PD);
        return (adi_read(ANA_KPLED_CTRL) & (0xf000u | KPLED_PD)) == (uint32_t)level << 12;
    }
    adi_write(ANA_KPLED_CTRL, adi_read(ANA_KPLED_CTRL) | KPLED_PD);
    return (adi_read(ANA_KPLED_CTRL) & KPLED_PD) != 0;
}
