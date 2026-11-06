/* WeaverOS hosted on the stock kernel.
 *
 * What the device has taught us (2026-11-06, all verified in the kernel or on
 * the phone):
 *   - SCI_ALLOC_APP (0x8151e879) has NO failure path: if the app pool can't
 *     satisfy a request it asserts (threadx_mem.c:694) -> silent reboot. So we
 *     only allocate once the pool's `available` word (0x81C903D4+8, a plain
 *     RAM read) says there is room, and after stock has settled.
 *   - LCD_GetMainBuffer (0x81010608) ALLOCATES 153856 bytes the first time
 *     *(0x81C20038) is 0; after that it only returns the cached pointer. We
 *     never call it until that word is non-zero.
 *   - The one hosted image that stayed up (the bisect) ran the stock screen
 *     update first on every pass, let every stock flush THROUGH the LCD gate
 *     (pure pass-through), and did its own flushes after the stock update
 *     returned. Image e96f6a84, which was identical except that it DROPPED
 *     stock's flushes at the gate (returned 0), went dark for ~1-2 s and
 *     rebooted before its shell init ran -- the drop is what killed it.
 *   - In RAM mode none of this exists: WeaverOS owns the CPU, stops the
 *     watchdog, has its own allocator and the whole image resident.
 *
 * So this image is a polite guest, exactly like the survivor:
 *   1. Gate: stock settled (T_READY_MS), LCD buffer allocated, app pool has
 *      >= HEAP_START free. Otherwise wait on stock; never reboot.
 *   2. Stock screen update first on every pass; lcd_gate is a PURE
 *      pass-through (stock's flush always goes through). When stock did
 *      flush while WeaverOS is live, the gate notes it and WeaverOS repaints
 *      the whole screen right after, on the same pass, so stock is only ever
 *      visible for a flicker and never stays.
 *   3. Light render path: wos_init(now, LCD_buffer) renders straight into the
 *      stock scan-out buffer; small allocations only.
 *   4. One step per pass, seconds apart. During the waits NOTHING is drawn
 *      (the survivor never hammered the panel from the hook).
 *
 * Step markers (drawn ONCE at the start of each step): 1 white block = state
 * claimed, 2 = about to init the shell, 3 = first frame. WeaverOS animating =
 * live. Stock showing with no blocks after a minute = still waiting (heap not
 * free enough yet), not a crash.
 *
 * Holding * and # for 3 s hands the phone back to the stock UI.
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

#define LCD_RAW_SLOT   (*(uint32_t volatile *)0x81c20038u)

#define POOL_BASE      0x81c903d4u
#define POOL_MAGIC     (*(uint32_t volatile *)(POOL_BASE + 0u))
#define POOL_AVAIL     (*(uint32_t volatile *)(POOL_BASE + 8u))
#define POOL_MAGIC_OK  0x42595445u /* 'BYTE' */

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define TICK_CODE  0x7e57u
#define P_APP      21u
#define TICK_MS    40u

#define T_READY_MS   30000u
#define STEP_MS      2500u
#define HEAP_START   1048576u
#define HEAP_INIT    262144u
#define REPAINT_MS   1000u   /* live: repaint at least this often even when idle */

extern void *wos_init(uint32_t now, uint16_t *fb);
extern uint32_t wos_frame(void *os, uint32_t now);
extern const uint16_t *wos_fb_pixels(void *os);
extern void wos_key(void *os, uint32_t code, uint32_t now);
extern void wos_key_up(void *os, uint32_t code);

enum { ST_ALLOC = 1, ST_INIT = 2, ST_LIVE = 3 };

