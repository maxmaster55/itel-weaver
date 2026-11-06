#ifndef WEAVER_TORCH_H
#define WEAVER_TORCH_H

/* Stock IT9220 PMIC flashlight control. Call after fpdoom system init.
 * set returns one when the controller enable bit reads back as requested.
 * get returns the controller enable bit, not an optical measurement.
 */
int weaver_torch_set(int on);
int weaver_torch_get(void);

#endif
