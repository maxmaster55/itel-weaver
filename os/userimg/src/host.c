/* WeaverOS hosted on the stock kernel -- step-counting build.
 *
 * Device facts so far (all on the phone):
 *   - A full-screen flush from our hook never reboots (green probe).
 *   - Pixels reach the panel only when the stock screen update ran first on
 *     that pass (green shows then; black otherwise). Proven path = call
 *     STOCK_UPDATE, draw into GET_BUFFER(), INVALIDATE.
 *   - The real build (light render path, no timer) rebooted at the takeover
 *     with nothing shown, i.e. before its first frame.
 *
 * Earlier step counters were drawn WITHOUT the stock update first, so they
 * never displayed and told us nothing. This build counts steps on the proven
 * path: on each step's pass it first paints green with N black bars (so the
 * count is on the panel before the risky action runs -- INVALIDATE waits for
 * the DMA), then performs that step. The bar count visible at a reboot is the
 * step that killed it:
 *
 *   1 bar  taking over (state word only)         2 bars  claiming the heap state block
 *   3 bars wos_init_own (shell + own buffers)    4 bars  first wos_frame
 *   5 bars first copy + flush                    WeaverOS visible = live
 *
 * It uses the startup path the surviving bisect used (wos_init_own: shell with
 * its own heap framebuffer, then copy into the stock buffer), not the newer
 * render-into-the-stock-buffer path, which has never run on the device.
 *
 * No timer (a timer callback that allocates from interrupt context asserts).
 * Repaints are driven by keypresses and stock's own signal cadence.
 * Keys go to WeaverOS once live; * and # held 3 s hands back to stock.
 * Built with glue.c -DWOS_DIAG.
 */
#include <stdint.h>
#include <stddef.h>

#define STOCK_DISPATCH ((void *(*)(void **))0x88b0a779u)
#define STOCK_UPDATE   ((int (*)(int))0x882ce7fbu)
#define STOCK_LCD      ((int (*)(int, int, int, int, int, int))0x882baa15u)
#define GET_BUFFER     ((uint16_t *(*)(void))0x81010609u)
#define GET_TICK       ((uint32_t (*)(void))0x8151e24fu)
#define INVALIDATE     ((int (*)(int, int, int, int, int))0x80eaa149u)
#define SCI_ALLOC      ((void *(*)(uint32_t, uint32_t, const char *, uint32_t))0x8151e879u)

#define LCD_RAW_SLOT   (*(uint32_t volatile *)0x81c20038u)
#define POOL_BASE      0x81c903d4u
#define POOL_MAGIC     (*(uint32_t volatile *)(POOL_BASE + 0u))
#define POOL_AVAIL     (*(uint32_t volatile *)(POOL_BASE + 8u))
#define POOL_MAGIC_OK  0x42595445u

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define TAKEN_TAG  0x47524e00u /* 'GRN\0' | step, used before the state block exists */
#define P_APP      21u
#define T_READY_MS 30000u
#define HEAP_START 1048576u
#define GREEN      0x07e0u
#define BLACK      0x0000u

extern void *wos_init_own(uint32_t now);
extern uint32_t wos_frame(void *os, uint32_t now);
extern const uint16_t *wos_fb_pixels(void *os);
extern void wos_key(void *os, uint32_t code, uint32_t now);
extern void wos_key_up(void *os, uint32_t code);

enum { ST_CLAIMED = 2, ST_INITED = 3, ST_FRAMED = 4, ST_LIVE = 5 };

typedef struct {
    uint32_t magic;
    void *os;
    size_t text_size;
    uint32_t step;
    uint32_t to_stock;
    uint32_t star_down, hash_down;
} Host;

static uint32_t *app_thread(void) {
    uint32_t *thread = *(uint32_t **)0x81c21f78u;
    uintptr_t a = (uintptr_t)thread;
    if (a < 0x80000008u || a > 0x83fff000u || (a & 3u)) return NULL;
    if (thread[-2] != 0x20021201u || thread[-1] != P_APP) return NULL;
    return thread;
}

static Host *host(void) {
    uint32_t *t = app_thread();
    if (!t) return NULL;
    Host *h = (Host *)t[25];
    uintptr_t a = (uintptr_t)h;
    if (a >= 0x80000000u && a <= 0x84000000u - sizeof(Host) && !(a & 3u) && h->magic == HOST_MAGIC)
        return h;
    return NULL;
}

size_t *wos_text_size_slot(void) {
    static const size_t fallback = 0; /* rodata; never written */
    Host *h = host();
    return h ? &h->text_size : (size_t *)&fallback;
}

static uint32_t heap_free(void) {
    return POOL_MAGIC == POOL_MAGIC_OK ? POOL_AVAIL : 0u;
}

