#ifndef WEAVER_HAPTICS_H
#define WEAVER_HAPTICS_H

/* Vibration motor and keypad backlight on the PMIC (haptics.c). Call after
 * fpdoom system init. Both return one when the register reads back as set;
 * that is the driver's state, not proof the motor turned or the LEDs lit. */
int weaver_vibrate_set(int level);   /* 0 off, 1..7 */
int weaver_keylight_set(int level);  /* 0 off, 1..15 */

#endif
