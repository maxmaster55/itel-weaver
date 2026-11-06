/* WeaverOS takeover PROBE -- isolates the silent reboot. NOT the product build.
 *
 * Owner result on the real phone: backlight ON, screen BLACK, ~1-2 s, then a
 * silent reboot -- no WeaverOS, no white block. The screen was awake, so either
 * nothing we drew reached the panel, or the flush itself rebooted the phone.
 *
 * Kernel evidence (verified in IDA): LCD_InvalidateRect (0x80eaa149) ends in a
 * DMA-done wait that asserts "lcd invalidate timeout" (lcd.c:1139) -> silent
 * reboot if the LCD DMA does not finish in time. Every recent image called the
 * stock screen update AND our own full-screen flush on the SAME pass, so our
 * flush raced stock's DMA -- the exact way to trip that timeout.
 *
 * This probe does ONE thing, with nothing else in the way (no allocator, no
 * Rust init, no timer, and -- once it takes over -- no stock update to race):
 * after stock has booted for 30 s and owns a real LCD buffer, it paints the
 * WHOLE screen GREEN and flushes once. Then it holds. The outcome tells us
 * which of three things is true:
 *
 *   SOLID GREEN, stays up      -> our flush works; the reboots were the race
 *                                 with stock's flush (and/or wos_init). Fix: do
 *                                 the WeaverOS flush on a pass that does NOT
 *                                 call the stock update.
 *   BLACK, stays up (no reboot)-> our flush SUCCEEDS but stock's UI layers are
 *                                 composited over our pixels. Fix: draw through
 *                                 the right layer / disable stock layers.
 *   BLACK, then reboots        -> the flush from our hook asserts by itself
 *                                 (LCD not ours to drive this way). Fix: pivot
 *                                 to letting stock push our pixels, or the
 *                                 standalone route.
 *
 * It uses t[25] only as a one-word "taken over" flag (a single word write to
 * the P_APP thread's own entry-parameter slot, exactly as the surviving bisect
 * did) -- the heap allocator is deliberately not touched here.
 *
 * Built with glue.c -DWOS_DIAG (which also supplies the allocator for the real
 * build; unused by this probe).
 */
#include <stdint.h>
#include <stddef.h>

#define STOCK_DISPATCH ((void *(*)(void **))0x88b0a779u)
#define STOCK_UPDATE   ((int (*)(int))0x882ce7fbu)
#define STOCK_LCD      ((int (*)(int, int, int, int, int, int))0x882baa15u)
#define GET_BUFFER     ((uint16_t *(*)(void))0x81010609u)
#define GET_TICK       ((uint32_t (*)(void))0x8151e24fu)
#define INVALIDATE     ((int (*)(int, int, int, int, int))0x80eaa149u)

#define LCD_RAW_SLOT   (*(uint32_t volatile *)0x81c20038u)

#define TAKEN_FLAG 0x4e525721u /* 'GRN!' marker in t[25] */
#define GREEN      0x07e0u
#define P_APP      21u
#define T_READY_MS 30000u

static uint32_t *app_thread(void) {
    uint32_t *thread = *(uint32_t **)0x81c21f78u;
    uintptr_t a = (uintptr_t)thread;
    if (a < 0x80000008u || a > 0x83fff000u || (a & 3u)) return NULL;
    if (thread[-2] != 0x20021201u || thread[-1] != P_APP) return NULL;
    return thread;
}

static int taken(uint32_t *t) { return t && t[25] == TAKEN_FLAG; }

/* glue.c -DWOS_DIAG expects this symbol; the probe keeps it trivial. */
size_t *wos_text_size_slot(void) {
    static const size_t fallback = 0; /* rodata; never written */
    return (size_t *)&fallback;
}

static void paint_green(void) {
    uint16_t *px = GET_BUFFER();
    if (!px) return;
    for (int i = 0; i < 240 * 320; i++) px[i] = GREEN;
    INVALIDATE(0, 0, 0, 239, 319); /* the single flush under test */
}

/* Keep everything else as stock as possible. */
void *wos_entry_ext_signal(void **signal) { return STOCK_DISPATCH(signal); }

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    if (taken(app_thread())) return 0; /* once green is up, don't let stock repaint over it */
    return STOCK_LCD(a, b, c, d, e, f);
}

int wos_entry_mmi_update(int argument) {
    uint32_t *t = app_thread();
    if (!t) return STOCK_UPDATE(argument); /* not the UI task: stock as normal */

    if (t[25] == TAKEN_FLAG) {
        /* Already took over. Do NOT call the stock update (no DMA race) and do
         * NOT re-flush; the green frame should simply persist in the buffer. */
        return 0;
    }

    /* Still stock's phase: let it boot and own the screen until it has settled
     * and allocated a real LCD buffer. */
    if (GET_TICK() < T_READY_MS || LCD_RAW_SLOT == 0u) return STOCK_UPDATE(argument);

    /* Take over on THIS pass without first calling the stock update, so our one
     * flush is the only LCD operation in flight. */
    t[25] = TAKEN_FLAG;
    paint_green();
    return 0;
}
