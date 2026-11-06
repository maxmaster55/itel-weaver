/* WeaverOS boot-path diagnostic. No Rust, heap, mutable globals or RTOS
 * state slots. Stock MMI continues normally underneath the moving band.
 * The stock update cadence drives the animation; this is not the full OS.
 */
#include <stdint.h>

#define STOCK_DISPATCH ((void *(*)(void **))0x88b0a779u)
#define STOCK_UPDATE ((int (*)(int))0x882ce7fbu)
#define STOCK_LCD ((int (*)(int,int,int,int,int,int))0x882baa15u)
#define GET_BUFFER ((uint16_t *(*)(void))0x81010609u)
#define GET_TICK ((uint32_t (*)(void))0x8151e24fu)
#define INVALIDATE ((int (*)(int,int,int,int,int))0x80eaa149u)

void *wos_entry_ext_signal(void **signal) {
    return STOCK_DISPATCH(signal);
}

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    return STOCK_LCD(a,b,c,d,e,f);
}

int wos_entry_mmi_update(int argument) {
    int result = STOCK_UPDATE(argument);
    uint16_t *pixels = GET_BUFFER();
    unsigned phase = (GET_TICK() / 80u) % 420u;
    unsigned x = 8u + (phase < 210u ? phase : 420u - phase);
    if (!pixels) return result;
    for (unsigned y = 0; y < 20; y++) {
        for (unsigned column = 0; column < 240; column++) {
            uint16_t colour = y == 19 ? 0xffff : 0x0841;
            if (y >= 5 && y < 14 && column >= x && column < x + 14)
                colour = 0x5e7f;
            pixels[y * 240 + column] = colour;
        }
    }
    INVALIDATE(0,0,0,239,19);
    return result;
}
