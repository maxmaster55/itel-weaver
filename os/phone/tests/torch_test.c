/* Test the production torch driver with an in-memory ADI transport.
 * No phone, USB device or physical register is accessed.
 */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include "../torch.h"

static uint32_t module, rtc, flash;
static unsigned clock_writes;
static int ignore_flash_write;

uint32_t adi_read(uint32_t address)
{
    switch (address) {
    case 0x40608c08: return module;
    case 0x40608c10: return rtc;
    case 0x40608df4: return flash;
    default: assert(!"driver accessed an unexpected ADI register"); return 0;
    }
}

void adi_write(uint32_t address, uint32_t value)
{
    switch (address) {
    case 0x40608c08: module = value; clock_writes++; break;
    case 0x40608c10: rtc = value; clock_writes++; break;
    case 0x40608df4:
        if (!ignore_flash_write) flash = value;
        break;
    default: assert(!"driver wrote an unexpected ADI register");
    }
}

static void check_state(uint32_t initial)
{
    uint32_t configured;
    unsigned writes_before_off;
    module = initial;
    rtc = initial;
    flash = initial;
    clock_writes = 0;

    assert(weaver_torch_get() == ((initial & 0x8000u) != 0));
    assert(weaver_torch_set(1));
    assert(weaver_torch_get());
    assert(module == (initial | 0x200u));
    assert(rtc == (initial | 0x1000u));
    assert(clock_writes == 2);
    assert((flash & 0xfu) == 7u); /* stock fixed current selection */
    assert((flash & ~0x800fu) == (initial & ~0x800fu));

    configured = flash;
    assert(weaver_torch_set(1));
    assert(flash == configured); /* repeated enable remains stable */

    writes_before_off = clock_writes;
    assert(weaver_torch_set(0));
    assert(!weaver_torch_get());
    assert(flash == (configured & ~0x8000u));
    assert(clock_writes == writes_before_off);
    assert(weaver_torch_set(0));
    assert(flash == (configured & ~0x8000u));

    assert(weaver_torch_set(-1)); /* C ABI treats any nonzero as enable */
    assert(flash == configured);
}

int main(void)
{
    static const uint32_t states[] = {0, 0xffffu, 0x3456u, 0xaaaau, 0x5555u};
    unsigned index;
    for (index = 0; index < sizeof(states) / sizeof(states[0]); index++)
        check_state(states[index]);

    /* Report failed hardware readback instead of returning optimistic state. */
    ignore_flash_write = 1;
    flash = 0x1237u;
    assert(!weaver_torch_set(1));
    assert(!weaver_torch_get());
    flash = 0x9237u;
    assert(!weaver_torch_set(0));
    assert(weaver_torch_get());
    puts("torch: enable, disable, preserved bits and failed readback passed");
    return 0;
}
