/* WeaverOS hosted on the stock kernel. The real build, structured to match the
 * one hosted image that stayed up on the device (the bisect), now that the
 * probes have settled how the display and the reboot actually behave.
 *
 * What the device proved (2026-11-06 night):
 *   - Driving the LCD from our hook does NOT reboot the phone. A probe that
 *     flushed a full green frame ran fine.
 *   - Our pixels only reach the panel on a pass where the stock screen update
 *     ran first (it sets up the display pipeline). So: call STOCK_UPDATE first
 *     every pass, then draw over it. Green then showed on the device.
 *   - The silent reboots were never the LCD. The rebooting builds all added a
 *     40 ms period timer whose callback allocates a signal from interrupt
 *     context; SCI_ALLOC in that context returns an error, which SCI turns into
 *     an assert -> silent reboot. The surviving bisect never used a timer. So
 *     this build has NO timer: WeaverOS repaints on each stock screen update
 *     (stock posts signals to this task roughly once a second) and on every
 *     keypress. That is enough to run and navigate; smooth animation comes once
 *     a safe periodic wake-up is in place.
 *
 * Flow (one step per pass, like the bisect, after stock has settled):
 *   gate (30 s, LCD buffer allocated, app pool has room)
 *     -> claim a heap state block in the P_APP slot
 *     -> wos_init(now, LCD buffer): the light path, renders straight into the
 *        stock scan-out buffer, small allocations only
 *     -> live: every pass, stock update first, then wos_frame redraws the whole
 *        screen into the buffer and we flush it; stock's own paint is dropped
 *        at lcd_gate so only WeaverOS reaches the panel (no flicker).
 *
 * Keys go to WeaverOS once live; holding * and # for 3 s hands back to stock.
 * If the shell can't initialise, we stay out of the way and stock keeps running.
 * Built with glue.c -DWOS_DIAG (allocator, services, fault screen).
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

/* App heap (tag 0x44444444): TX_BYTE_POOL at 0x81C903D4, +0 magic 'BYTE',
 * +8 available bytes. Plain RAM reads, no call into the allocator. */
#define POOL_BASE      0x81c903d4u
#define POOL_MAGIC     (*(uint32_t volatile *)(POOL_BASE + 0u))
#define POOL_AVAIL     (*(uint32_t volatile *)(POOL_BASE + 8u))
#define POOL_MAGIC_OK  0x42595445u

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define P_APP      21u
#define T_READY_MS 30000u
#define STEP_MS    2500u
#define HEAP_START 1048576u
#define HEAP_INIT  262144u

extern void *wos_init(uint32_t now, uint16_t *fb);
extern uint32_t wos_frame(void *os, uint32_t now);
extern const uint16_t *wos_fb_pixels(void *os);
extern void wos_key(void *os, uint32_t code, uint32_t now);
extern void wos_key_up(void *os, uint32_t code);

enum { ST_ALLOC = 1, ST_LIVE = 2 };

typedef struct {
    uint32_t magic;
    void *os;
    size_t text_size;
    uint32_t step;
    uint32_t t0;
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

/* wos_frame has already rendered into the stock buffer; just flush. Runs after
 * the stock update returned, so the LCD path is set up and its mutex is free. */
static void present(void) {
    INVALIDATE(0, 0, 0, 239, 319);
}

void *wos_entry_ext_signal(void **signal) {
    Host *h = host();
    if (!h || h->to_stock || h->step < ST_LIVE || !h->os || !signal || !*signal)
        return STOCK_DISPATCH(signal);
    uint8_t *sig = (uint8_t *)*signal;
    uint16_t code = *(uint16_t *)(sig + 0);
    uint32_t sender = *(uint32_t *)(sig + 12);

    if (sender == 2 && (code == 0x201 || code == 0x202)) {
        uint32_t key = *(uint32_t *)(sig + 16);
        uint32_t now = GET_TICK();
        if (code == 0x201) {
            if (key == 0x2a) h->star_down = now ? now : 1;
            if (key == 0x23) h->hash_down = now ? now : 1;
        } else {
            if (key == 0x2a) h->star_down = 0;
            if (key == 0x23) h->hash_down = 0;
        }
        if (h->star_down && h->hash_down) {
            uint32_t e = h->star_down < h->hash_down ? h->star_down : h->hash_down;
            if (now - e >= 3000u) { h->to_stock = 1; return STOCK_DISPATCH(signal); }
        }
        if (code == 0x201) wos_key(h->os, key, now);
        else wos_key_up(h->os, key);
        return NULL; /* swallowed; the APP loop frees the signal */
    }
    return STOCK_DISPATCH(signal);
}

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    Host *h = host();
    if (h && !h->to_stock && h->step >= ST_LIVE) return 0; /* drop stock's paint once we're live */
    return STOCK_LCD(a, b, c, d, e, f);
}

int wos_entry_mmi_update(int argument) {
    int result = STOCK_UPDATE(argument); /* display pipeline + keep stock alive; short */

    uint32_t *t = app_thread();
    if (!t) return result;

    Host *h = host();
    if (h && h->to_stock) return result;

    uint32_t now = GET_TICK();

    if (!h) {
        if (now < T_READY_MS || LCD_RAW_SLOT == 0u || heap_free() < HEAP_START) return result;
        Host *n = (Host *)SCI_ALLOC(sizeof(Host), 0x44444444u, "weaveros-host", 1);
        if (!n) return result;
        uint8_t *b = (uint8_t *)n;
        for (size_t i = 0; i < sizeof(Host); i++) b[i] = 0;
        n->magic = HOST_MAGIC;
        n->step = ST_ALLOC;
        n->t0 = now ? now : 1;
        t[25] = (uint32_t)n;
        return result;
    }

    if (h->step == ST_ALLOC) {
        if (now - h->t0 < STEP_MS || heap_free() < HEAP_INIT) return result;
        h->os = wos_init(now, GET_BUFFER());
        if (!h->os) { h->to_stock = 1; return result; }
        h->step = ST_LIVE;
        /* fall through to draw the first frame this pass */
    }

    /* Live: redraw the whole screen over stock's freshly-composited frame and
     * flush. Driven by stock's screen-update cadence and by keypresses. */
    (void)wos_frame(h->os, now);
    present();
    return result;
}
