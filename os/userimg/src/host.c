/* WeaverOS hosted on the stock kernel.
 *
 * WHY THE HOSTED IMAGES REBOOTED (established 2026-11-06 night, kernel + audit):
 *   - SCI_ALLOC_APP (0x8151e879) has NO failure path: when the app pool
 *     (tag 0x44444444, TX_BYTE_POOL at 0x81C903D4) cannot satisfy a request it
 *     asserts (threadx_mem.c:694) -> silent reboot. It never returns NULL.
 *   - The one hosted image that stayed up (the bisect) allocated at ~48 s,
 *     after stock had finished booting and freed its transients. Every image
 *     that reset allocated earlier (12-17 s, or on the first hook) or grabbed
 *     two 150 KB buffers in one burst while stock was still busy.
 *   - A read-only audit of the Rust init/first-frame path found nothing that
 *     faults (no writable statics -- the linker forbids them; the 4->8 byte
 *     alignment shim is correct; the first frame cannot panic), and the device
 *     bisect already proved wos_init + wos_frame run on hardware.
 *   - In RAM mode none of this exists: WeaverOS owns the CPU, stops the
 *     watchdog, has its own allocator and the whole image resident.
 *
 * So this image is a polite guest:
 *   1. Takes over only when stock has settled (T_READY_MS), stock has
 *      allocated the LCD buffer (*(0x81C20038) != 0), AND the app pool has
 *      verifiably got room (its `available` word, read directly -- no call).
 *      If any of these is not true yet, it just waits and stock keeps running.
 *   2. Uses the LIGHT render path: wos_init(now, LCD_buffer) renders straight
 *      into the stock scan-out buffer (Shell::new_minimal + from_leaked),
 *      ~2.6 KB of small allocations instead of two 153600-byte blocks.
 *   3. Runs the stock screen update first on every pass (the survivor's
 *      pattern): stock's state machine and dirty-rect bookkeeping keep
 *      draining; once WeaverOS is live its paint is dropped at lcd_gate.
 *   4. One step per pass, spaced seconds apart, so no pass runs long.
 *
 * Progress is visible as white blocks drawn into the stock buffer at the start
 * of each step, so if it STILL resets the count names the step:
 *   1 = state block claimed   2 = about to init the shell   3 = first frame
 *   WeaverOS animating = live.  Stock showing with no blocks = still waiting
 *   (stock busy / heap not free enough yet) -- not a failure.
 *
 * LCD rule (verified in the kernel): LCD_GetMainBuffer (0x81010608) only
 * ALLOCATES when *(0x81C20038) is 0; after that it just returns the cached
 * aligned pointer. We never call it until that word is non-zero.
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

/* Stock caches the RAW LCD block here; non-zero = stock has allocated it. */
#define LCD_RAW_SLOT   (*(uint32_t volatile *)0x81c20038u)

/* The app heap (tag 0x44444444): TX_BYTE_POOL at 0x81C903D4. From the pool
 * creator: +0 magic 'BYTE', +8 available bytes. Plain RAM reads, no call. */
#define POOL_BASE      0x81c903d4u
#define POOL_MAGIC     (*(uint32_t volatile *)(POOL_BASE + 0u))
#define POOL_AVAIL     (*(uint32_t volatile *)(POOL_BASE + 8u))
#define POOL_MAGIC_OK  0x42595445u /* 'BYTE' */

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define TICK_CODE  0x7e57u
#define P_APP      21u
#define TICK_MS    40u

#define T_READY_MS   30000u    /* stock settled; the survivor's heavy steps were at 48 s */
#define STEP_MS      2500u     /* one heavy step per this long */
#define HEAP_START   1048576u  /* need >= 1 MB free in the app pool to begin */
#define HEAP_INIT    262144u   /* and >= 256 KB right before the shell init */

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

/* Free bytes in the app pool, or 0 if the descriptor doesn't look right. */
static uint32_t heap_free(void) {
    return POOL_MAGIC == POOL_MAGIC_OK ? POOL_AVAIL : 0u;
}

/* Draw `n` white blocks on a near-black screen straight into the stock buffer
 * and flush. Only called after the gate proved LCD_RAW_SLOT != 0. */
static void blocks(uint32_t n) {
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

/* Light path: wos_frame already rendered into the stock buffer; just flush.
 * Called after the stock update returned, so its LCD mutex is free. */
static void present(void) {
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

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    Host *h = host();
    if (h && !h->to_stock) return 0; /* we own the panel: drop the stock paint */
    return STOCK_LCD(a, b, c, d, e, f);
}

int wos_entry_mmi_update(int argument) {
    /* The survivor's pattern: stock's screen update runs first on every pass.
     * It keeps stock's state machine and dirty-rect lists draining and keeps
     * this pass short. Its paint is dropped at lcd_gate once we own the panel. */
    int result = STOCK_UPDATE(argument);

    uint32_t *t = app_thread();
    if (!t) return result;

    Host *h = host();
    if (h && h->to_stock) return result;

    uint32_t now = GET_TICK();

    if (!h) {
        /* Gate: stock settled, LCD buffer exists, heap has room. Else wait. */
        if (now < T_READY_MS || LCD_RAW_SLOT == 0u || heap_free() < HEAP_START) return result;
        Host *n = (Host *)SCI_ALLOC(sizeof(Host), 0x44444444u, "weaveros-host", 1);
        if (!n) return result;
        uint8_t *b = (uint8_t *)n;
        for (size_t i = 0; i < sizeof(Host); i++) b[i] = 0;
        n->magic = HOST_MAGIC;
        n->step = ST_ALLOC;
        n->t0 = now ? now : 1;
        t[25] = (uint32_t)n;
        blocks(1);
        return result;
    }

    if (h->step == ST_ALLOC) {
        if (now - h->t0 < STEP_MS) { blocks(1); return result; }
        if (heap_free() < HEAP_INIT) { blocks(1); return result; } /* wait for room */
        blocks(2); /* shown BEFORE the shell init: a reset here = "2" */
        h->os = wos_init(now, GET_BUFFER());
        if (!h->os) { h->to_stock = 1; return result; }
        h->step = ST_INIT;
        return result;
    }

    if (h->step == ST_INIT) {
        if (now - h->t0 < 2u * STEP_MS) { blocks(2); return result; }
        blocks(3); /* shown BEFORE the first frame: a reset here = "3" */
        (void)wos_frame(h->os, now);
        present();
        h->step = ST_LIVE;
        (void)PERIOD_TIMER("wos-tick", tick_cb, (uint32_t)h, TICK_MS, 1u);
        return result;
    }

    /* Live: stock may have scribbled into the shared buffer during its update
     * above (its flush was dropped); every WeaverOS frame redraws the whole
     * screen over it before we flush, so only WeaverOS ever reaches the panel. */
    if (h->frame_due) {
        h->frame_due = 0;
        uint32_t f = wos_frame(h->os, now);
        if (f & 1u) present();
    }
    return result;
}
