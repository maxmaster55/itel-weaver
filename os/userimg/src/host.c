/* WeaverOS hosted on the stock kernel, with the stock UI never running.
 *
 * Owner's direction (2026-11-06): build WeaverOS around their kernel. The
 * kernel (scheduler, memory, power, watchdog, modem) runs untouched; the stock
 * UI task's loop (APP_Task) keeps turning, but:
 *   - the stock screen update (0x882ce7fa) is NEVER called, so no stock window
 *     ever paints, and any stock LCD flush that still happens is dropped;
 *   - WeaverOS is the UI: its frame is copied into the kernel's LCD buffer and
 *     flushed with the kernel's LCD_InvalidateRect, with nobody else drawing;
 *   - a kernel period timer posts a small tick signal to the task, so WeaverOS
 *     animates (the loop otherwise sleeps until a signal arrives);
 *   - keys go to WeaverOS; every other signal (modem, SIM, battery, timers) is
 *     still dispatched to stock, so the stock services stay consistent.
 * Holding * and # for 3 s hands the phone back to the stock UI.
 *
 * Progress blinks (backlight, stock functions; proven visible on the device):
 *   1 hook reached   2 decoy blocks taken   3 WeaverOS initialised
 *   4 first frame on screen
 *
 * Decoy blocks: every image that WROTE the first large (150 KB-class) blocks
 * the stock heap handed out reset the phone (heap self-test, LCD buffer tests,
 * host image b714139f: blink 1 then reboot during wos_init's two buffers). The
 * one image that survived (the bisect, diag.c) first took three 153600-byte
 * blocks and never touched them, then ran wos_init. Do the same.
 *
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
#define PERIOD_TIMER   ((void *(*)(const char *, void (*)(uint32_t), uint32_t, uint32_t, uint32_t))0x8151cfafu)
#define SEND_SIGNAL    ((uint32_t (*)(void *, uint32_t))0x8151ad71u)
#define ADI_RD         ((uint32_t (*)(uint32_t))0x8102f9b9u)
#define ADI_WR         ((void (*)(uint32_t, uint32_t))0x8102f9e3u)
#define BL_SET         ((void (*)(uint32_t))0x8105ae79u)

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define TICK_CODE  0x7e57u     /* WeaverOS tick; not a stock code (stock MMI uses 0xe1xx) */
#define P_APP      21u
#define TICK_MS    40u

extern void *wos_init_own(uint32_t now);
extern uint32_t wos_frame(void *os, uint32_t now);
extern const uint16_t *wos_fb_pixels(void *os);
extern void wos_key(void *os, uint32_t code, uint32_t now);
extern void wos_key_up(void *os, uint32_t code);