typedef struct {
    uint32_t magic;
    void *os;
    size_t text_size;
    uint32_t step;
    uint32_t t0;
    volatile uint32_t tick_pending;
    uint32_t frame_due;
    volatile uint32_t stock_flushed; /* stock pushed pixels since our last present */
    uint32_t last_present;
    uint32_t marked;                 /* step whose marker has been drawn */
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

/* Step marker: n white blocks on near-black, drawn into the stock buffer and
 * flushed ONCE per step (after the stock update returned). */
static void blocks(Host *h, uint32_t n) {
    if (h->marked == n) return;
    h->marked = n;
    uint16_t *px = GET_BUFFER();
    if (!px) return;
    for (int i = 0; i < 240 * 320; i++) px[i] = 0x0008u;
    for (uint32_t k = 0; k < n && k < 5u; k++) {
        int x0 = 12 + (int)k * 44;
        for (int y = 24; y < 64; y++)
            for (int x = x0; x < x0 + 36; x++) px[y * 240 + x] = 0xffffu;
    }
    INVALIDATE(0, 0, 0, 239, 319);
}

static void tick_cb(uint32_t param) {
    Host *h = (Host *)param;
    if (!h || h->magic != HOST_MAGIC || h->tick_pending || h->to_stock) return;
    uint32_t *sig = (uint32_t *)SCI_ALLOC(16u, 0x44444444u, "wos-tick", 1);
    if (!sig) return;
    sig[0] = TICK_CODE | (16u << 16);
    sig[1] = 0;
    sig[2] = 0;
    sig[3] = P_APP;
    h->tick_pending = 1;
    (void)SEND_SIGNAL(sig, P_APP);
}

/* Light path: wos_frame already rendered into the stock buffer; just flush. */
static void present(Host *h, uint32_t now) {
    h->stock_flushed = 0;
    h->last_present = now ? now : 1;
    INVALIDATE(0, 0, 0, 239, 319);
}

void *wos_entry_ext_signal(void **signal) {
    Host *h = host();
    if (!h || h->to_stock || !signal || !*signal) return STOCK_DISPATCH(signal);
    uint8_t *sig = (uint8_t *)*signal;
    uint16_t code = *(uint16_t *)(sig + 0);
    uint32_t sender = *(uint32_t *)(sig + 12);

    if (code == TICK_CODE) {
        h->tick_pending = 0;
        if (h->step >= ST_LIVE) h->frame_due = 1;
        return NULL;
    }
    if (h->step >= ST_LIVE && sender == 2 && (code == 0x201 || code == 0x202) && h->os) {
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
        return NULL;
    }
    return STOCK_DISPATCH(signal);
}

/* PURE pass-through (the survivor's gate). Only notes that stock flushed so
 * the live loop repaints over it on the same pass. */
int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    Host *h = host();
    if (h && !h->to_stock && h->step >= ST_LIVE) h->stock_flushed = 1;
    return STOCK_LCD(a, b, c, d, e, f);
}

int wos_entry_mmi_update(int argument) {
    int result = STOCK_UPDATE(argument); /* stock first, every pass */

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
        blocks(n, 1);
        return result;
    }

    if (h->step == ST_ALLOC) {
        if (now - h->t0 < STEP_MS) return result;          /* wait, draw nothing */
        if (heap_free() < HEAP_INIT) return result;         /* wait for room */
        blocks(h, 2);
        h->os = wos_init(now, GET_BUFFER());
        if (!h->os) { h->to_stock = 1; return result; }
        h->step = ST_INIT;
        return result;
    }

    if (h->step == ST_INIT) {
        if (now - h->t0 < 2u * STEP_MS) return result;
        blocks(h, 3);
        (void)wos_frame(h->os, now);
        h->step = ST_LIVE;
        present(h, now);
        (void)PERIOD_TIMER("wos-tick", tick_cb, (uint32_t)h, TICK_MS, 1u);
        return result;
    }

    /* Live. Stock's update above may have painted and flushed (pass-through
     * gate); if so, or on a tick/key, or once a second regardless, redraw the
     * whole screen into the shared buffer and flush, so WeaverOS is what stays
     * on the panel. */
    if (h->frame_due || h->stock_flushed || now - h->last_present >= REPAINT_MS) {
        uint32_t force = h->stock_flushed || now - h->last_present >= REPAINT_MS;
        h->frame_due = 0;
        uint32_t f = wos_frame(h->os, now);
        if ((f & 1u) || force) present(h, now);
    }
    return result;
}
