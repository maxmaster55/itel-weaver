/* WeaverOS hosted on the stock kernel, with the stock UI never shown once live.
 *
 * Owner's direction (2026-11-06): build WeaverOS around their kernel. The
 * kernel (scheduler, memory, power, watchdog, modem) runs untouched; the stock
 * UI task's loop (APP_Task) keeps turning, and we let its screen update run
 * every cycle so stock stays healthy -- but once WeaverOS is live, the stock
 * paint is dropped at the LCD gate, so only WeaverOS reaches the panel.
 *
 * WHY THE EARLIER HOSTED IMAGES REBOOTED (and RAM mode never does).
 * In RAM mode WeaverOS owns the whole phone: it stops the watchdog, builds its
 * own MMU, has the whole image in RAM, and is the only code on the CPU. Here it
 * is a GUEST: the watchdog runs, the code is demand-paged from read-only flash,
 * and it shares one stock thread with the scheduler and radio. The one hosted
 * image that stayed up on the device (the bisect, diag.c) did four things this
 * file now copies exactly; the images that reset did none of them:
 *   1. It never touched the screen until STOCK had set up the LCD buffer.
 *      LCD_GetMainBuffer (0x81010608) ALLOCATES 153856 bytes the first time
 *      *(0x81C20038) is still 0 -- calling it early boot-loops. We wait until
 *      stock has allocated it (that word is non-zero), then only READ it back.
 *   2. It let stock finish booting first (a wall-clock floor), never taking
 *      over during the power-on logo.
 *   3. It did ONE heavy step per screen update, spaced seconds apart, so no
 *      single pass of the high-priority APP task ran long.
 *   4. It called the stock screen update first on every pass, so stock's own
 *      state (and whatever it services) kept ticking.
 *
 * So: for the first T_READY_MS stock runs and is visible. Then, a few seconds
 * apart, WeaverOS (a) claims a heap state block, (b) initialises its shell,
 * (c) draws its first frame, takes the screen and starts a 40 ms animation
 * tick. From then on WeaverOS owns the panel; stock still runs but its paint is
 * dropped. Holding * and # for 3 s hands the phone back to the stock UI.
 *
 * If WeaverOS can't initialise (out of memory), it stays out of the way and the
 * stock UI keeps running -- no reboot, no black screen.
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

/* Stock caches the RAW LCD block here; the scan-out buffer is (raw+255)&~255,
 * which GET_BUFFER() returns. Non-zero means stock has allocated it already. */
#define LCD_RAW_SLOT   (*(uint32_t volatile *)0x81c20038u)

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define TICK_CODE  0x7e57u     /* WeaverOS tick; not a stock code (stock MMI uses 0xe1xx) */
#define P_APP      21u
#define TICK_MS    40u

/* Let stock boot and settle before WeaverOS takes over (mirrors the bisect that
 * stayed up). During this time stock is fully visible and running. */
#define T_READY_MS 12000u
/* One heavy step per these many ms, so no single APP pass runs long. */
#define STEP_MS    2500u

extern void *wos_init_own(uint32_t now);
extern uint32_t wos_frame(void *os, uint32_t now);
extern const uint16_t *wos_fb_pixels(void *os);
extern void wos_key(void *os, uint32_t code, uint32_t now);
extern void wos_key_up(void *os, uint32_t code);

enum { ST_ALLOC = 1, ST_INIT = 2, ST_LIVE = 3 };

typedef struct {
    uint32_t magic;
    void *os;
    size_t text_size;
    uint32_t step;                  /* ST_ALLOC -> ST_INIT -> ST_LIVE */
    uint32_t t0;                    /* ms when the state block was claimed */
    volatile uint32_t tick_pending; /* a tick signal is queued, not consumed yet */
    uint32_t frame_due;
    uint32_t live;                  /* WeaverOS owns the panel (stock paint dropped) */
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

/* Copy WeaverOS's frame into the stock scan-out buffer and flush it. Only safe
 * once stock has allocated that buffer (LCD_RAW_SLOT != 0), which the caller has
 * already checked; GET_BUFFER() then just returns the cached aligned pointer and
 * allocates nothing. Runs after the stock update returned, so stock's own LCD
 * mutex is free. */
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
        if (h->live) h->frame_due = 1;
        return NULL;
    }
    /* Keys go to WeaverOS only once it owns the screen; before that stock runs. */
    if (h->live && sender == 2 && (code == 0x201 || code == 0x202) && h->os) {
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
    return STOCK_DISPATCH(signal); /* modem, SIM, battery, stock timers, pre-live keys */
}

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    Host *h = host();
    if (h && h->live) return 0; /* once WeaverOS owns the screen, drop the stock paint */
    return STOCK_LCD(a, b, c, d, e, f); /* until then stock paints normally */
}

int wos_entry_mmi_update(int argument) {
    /* Always run the stock screen update first: it keeps stock's state machine
     * (and the LCD buffer allocation) alive, and keeps this pass short. Its
     * visible output is dropped at lcd_gate once WeaverOS is live. */
    int result = STOCK_UPDATE(argument);

    uint32_t *t = app_thread();
    if (!t) return result; /* not the UI task */

    Host *h = host();
    if (h && h->to_stock) return result; /* owner handed it back to stock */

    /* Gate: do nothing until stock has booted (time floor) AND stock has
     * allocated the LCD buffer. This is the single biggest fix over the images
     * that reboot -- never take the screen, or touch LCD_GetMainBuffer, early. */
    uint32_t now = GET_TICK();
    if (!h) {
        if (now < T_READY_MS || LCD_RAW_SLOT == 0u) return result;
        /* Step 1: claim a heap state block in the P_APP entry-param slot. Tiny. */
        Host *n = (Host *)SCI_ALLOC(sizeof(Host), 0x44444444u, "weaveros-host", 1);
        if (!n) return result; /* try again next pass */
        uint8_t *b = (uint8_t *)n;
        for (size_t i = 0; i < sizeof(Host); i++) b[i] = 0;
        n->magic = HOST_MAGIC;
        n->step = ST_ALLOC;
        n->t0 = now ? now : 1;
        t[25] = (uint32_t)n;
        return result; /* one step per pass */
    }

    if (h->step == ST_ALLOC) {
        if (now - h->t0 < STEP_MS) return result; /* let the kernel breathe */
        /* Step 2: the one heavy step -- initialise the WeaverOS shell. */
        h->os = wos_init_own(now);
        if (!h->os) { h->to_stock = 1; return result; } /* OOM: stay on stock */
        h->step = ST_INIT;
        return result;
    }

    if (h->step == ST_INIT) {
        if (now - h->t0 < 2u * STEP_MS) return result;
        /* Step 3: first frame, take the screen, start the animation tick. */
        (void)wos_frame(h->os, now);
        h->live = 1;              /* lcd_gate now drops stock; we own the panel */
        present(h);
        h->step = ST_LIVE;
        (void)PERIOD_TIMER("wos-tick", tick_cb, (uint32_t)h, TICK_MS, 1u);
        return result;
    }

    /* Live: redraw only when a tick or key asked for it. */
    if (h->frame_due) {
        h->frame_due = 0;
        uint32_t f = wos_frame(h->os, now);
        if (f & 1u) present(h);
    }
    return result;
}
