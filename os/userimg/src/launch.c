/* WeaverOS launcher UserImg: hand the phone to the standalone RAM WeaverOS.
 *
 * The owner's choice (2026-11-06): no stock UI at all. The stock kernel boots
 * as normal (it sets up DRAM, clocks, power, the panel); the first time the
 * stock app task reaches its UI update -- before the stock UI draws anything
 * -- we stop the stock OS for good and start the RAM build of WeaverOS (the
 * fpdoom-based os/phone build that runs perfectly when loaded over USB),
 * built with STANDALONE=1 so it needs no PC.
 *
 * Hand-off, using stock kernel functions (no hand-written system-register code;
 * the RAM build's own start code turns the MMU and caches off and builds its
 * own tables, exactly as when FDL1 starts it):
 *   1. with the kernel still alive, copy the embedded image into a stock heap
 *      block (reading the blob may demand-page from NAND, which needs the kernel);
 *   2. mask IRQ and FIQ with the kernel's own functions (threadx_os.c);
 *   3. copy the image to its load address 0x80100000 (stock code lives there,
 *      which is why interrupts must already be off and nothing stock may run);
 *   4. clean the whole D-cache with MMU_DmaCacheSync (mmu.c), so the image is
 *      in RAM when the RAM build turns the caches off;
 *   5. jump to 0x80100200 in ARM state (after the 0x200-byte DHTB header).
 * The RAM build stops the stock hardware watchdog as its first step.
 *
 * The modem is not started (no stock OS any more): no calls in this image.
 */
#include <stdint.h>
#include <stddef.h>

#define STOCK_DISPATCH ((void *(*)(void **))0x88b0a779u)
#define STOCK_UPDATE   ((int (*)(int))0x882ce7fbu)
#define STOCK_LCD      ((int (*)(int, int, int, int, int, int))0x882baa15u)
#define SCI_ALLOC      ((void *(*)(uint32_t, uint32_t, const char *, uint32_t))0x8151e879u)
#define IRQ_DISABLE    ((int (*)(void))0x81519ddbu)            /* threadx_os.c:670 */
#define FIQ_DISABLE    ((int (*)(void))0x8151acebu)            /* threadx_os.c:751 */
#define CACHE_SYNC     ((void (*)(uint32_t, uint32_t, uint32_t))0x811e44fdu) /* MMU_DmaCacheSync */

#define LOAD_ADDR  0x80100000u
#define ENTRY_ADDR 0x80100200u

extern const uint8_t wos_ram_image[];
extern const uint8_t wos_ram_image_end[];

void *wos_entry_ext_signal(void **signal) { return STOCK_DISPATCH(signal); }
int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) { return STOCK_LCD(a, b, c, d, e, f); }

/* Steps 2-5. Kept in its own small, aligned section so it sits in one blob page
 * that is already resident when it starts (it is entered from the same page
 * group's caller); it touches nothing in the stock code area it overwrites. */
__attribute__((noinline, noreturn, section(".text.wos_handoff"), aligned(64)))
static void handoff(const uint32_t *src, uint32_t words) {
    (void)IRQ_DISABLE();
    (void)FIQ_DISABLE();
    volatile uint32_t *dst = (volatile uint32_t *)LOAD_ADDR;
    for (uint32_t i = 0; i < words; i++) dst[i] = src[i];
    CACHE_SYNC(LOAD_ADDR, 0x100000u, 0u); /* > 4 KB: whole-cache clean+invalidate */
    ((void (*)(void))ENTRY_ADDR)();        /* even address: BLX switches to ARM */
    for (;;) {}
}

/* Progress blinks (see sys_diag_blink in the RAM build). While the kernel is
 * alive, use ITS functions: the PMIC bus accessors behind the stock
 * "LCMBackLight ON/OFF" routine (sub_80f470fe: clearing bit 12 of ADI
 * 0x40608480 turns the backlight off) and LCD_SetBackLightBrightness. */
#define GET_TICK  ((uint32_t (*)(void))0x8151e24fu)
#define ADI_RD    ((uint32_t (*)(uint32_t))0x8102f9b9u)
#define ADI_WR    ((void (*)(uint32_t, uint32_t))0x8102f9e3u)
#define BL_SET    ((void (*)(uint32_t))0x8105ae79u)       /* brightness 0..100 */
#define BL_REG    0x40608480u
static void wait_ms(uint32_t ms) { uint32_t t = GET_TICK(); while (GET_TICK() - t < ms) {} }
static void blink(void) {
    uint32_t v = ADI_RD(BL_REG);
    ADI_WR(BL_REG, v & ~0x1000u);
    BL_SET(0);
    wait_ms(400);
    ADI_WR(BL_REG, v | 0x1000u);
    BL_SET(100);
    wait_ms(700);
}

int wos_entry_mmi_update(int argument) {
    blink(); /* 1: launcher reached (first stock UI update) */
    uint32_t size = (uint32_t)(wos_ram_image_end - wos_ram_image);
    uint32_t words = (size + 3u) / 4u;
    /* Sanity: a broken build must never jump into garbage. */
    if (size < 0x1000u || size > 0x200000u ||
        wos_ram_image[0] != 'D' || wos_ram_image[1] != 'H' ||
        wos_ram_image[2] != 'T' || wos_ram_image[3] != 'B')
        return STOCK_UPDATE(argument);

    uint32_t *stage = (uint32_t *)SCI_ALLOC(words * 4u, 0x44444444u, "weaveros-launch", 1);
    uintptr_t a = (uintptr_t)stage;
    /* The staging copy must not lie where the image is going. */
    if (!stage || (a & 3u) || (a < LOAD_ADDR + words * 4u && a + words * 4u > LOAD_ADDR))
        return STOCK_UPDATE(argument);

    const uint32_t *img = (const uint32_t *)wos_ram_image;
    for (uint32_t i = 0; i < words; i++) stage[i] = img[i]; /* may demand-page: kernel alive */
    blink(); /* 2: image staged, jumping */
    handoff(stage, words);
}
