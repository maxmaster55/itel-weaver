#include <stdint.h>
#include "torch.h"

/* ADI access is supplied by fpdoom's UMS9117 system layer. The board mapping,
 * clock gates and current setting are recovered from this phone's KernelImg;
 * see docs/10-torch.md. There is no GPIO number to guess here.
 */
extern uint32_t adi_read(uint32_t addr);
extern void adi_write(uint32_t addr, uint32_t value);

#define ANA_MODULE_ENABLE 0x40608c08u
#define ANA_RTC_ENABLE    0x40608c10u
#define ANA_FLASH_CTRL    0x40608df4u
#define FLASH_ENABLE      0x8000u

int weaver_torch_get(void)
{
    return (adi_read(ANA_FLASH_CTRL) & FLASH_ENABLE) != 0;
}

int weaver_torch_set(int on)
{
    uint32_t value;
    on = on != 0;
    if (on) {
        /* Stock analog init: shared LED module and flashlight RTC clock. */
        adi_write(ANA_MODULE_ENABLE, adi_read(ANA_MODULE_ENABLE) | 0x200u);
        adi_write(ANA_RTC_ENABLE, adi_read(ANA_RTC_ENABLE) | 0x1000u);
        /* Stock fixed flashlight current selection is 7. ANA(channel 5, 90)
         * eventually treats any nonzero value as enable; 90 is not PWM.
         */
        value = (adi_read(ANA_FLASH_CTRL) & ~0x800fu) | FLASH_ENABLE | 7u;
    } else {
        value = adi_read(ANA_FLASH_CTRL) & ~FLASH_ENABLE;
    }
    adi_write(ANA_FLASH_CTRL, value);
    return weaver_torch_get() == on;
}