/* Proven display path: green screen with n black bars, flushed synchronously. */
static void bars(uint32_t n) {
    uint16_t *px = GET_BUFFER();
    if (!px) return;
    for (int i = 0; i < 240 * 320; i++) px[i] = GREEN;
    for (uint32_t k = 0; k < n && k < 6u; k++) {
        int x0 = 12 + (int)k * 38;
        for (int y = 40; y < 120; y++)
            for (int x = x0; x < x0 + 26; x++) px[y * 240 + x] = BLACK;
    }
    INVALIDATE(0, 0, 0, 239, 319);
}

/* Stock backlight controls (both proven on the device by the blink builds). */
#define ADI_RD  ((uint32_t (*)(uint32_t))0x8102f9b9u)
#define ADI_WR  ((void (*)(uint32_t, uint32_t))0x8102f9e3u)
#define BL_SET  ((void (*)(uint32_t))0x8105ae79u)
static void backlight_on(void) {
    ADI_WR(0x40608480u, ADI_RD(0x40608480u) | 0x1000u);
    BL_SET(100u);
}

/* Copy WeaverOS's own frame into the stock buffer and flush (bisect path).
 * The backlight is forced on first, so a dark frame is never mistaken for
 * "screen off", and stock's idle timeout cannot black it out. */
static void present(Host *h) {
    backlight_on();
    uint16_t *px = GET_BUFFER();
    const uint16_t *src = wos_fb_pixels(h->os);
    if (!px || !src) return;
    for (int i = 0; i < 240 * 320; i++) px[i] = src[i];
    /* Live marker: a small green square top-right on every WeaverOS frame, so a
     * dark boot-animation frame is distinguishable from "nothing drawn". */
    for (int y = 4; y < 20; y++)
        for (int x = 220; x < 236; x++) px[y * 240 + x] = GREEN;
    INVALIDATE(0, 0, 0, 239, 319);
}

/* Diagnostic: keys are forwarded to STOCK (not swallowed), exactly as in the
 * green probe that stayed up while the owner pressed keys. That keeps stock's
 * idle/backlight timer reset. WeaverOS also sees the key, so it reacts too. */
void *wos_entry_ext_signal(void **signal) {
    Host *h = host();
    if (h && !h->to_stock && h->step >= ST_LIVE && h->os && signal && *signal) {
        uint8_t *sig = (uint8_t *)*signal;
        uint16_t code = *(uint16_t *)(sig + 0);
        uint32_t sender = *(uint32_t *)(sig + 12);
        if (sender == 2 && (code == 0x201 || code == 0x202)) {
            uint32_t key = *(uint32_t *)(sig + 16);
            if (code == 0x201) wos_key(h->os, key, GET_TICK());
            else wos_key_up(h->os, key);
        }
    }
    return STOCK_DISPATCH(signal); /* always forwarded */
}

/* Pure pass-through, always (the only gate behaviour proven on the device).
 * Stock's flush then shows for a moment each pass, but our present() runs
 * right after the stock update on every pass, so WeaverOS is what stays. */
int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    return STOCK_LCD(a, b, c, d, e, f);
}

int wos_entry_mmi_update(int argument) {
    int result = STOCK_UPDATE(argument); /* always first: sets up the display path */

    uint32_t *t = app_thread();
    if (!t) return result;

    Host *h = host();
    if (h && h->to_stock) return result;
    uint32_t now = GET_TICK();

    if (!h) {
        if (t[25] != (TAKEN_TAG | 1u)) {
            /* Step 1: take over with a plain state word, nothing allocated. */
            if (now < T_READY_MS || LCD_RAW_SLOT == 0u || heap_free() < HEAP_START) return result;
            t[25] = TAKEN_TAG | 1u;
            bars(1);
            return result;
        }
        /* Step 2 (next pass): claim the heap state block. */
        bars(2);
        Host *n = (Host *)SCI_ALLOC(sizeof(Host), 0x44444444u, "weaveros-host", 1);
        if (!n) return result;
        uint8_t *b = (uint8_t *)n;
        for (size_t i = 0; i < sizeof(Host); i++) b[i] = 0;
        n->magic = HOST_MAGIC;
        n->step = ST_CLAIMED;
        t[25] = (uint32_t)n;
        return result;
    }

    if (h->step == ST_CLAIMED) {
        bars(3); /* Step 3: shell init, the bisect's proven path */
        h->os = wos_init_own(now);
        if (!h->os) { h->to_stock = 1; return result; }
        h->step = ST_INITED;
        return result;
    }
    if (h->step == ST_INITED) {
        bars(4); /* Step 4: first frame into WeaverOS's own buffer */
        (void)wos_frame(h->os, now);
        h->step = ST_FRAMED;
        return result;
    }
    if (h->step == ST_FRAMED) {
        bars(5); /* Step 5: first copy + flush */
        h->step = ST_LIVE;
        present(h);
        return result;
    }

    /* Live: redraw and present every pass (keys + stock's cadence). */
    (void)wos_frame(h->os, now);
    present(h);
    return result;
}
