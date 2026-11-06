/* WeaverOS hosted on the stock kernel -- diagnostic takeover that pins down the
 * reset, and uses the LIGHT render path (no 150 KB stock-heap buffers).
 *
 * Owner result 2026-11-06 night: stock booted normally, showed for ~12 s, then
 * rebooted with no WeaverOS. So the kernel, the 12 s gate, and running the stock
 * update are all fine; the reset is one specific step of WeaverOS's own startup.
 * This image makes that step VISIBLE: it draws N white blocks into the stock LCD
 * buffer at the start of each step, so the number of blocks on screen just
 * before a reboot is the step that faulted.
 *
 *   (stock UI, no blocks) gate not passed      -> reset in the wait (unexpected)
 *   1 block   state block claimed (tiny alloc) -> reset right at takeover
 *   2 blocks  about to run wos_init            -> reset DURING shell init
 *   3 blocks  about to draw the first frame    -> reset DURING render/flush
 *   WeaverOS animates                           -> success
 *
 * Why the light path: wos_init(now, LCD_buffer) renders STRAIGHT into the stock
 * scan-out buffer (Shell::new_minimal + Framebuffer::from_leaked), so it uses
 * ~2.6 KB of heap, not the two 153600-byte buffers wos_init_own grabs. The big
 * allocation + big copy is the longest-standing suspect, so this removes it.
 *
 * Safe-LCD rule (verified in the kernel): LCD_GetMainBuffer (0x81010608) only
 * ALLOCATES when *(0x81C20038) is 0; once stock has allocated it, the call just
 * returns the cached aligned pointer. We never call it until that word is
 * non-zero, so we never trigger the 150 KB allocation ourselves.
 *
 * Once WeaverOS owns the screen we stop calling the stock update (it would
 * compose into the same buffer we render into) but keep the kernel, its timers
 * and the radio running underneath. Holding * and # for 3 s returns to stock.
 * If the shell can't initialise, we hand the screen back to stock (no reboot).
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

/* Stock caches the RAW LCD block here; non-zero means stock has allocated it. */
#define LCD_RAW_SLOT   (*(uint32_t volatile *)0x81c20038u)

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define TICK_CODE  0x7e57u
#define P_APP      21u
#define TICK_MS    40u

#define T_READY_MS 12000u  /* let stock settle; stock is visible until then */
#define STEP_MS    2500u   /* one heavy step per this long, so no pass runs long */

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

/* Draw `n` white blocks on a near-black screen, straight into the stock buffer,
 * and flush. Only called after the gate proved LCD_RAW_SLOT != 0, so GET_BUFFER
 * returns the cached pointer and allocates nothing. */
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

/* Light path: wos_frame already rendered into the stock buffer, so just flush. */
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
    if (h && !h->to_stock) return 0; /* once we've claimed the takeover, drop stock paint */
    return STOCK_LCD(a, b, c, d, e, f);
}

int wos_entry_mmi_update(int argument) {
    uint32_t *t = app_thread();
    if (!t) return STOCK_UPDATE(argument); /* not the UI task */

    Host *h = host();
    if (h && h->to_stock) return STOCK_UPDATE(argument);

    uint32_t now = GET_TICK();

    if (!h) {
        /* Still waiting: let stock run and stay visible. */
        if (now < T_READY_MS || LCD_RAW_SLOT == 0u) return STOCK_UPDATE(argument);
        /* Step 1: claim the heap state block. Tiny. Then show 1 block. */
        Host *n = (Host *)SCI_ALLOC(sizeof(Host), 0x44444444u, "weaveros-host", 1);
        if (!n) return STOCK_UPDATE(argument);
        uint8_t *b = (uint8_t *)n;
        for (size_t i = 0; i < sizeof(Host); i++) b[i] = 0;
        n->magic = HOST_MAGIC;
        n->step = ST_ALLOC;
        n->t0 = now ? now : 1;
        t[25] = (uint32_t)n;
        blocks(1);
        return 0; /* we own the screen now; do not run the stock update */
    }

    if (h->step == ST_ALLOC) {
        if (now - h->t0 < STEP_MS) { blocks(1); return 0; }
        blocks(2); /* show 2 BEFORE the heavy shell init, so a reset here = "2" */
        h->os = wos_init(now, GET_BUFFER());
        if (!h->os) { h->to_stock = 1; return STOCK_UPDATE(argument); }
        h->step = ST_INIT;
        return 0;
    }

    if (h->step == ST_INIT) {
        if (now - h->t0 < 2u * STEP_MS) { blocks(2); return 0; }
        blocks(3); /* show 3 BEFORE the first frame, so a reset here = "3" */
        (void)wos_frame(h->os, now);
        present();
        h->step = ST_LIVE;
        (void)PERIOD_TIMER("wos-tick", tick_cb, (uint32_t)h, TICK_MS, 1u);
        return 0;
    }

    /* Live: redraw only on a tick or key. */
    if (h->frame_due) {
        h->frame_due = 0;
        uint32_t f = wos_frame(h->os, now);
        if (f & 1u) present();
    }
    return 0;
}