typedef struct {
    uint32_t magic;
    void *os;
    size_t text_size;
    volatile uint32_t tick_pending; /* a tick signal is queued, not consumed yet */
    uint32_t frame_due;
    uint32_t presented;             /* first frame is on screen */
    uint32_t to_stock;              /* owner escaped back to the stock UI */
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

static void wait_ms(uint32_t ms) { uint32_t t = GET_TICK(); while (GET_TICK() - t < ms) {} }
static void blink(void);
void wos_progress(void) { blink(); } /* called from Rust init (lib.rs) */
static void blink(void) {
    uint32_t v = ADI_RD(0x40608480u);
    ADI_WR(0x40608480u, v & ~0x1000u);
    BL_SET(0);
    wait_ms(400);
    ADI_WR(0x40608480u, v | 0x1000u);
    BL_SET(100);
    wait_ms(700);
}

/* Kernel timer context: no drawing, just post one small tick signal to the
 * task, and only when the previous one has been taken (the queue is finite and
 * a full queue asserts). The task's loop frees the signal after dispatch. */
static void tick_cb(uint32_t param) {
    Host *h = (Host *)param;
    if (!h || h->magic != HOST_MAGIC || h->tick_pending || h->to_stock) return;
    uint32_t *sig = (uint32_t *)SCI_ALLOC(16u, 0x44444444u, "wos-tick", 1);
    if (!sig) return;
    sig[0] = TICK_CODE | (16u << 16); /* u16 code, u16 size */
    sig[1] = 0;                       /* prev */
    sig[2] = 0;                       /* next */
    sig[3] = P_APP;                   /* sender */
    h->tick_pending = 1;
    (void)SEND_SIGNAL(sig, P_APP);
}

static void present(Host *h) {
    uint16_t *px = GET_BUFFER();
    const uint16_t *src = wos_fb_pixels(h->os);
    if (!px || !src) return;
    for (int i = 0; i < 240 * 320; i++) px[i] = src[i];
    INVALIDATE(0, 0, 0, 239, 319);
}

void *wos_entry_ext_signal(void **signal) {
    Host *h = host();
    if (!h || h->to_stock || !signal || !*signal) return STOCK_DISPATCH(signal);
    uint8_t *sig = (uint8_t *)*signal;
    uint16_t code = *(uint16_t *)(sig + 0);
    uint32_t sender = *(uint32_t *)(sig + 12);

    if (code == TICK_CODE) { /* ours (the kernel may rewrite the sender field): never reaches stock */
        h->tick_pending = 0;
        h->frame_due = 1;
        return NULL;
    }
    if (sender == 2 && (code == 0x201 || code == 0x202) && h->os) {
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
        h->frame_due = 1;
        return NULL; /* the loop frees the signal */
    }
    return STOCK_DISPATCH(signal); /* modem, SIM, battery, stock timers */
}

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    Host *h = host();
    if (h && !h->to_stock) return 0; /* the stock UI never reaches the screen */
    return STOCK_LCD(a, b, c, d, e, f);
}

int wos_entry_mmi_update(int argument) {
    Host *h = host();
    if (h && h->to_stock) return STOCK_UPDATE(argument);
    if (!h) {
        uint32_t *t = app_thread();
        if (!t) return 0; /* not the UI task: never run the stock UI either */
        blink(); /* 1 */
        Host *n = (Host *)SCI_ALLOC(sizeof(Host), 0x44444444u, "weaveros-host", 1);
        if (!n) return STOCK_UPDATE(argument);
        uint8_t *b = (uint8_t *)n;
        for (size_t i = 0; i < sizeof(Host); i++) b[i] = 0;
        n->magic = HOST_MAGIC;
        t[25] = (uint32_t)n;
        h = n;
        for (int i = 0; i < 3; i++) /* decoys: taken, never written, never freed */
            if (!SCI_ALLOC(153600u, 0x44444444u, "wos-decoy", 2)) { h->to_stock = 1; return STOCK_UPDATE(argument); }
        blink(); /* 2 */
#ifdef WOS_HOST_BIGWRITE_TEST
        { /* plain C: one more 153600-byte block, every word written and read back */
            volatile uint32_t *w = (volatile uint32_t *)SCI_ALLOC(153600u, 0x44444444u, "wos-test", 3);
            if (!w) { h->to_stock = 1; return STOCK_UPDATE(argument); }
            for (uint32_t i = 0; i < 153600u / 4u; i++) w[i] = 0x5a5a0000u | i;
            for (uint32_t i = 0; i < 153600u / 4u; i++) if (w[i] != (0x5a5a0000u | i)) { h->to_stock = 1; return STOCK_UPDATE(argument); }
            blink(); /* 3: big write survived */
        }
#endif
        h->os = wos_init_own(GET_TICK());
        if (!h->os) { h->to_stock = 1; return STOCK_UPDATE(argument); }
        blink(); /* Os boxed: WeaverOS initialised */
        (void)wos_frame(h->os, GET_TICK());
        present(h);
        h->presented = 1;
        blink(); /* first frame on screen */
        (void)PERIOD_TIMER("wos-tick", tick_cb, (uint32_t)h, TICK_MS, 1u);
        return 0;
    }
    if (h->frame_due) {
        h->frame_due = 0;
        uint32_t f = wos_frame(h->os, GET_TICK());
        if (f & 1u) present(h); /* changed */
    }
    return 0;
}
