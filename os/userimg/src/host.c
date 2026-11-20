/* WeaverOS hosted on the stock kernel -- the product hook.
 *
 * Proven on the device (2026-11-07): WeaverOS boots, draws and navigates when
 * our code AND the standard library are built strict-aligned (the stock kernel
 * runs with alignment checking on; see docs/history.md). The stock UI task keeps
 * running underneath: its screen update runs first on every pass (that is what
 * keeps the display path set up) but its flush is dropped once WeaverOS is
 * live, so only WeaverOS reaches the panel.
 *
 * Screen power (stock-side audit, verified in the image): stock's idle timer
 * dims, then turns the backlight off AND puts the panel to sleep; while asleep
 * the kernel flush is a silent no-op (that was the "black screen, backlight on"
 * result). Stock's key path wakes it with WAKE (0x88b2f3e9: LCD exit-sleep,
 * a stock redraw that our gate drops, backlight on, timer re-armed) and the
 * idle timer is re-armed by KEEP_AWAKE (0x88b2f06d). LCD_ON (0x88b2ee91)
 * returns 1 while on/dim, 0 while asleep. WeaverOS owns the keys now, so it
 * does this itself: on a key or tick with the panel asleep -> WAKE; every 5 s
 * -> KEEP_AWAKE; the backlight is forced on at most once a second.
 *
 * Animation: a 40 ms period timer posts ONE pre-allocated tick signal (the
 * callback never allocates: the allocator asserts from timer context). The
 * loop frees whatever signal it dispatched, so ext_signal swaps in a fresh
 * small block for it to free and keeps the tick signal for reuse.
 *
 * Faults: a Rust panic calls wos_c_fault, which hands the phone back to stock
 * (long-jumps out of the Rust call) instead of spinning into the 180 s task
 * watchdog. Holding * and # for 3 s hands back to stock as well.
 *
 * Mobile data and HTTP(S) go through the stock PDP manager and HTTP client
 * (net.c, docs/connectivity.md); their answer signals are taken here before stock.
 *
 * Modem/system signals are shown to WeaverOS first (wos_signal: calls, SMS,
 * network, battery) and then forwarded to stock, which keeps the radio state.
 * Built with glue.c -DWOS_DIAG.
 */
#include <stdint.h>
#include <stddef.h>
#include <stdarg.h>
#include "host_controls.h"
#include "fw.h"
#include "lcd_own.h"
#include "net.h"
#include "usbdbg.h"

#define STOCK_DISPATCH ((void *(*)(void **))FW_STOCK_EXT_DISPATCH)
#define STOCK_UPDATE   ((int (*)(int))FW_STOCK_MMI_UPDATE)
#define STOCK_LCD      ((int (*)(int, int, int, int, int, int))FW_STOCK_GUILCD_FLUSH)
#define GET_BUFFER     ((uint16_t *(*)(void))FW_LCD_GET_MAIN_BUFFER)
#define GET_TICK       ((uint32_t (*)(void))FW_SCI_GET_TICK)
#define INVALIDATE     ((int (*)(int, int, int, int, int))FW_LCD_INVALIDATE_RECT)
#define SCI_ALLOC      ((void *(*)(uint32_t, uint32_t, const char *, uint32_t))FW_SCI_ALLOC_APP)
#define PERIOD_TIMER   ((void *(*)(const char *, void (*)(uint32_t), uint32_t, uint32_t, uint32_t))FW_SCI_PERIOD_TIMER)
#define SEND_SIGNAL    ((uint32_t (*)(void *, uint32_t))FW_SCI_SEND_SIGNAL)
#define ADI_RD         ((uint32_t (*)(uint32_t))FW_ADI_READ)
#define ADI_WR         ((void (*)(uint32_t, uint32_t))FW_ADI_WRITE)
#define BL_SET         ((void (*)(uint32_t))FW_BL_SET_BRIGHTNESS)
/* Stock MMI (UserImg) screen-power functions, verified in the backup image. */
#define WAKE           ((void (*)(void))FW_STOCK_LCD_WAKE)
#define KEEP_AWAKE     ((void (*)(void))FW_STOCK_LCD_KEEP_AWAKE)
#define LCD_ON         ((int (*)(void))FW_STOCK_LCD_IS_ON)
#define TIMER_ACTIVE   ((void (*)(void *))FW_SCI_ACTIVE_TIMER)
#define TIMER_DEACTIVE ((void (*)(void *))FW_SCI_DEACTIVE_TIMER)
#define TIMER_RUNNING  ((uint32_t (*)(void *))FW_SCI_IS_TIMER_ACTIVE)
#define ESD_TIMER      (*(void *volatile *)FW_ESD_TIMER_SLOT)

#define LCD_RAW_SLOT   (*(uint32_t volatile *)FW_LCD_RAW_SLOT)
#define POOL_BASE      FW_APP_POOL_BASE
#define POOL_MAGIC     (*(uint32_t volatile *)(POOL_BASE + 0u))
#define POOL_AVAIL     (*(uint32_t volatile *)(POOL_BASE + 8u))
#define POOL_MAGIC_OK  FW_APP_POOL_MAGIC

#define HOST_MAGIC 0x484f5354u /* 'HOST' */
#define TICK_CODE  0x7e57u     /* not a stock code (stock MMI uses 0xe1xx) */
#define P_APP      FW_P_APP_TASK_ID
#define TICK_MS    40u
#define T_READY_MS 12000u
#define STEP_MS    1500u
#define HEAP_START (2u << 20)  /* stock closes applets below ~5 % free (~600 KB); stay well above */
#define HEAP_INIT  (512u << 10)
#define KEEP_MS    5000u
#define BL_MS      1000u
#define FAULT_HOLD_MS 3000u    /* a fault screen stays at least this long */
#define USB_POLL_MS 10u        /* USB debug link (os/usbdbg), polled from its own timer */

extern void wos_draw_text(uint16_t *px, int x, int y, const uint8_t *s, int n, int sc, uint16_t color);

extern int wos_vibrate_set(uint32_t level);
extern int wos_torch_set(uint32_t on);
extern void wos_audio_off(void *os);
extern void *wos_init_own(uint32_t now);
extern uint32_t wos_frame(void *os, uint32_t now); /* bit0 changed, bit1 animating, bit2 asleep */
extern const uint16_t *wos_fb_pixels(void *os);
extern void wos_key(void *os, uint32_t code, uint32_t now);
extern void wos_key_up(void *os, uint32_t code);
extern uint32_t wos_signal(void *os, const uint8_t *sig); /* bit0 swallow, bit1 redraw */

enum { ST_CLAIMED = 1, ST_LIVE = 2 };
#define CENSUS_N 96u

typedef struct {
    uint32_t magic;
    void *os;
    size_t text_size;
    uint32_t step;
    uint32_t t0;
    uint32_t to_stock;
    uint32_t star_down, hash_down;
    uint32_t *tick_sig;              /* pre-allocated, reused tick signal */
    volatile uint32_t tick_pending;
    uint32_t frame_due;
    uint32_t last_present, last_bl, last_keep;
    void *jb[5];                     /* __builtin_setjmp buffer for the fault hand-back */
    /* WeaverOS's own panel path (lcd_own.c). own = 1 while it drives the
     * panel; 0 = the stock flush path (the fallback when the DMA buffer is
     * not identity mapped). */
    uint32_t own;
    uint32_t bl_off;
    void *dma_raw;
    WosLcd lcd;
    /* Device-test counters, shown in the top-left corner (diag strip). */
    uint32_t wakes, keys, esd_stops, esd_held, blends_dropped;
    uint32_t fault;                  /* tick of a Rust panic shown on our panel; 0 = none */
    /* Signal census (docs/boot-flash-recovery.md): counts only, never changes routing. */
    struct { uint16_t code; uint8_t sender; uint8_t swallowed; uint32_t count; } census[CENSUS_N];
    uint32_t census_n, census_lost, census_total;
    WosNet net;                      /* mobile data + HTTP (net.c) */
    /* USB debug link (os/usbdbg, docs/boot-flash-recovery.md). vbus is read on the UI task (ADI)
     * and used by the 10 ms poll timer, which also answers the PC. */
    volatile uint32_t vbus;
    uint32_t vbus_checked;
    uint32_t chgr_raw;               /* last charger status register read (strip line 2) */
    const uint16_t *fb_last;         /* WeaverOS frame last presented (stock path) */
    WosDbg dbg;
} Host;

static uint32_t *app_thread(void) {
    uint32_t *thread = *(uint32_t **)FW_TX_CURRENT_THREAD;
    uintptr_t a = (uintptr_t)thread;
    if (a < FW_RAM_LO + 8u || a > FW_RAM_HI - 0x1000u || (a & 3u)) return NULL;
    if (thread[-2] != FW_TX_THREAD_TAG || thread[-1] != P_APP) return NULL;
    return thread;
}

static Host *host(void) {
    uint32_t *t = app_thread();
    if (!t) return NULL;
    Host *h = (Host *)t[FW_THREAD_PARAM_WORD];
    uintptr_t a = (uintptr_t)h;
    if (a >= FW_RAM_LO && a <= FW_RAM_HI - sizeof(Host) && !(a & 3u) && h->magic == HOST_MAGIC)
        return h;
    return NULL;
}

/* ---- USB debug link: log lines (docs/boot-flash-recovery.md) ----
 * wos_log("fmt", ...) from any hosted C code on the UI task. Lines land in
 * the debug ring the PC reads with `itel-debug log`; outside the UI task
 * (timer callbacks) there is no Host to find, so they are dropped. */
void wos_log(const char *fmt, ...) {
    Host *h = host();
    if (!h) return;
    va_list ap;
    va_start(ap, fmt);
    wos_dbg_vprintf(&h->dbg, GET_TICK(), fmt, ap);
    va_end(ap);
}

/* Rust's log lines (MocorPhone::log, panics): into the same ring. */
void wos_c_log(const uint8_t *p, size_t n) {
    Host *h = host();
    if (h) wos_dbg_write(&h->dbg, GET_TICK(), (const char *)p, n);
}

WosNet *wos_net(void) {
    Host *h = host();
    return h ? &h->net : NULL;
}

size_t *wos_text_size_slot(void) {
    static const size_t fallback = 0; /* rodata; never written (every Rust call is behind a valid Host) */
    Host *h = host();
    return h ? &h->text_size : (size_t *)&fallback;
}

static uint32_t heap_free(void) {
    return POOL_MAGIC == POOL_MAGIC_OK ? POOL_AVAIL : 0u;
}

static void backlight_on(Host *h, uint32_t now) {
    h->bl_off = 0;
    if (h->last_bl && now - h->last_bl < BL_MS) return;
    h->last_bl = now ? now : 1;
    ADI_WR(FW_ADI_BL_REG, ADI_RD(FW_ADI_BL_REG) | FW_ADI_BL_BIT);
    BL_SET(100u);
}

/* WeaverOS's own sleep (screen timeout, red key at home): backlight off,
 * the panel keeps its picture. backlight_on undoes it on the next frame
 * after a key wakes the shell. */
static void backlight_off(Host *h) {
    if (h->bl_off) return;
    h->bl_off = 1;
    h->last_bl = 0;
    BL_SET(0u);
    ADI_WR(FW_ADI_BL_REG, ADI_RD(FW_ADI_BL_REG) & ~FW_ADI_BL_BIT);
}

static char *put_dec(char *o, const char *end, uint32_t v);
static char *put_str(char *o, const char *end, const char *s);
static char *put_hex(char *o, const char *end, uint32_t v, int digits);

/* One tiny line at the top-left of every own-path frame, for device photos:
 * F frames, T timeouts/frame timeouts, I inits, R repairs (stock had
 * re-programmed the panel path), W stock wakes, E ESD timer stops, K keys,
 * B stock blends dropped at the veneer gate. */
static void diag_strip(Host *h, uint16_t *px) {
    char b[80]; char *o = b; const char *end = b + sizeof b;
    o = put_str(o, end, "F"); o = put_dec(o, end, h->lcd.frames);
    o = put_str(o, end, " T"); o = put_dec(o, end, h->lcd.timeouts);
    o = put_str(o, end, "/"); o = put_dec(o, end, h->lcd.frame_timeouts);
    o = put_str(o, end, " I"); o = put_dec(o, end, h->lcd.inits);
    o = put_str(o, end, " R"); o = put_dec(o, end, h->lcd.repairs);
    o = put_str(o, end, " W"); o = put_dec(o, end, h->wakes);
    o = put_str(o, end, " E"); o = put_dec(o, end, h->esd_stops);
    o = put_str(o, end, " K"); o = put_dec(o, end, h->keys);
    o = put_str(o, end, " B"); o = put_dec(o, end, h->blends_dropped);
    o = put_str(o, end, " U"); o = put_dec(o, end, h->dbg.usb.state);
    /* Double size: the single-size strip could not be read on the phone. */
    int n = (int)(o - b), w = n * 8 + 4;
    if (w > FW_LCD_W) w = FW_LCD_W;
    for (int y = 0; y < 14; y++)
        for (int x = 0; x < w; x++) px[y * FW_LCD_W + x] = 0;
    wos_draw_text(px, 2, 2, (const uint8_t *)b, n, 2, 0xffe0);
    /* Line 2, USB debug link: C charger status register (hex), D DEVCTL
     * (hex, 18 = cable), P link polls (timer alive?), S steals (R why, G 1 =
     * gave the port back to stock), Q requests answered. */
    o = b;
    o = put_str(o, end, "C"); o = put_hex(o, end, h->chgr_raw, 4);
    o = put_str(o, end, " D"); o = put_hex(o, end, h->dbg.usb.devctl, 2);
    o = put_str(o, end, " P"); o = put_dec(o, end, h->dbg.usb.polls);
    o = put_str(o, end, " S"); o = put_dec(o, end, h->dbg.usb.steals);
    o = put_str(o, end, "R"); o = put_hex(o, end, h->dbg.usb.last_reason, 1);
    o = put_str(o, end, " G"); o = put_dec(o, end, h->dbg.usb.gave_up);
    o = put_str(o, end, " Q"); o = put_dec(o, end, h->dbg.usb.reqs);
    n = (int)(o - b); w = n * 8 + 4;
    if (w > FW_LCD_W) w = FW_LCD_W;
    for (int y = 14; y < 28; y++)
        for (int x = 0; x < w; x++) px[y * FW_LCD_W + x] = 0;
    wos_draw_text(px, 2, 16, (const uint8_t *)b, n, 2, 0x07ff);
}

static void *esd_timer(void) {
    uintptr_t a = (uintptr_t)ESD_TIMER;
    if (a < FW_RAM_LO || a > FW_RAM_HI - 16u || (a & 3u)) return NULL;
    return (void *)a;
}

/* Stock's ESD check (FW_ESD_TIMER_SLOT) talks to the panel from its own task
 * every 2 s. With our SPI/LCDC set-up its read fails, and its recovery puts
 * stock's panel set-up and picture back: stock showing through, a scrambled
 * picture. Keep its timer stopped while we own the panel (stock's wake may
 * restart it, so this runs every pass); restart it on hand-back. */
static void esd_hold(Host *h) {
    void *t = esd_timer();
    if (t && TIMER_RUNNING(t)) {
        TIMER_DEACTIVE(t);
        h->esd_stops++;
        h->esd_held = 1;
    }
}

static void esd_release(Host *h) {
    void *t = esd_timer();
    if (h->esd_held && t && !TIMER_RUNNING(t)) TIMER_ACTIVE(t);
    h->esd_held = 0;
}

/* Copy WeaverOS's frame into the stock scan-out buffer and flush. Runs after
 * the stock update returned on this pass (display path set up, mutex free). */
static void present(Host *h, uint32_t now) {
    const uint16_t *src = wos_fb_pixels(h->os);
    if (h->own) {
        if (!src) return;
        uint32_t repairs = h->lcd.repairs;
        uint16_t *dst = wos_lcd_own_begin(&h->lcd);
        if (h->lcd.repairs != repairs)
            wos_log("lcd repair %u: why %u cap_base %08x ctl7 %08x bg %08x late %u", h->lcd.repairs,
                    h->lcd.fail_why, h->lcd.fail_cap_base, h->lcd.fail_ctl7, h->lcd.fail_bg, h->lcd.frame_timeouts);
        if (!dst) return;
        for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) dst[i] = src[i];
        diag_strip(h, dst);
        wos_lcd_own_commit(&h->lcd);
        h->last_present = now ? now : 1;
        backlight_on(h, now);
        return;
    }
    uint16_t *px = GET_BUFFER();
    if (!px || !src) return;
    h->fb_last = src;
    for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) px[i] = src[i];
    INVALIDATE(0, 0, 0, FW_LCD_W - 1, FW_LCD_H - 1);
    h->last_present = now ? now : 1;
    backlight_on(h, now);
}

/* Panel asleep (stock idle timeout)? Wake it the way a stock keypress does.
 * Stock's wake runs its own LCD driver, which leaves the panel and the SPI
 * in its settings: with our own path, set them up again afterwards. */
static int ensure_awake(Host *h) {
    if (LCD_ON()) return 0;
    if (h) h->wakes++;
    if (h && h->own) wos_lcd_own_idle(&h->lcd);
    WAKE();
    if (h && h->own) (void)wos_lcd_own_init(&h->lcd);
    return 1;
}

/* Take the panel over with lcd_own.c. Called once, with the stock gates
 * already closed (step == ST_LIVE). Returns 1 if our path is in use. */
__attribute__((unused)) static int own_lcd_start(Host *h) {
    uint32_t n = FW_LCD_W * FW_LCD_H * 2u;
    uint8_t *raw = (uint8_t *)SCI_ALLOC(n + 32u, FW_APP_POOL, "wos-lcd-dma", 1);
    if (!raw) return 0;
    uint16_t *buf = (uint16_t *)(((uintptr_t)raw + 31u) & ~(uintptr_t)31u);
    if (!wos_lcd_dma_ok(buf, n)) return 0; /* leak 150 KB once: rare, harmless */
    h->dma_raw = raw;
    h->lcd.dma = buf;
    wos_lcd_own_save(&h->lcd);
    esd_hold(h);
    if (wos_lcd_own_init(&h->lcd) != 0) { esd_release(h); return 0; }
    h->own = 1;
    return 1;
}

/* Hand the phone back to stock for the rest of this boot. */
static void hand_back(Host *h) {
    if (h->own) {
        wos_lcd_own_idle(&h->lcd);
        wos_lcd_own_restore(&h->lcd);   /* stock's SPI/LCDC registers */
    }
    h->own = 0;
    h->to_stock = 1;
    wos_net_stop(&h->net);
    if (h->os && !h->fault) wos_audio_off(h->os); /* a recording would never be closed */
    (void)wos_vibrate_set(0); /* nothing of ours switches the motor off after this */
    (void)wos_torch_set(0);
    esd_release(h);  /* stock's ESD check also re-inits the panel the stock way */
    WAKE(); /* stock repaints and the screen is on */
}

/* Rust panic while we own the panel: paint it and hold it for a photo. Keys
 * hand the phone back after FAULT_HOLD_MS; the radio keeps running. */
static int fault_show(Host *h, const uint8_t *p, size_t n) {
    if (!h->own || h->fault) return 0;
    uint16_t *px = wos_lcd_own_begin(&h->lcd);
    if (!px) return 0;
    for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) px[i] = 0x0008;
    wos_draw_text(px, 4, 12, (const uint8_t *)"WEAVEROS PANIC", 14, 2, 0xf800);
    if (p && n) wos_draw_text(px, 4, 34, p, (int)(n > 400u ? 400u : n), 2, 0xffff);
    wos_draw_text(px, 4, 290, (const uint8_t *)"ANY KEY: BACK TO STOCK", 22, 2, 0x07e0);
    diag_strip(h, px);
    wos_lcd_own_commit(&h->lcd);
    backlight_on(h, 0);
    uint32_t now = GET_TICK();
    h->fault = now ? now : 1;
    wos_net_stop(&h->net);
    (void)wos_vibrate_set(0); /* nothing of ours switches the motor off after this */
    (void)wos_torch_set(0);
    return 1;
}

/* Rust panic (glue.c's weak version paints and spins; this one hands back). */
void wos_c_fault(const uint8_t *p, size_t n) {
    Host *h = host();
    if (h) {
        wos_dbg_write(&h->dbg, GET_TICK(), "PANIC", 5);
        if (p && n) wos_dbg_write(&h->dbg, GET_TICK(), (const char *)p, n);
        if (!fault_show(h, p, n)) hand_back(h);
        __builtin_longjmp(h->jb, 1); /* back into the hook that armed jb */
    }
    for (;;) {}
}

/* Timer context: post the pre-allocated tick, never allocate. */
static void tick_cb(uint32_t param) {
    Host *h = (Host *)param;
    if (!h || h->magic != HOST_MAGIC || h->tick_pending || h->to_stock || !h->tick_sig) return;
    uint32_t *s = h->tick_sig;
    s[0] = TICK_CODE | (16u << 16);
    s[1] = 0;
    s[2] = 0;
    s[3] = P_APP;
    h->tick_pending = 1;
    (void)SEND_SIGNAL(s, P_APP);
}

/* Count one signal by (code, sender). Linear search over at most CENSUS_N
 * entries: no allocation, no stock calls, safe on every pass. */
static void census_note(Host *h, uint16_t code, uint32_t sender) {
    h->census_total++;
    uint8_t snd = sender > 0xffu ? 0xffu : (uint8_t)sender;
    for (uint32_t i = 0; i < h->census_n; i++) {
        if (h->census[i].code == code && h->census[i].sender == snd) { h->census[i].count++; return; }
    }
    if (h->census_n >= CENSUS_N) { h->census_lost++; return; }
    h->census[h->census_n].code = code;
    h->census[h->census_n].sender = snd;
    h->census[h->census_n].swallowed = 0;
    h->census[h->census_n].count = 1;
    h->census_n++;
}

static void census_swallowed(Host *h, uint16_t code, uint32_t sender) {
    uint8_t snd = sender > 0xffu ? 0xffu : (uint8_t)sender;
    for (uint32_t i = 0; i < h->census_n; i++)
        if (h->census[i].code == code && h->census[i].sender == snd) { h->census[i].swallowed = 1; return; }
}

static char *put_hex(char *o, const char *end, uint32_t v, int digits) {
    for (int i = digits - 1; i >= 0 && o < end; i--) *o++ = "0123456789abcdef"[(v >> (i * 4)) & 15u];
    return o;
}
static char *put_dec(char *o, const char *end, uint32_t v) {
    char t[10]; int n = 0;
    do { t[n++] = (char)('0' + v % 10u); v /= 10u; } while (v && n < 10);
    while (n && o < end) *o++ = t[--n];
    return o;
}
static char *put_str(char *o, const char *end, const char *s) {
    while (*s && o < end) *o++ = *s++;
    return o;
}

/* Text for the shell's "Signal census" screen: one line per (code, sender),
 * "code sender count [W]" (W = WeaverOS swallowed it at least once).
 * Returns the length written, 0 without a live host. */
static size_t census_text(Host *h, char *buf, size_t cap) {
    if (!h || !buf || cap < 64u) return 0;
    char *o = buf; const char *end = buf + cap - 1;
    o = put_str(o, end, "signals ");
    o = put_dec(o, end, h->census_total);
    o = put_str(o, end, ", kinds ");
    o = put_dec(o, end, h->census_n);
    if (h->census_lost) { o = put_str(o, end, ", lost "); o = put_dec(o, end, h->census_lost); }
    o = put_str(o, end, h->own ? "\nlcd own: init " : "\nlcd stock: init ");
    o = put_dec(o, end, h->lcd.inits);
    o = put_str(o, end, " frames ");
    o = put_dec(o, end, h->lcd.frames);
    o = put_str(o, end, " to ");
    o = put_dec(o, end, h->lcd.timeouts);
    o = put_str(o, end, "/");
    o = put_dec(o, end, h->lcd.frame_timeouts);
    o = put_str(o, end, "\ncode  from count\n");
    for (uint32_t i = 0; i < h->census_n && o + 24 < end; i++) {
        o = put_hex(o, end, h->census[i].code, 4);
        o = put_str(o, end, "  ");
        o = put_hex(o, end, h->census[i].sender, 2);
        o = put_str(o, end, "   ");
        o = put_dec(o, end, h->census[i].count);
        if (h->census[i].swallowed) o = put_str(o, end, " W");
        o = put_str(o, end, "\n");
    }
    *o = 0;
    return (size_t)(o - buf);
}

size_t wos_census_text(char *buf, size_t cap) { return census_text(host(), buf, cap); }

/* ---- USB debug link: the build's half of os/usbdbg (docs/boot-flash-recovery.md) ---- */

static Host *dbg_host(WosDbg *d) {
    return (Host *)(void *)((uint8_t *)d - offsetof(Host, dbg));
}

size_t wos_dbg_port_census(WosDbg *d, char *buf, size_t cap) { return census_text(dbg_host(d), buf, cap); }
const char *wos_dbg_port_build(WosDbg *d) { (void)d; return "hosted"; }
uint32_t wos_dbg_port_now(WosDbg *d) { (void)d; return GET_TICK(); }

const uint16_t *wos_dbg_port_screen(WosDbg *d, uint32_t *w, uint32_t *hh) {
    Host *h = dbg_host(d);
    *w = FW_LCD_W; *hh = FW_LCD_H;
    if (h->own && h->lcd.dma) return h->lcd.dma;  /* exactly what the panel shows, strip included */
    return h->fb_last;
}

/* RAM, and the AP peripheral windows the hosted code already touches
 * (USB/LCDC/AHB 0x20xxxxxx, APB/ADI 0x40xxxxxx, SPI 0x70xxxxxx). A read of a
 * hole in a window or a clock-gated block can still fault: stay on known
 * registers and refuse MUSB/LCDC while their AHB_EB bits are clear. */
int wos_dbg_port_addr_ok(WosDbg *d, uint32_t a, uint32_t n, int write) {
    (void)d; (void)write;
    uint32_t e = a + n;
    if (e < a) return 0;
    if (a >= FW_RAM_LO && e <= FW_RAM_HI) return 1;
    if (a >= 0x20000000u && e <= 0x21000000u) {
        uint32_t ahb_eb = *(volatile uint32_t *)0x20e00000u;
        if (a < 0x20210000u && e > 0x20200000u && !(ahb_eb & 0x10u)) return 0;
        if (a < 0x20810000u && e > 0x20800000u && !(ahb_eb & 0x800u)) return 0;
        return 1;
    }
    if (a >= 0x40000000u && e <= 0x41000000u) return 1;
    if (a >= 0x70000000u && e <= 0x71000000u) return 1;
    return 0;
}

size_t wos_dbg_port_stats(WosDbg *d, char *buf, size_t cap) {
    Host *h = dbg_host(d);
    char *o = buf, *end = buf + cap - 1;
    o = wos_dbg_put(o, end, "host.step", h->step);
    o = wos_dbg_put(o, end, "host.to_stock", h->to_stock);
    o = wos_dbg_put(o, end, "host.fault", h->fault);
    o = wos_dbg_put(o, end, "host.own", h->own);
    o = wos_dbg_put(o, end, "host.bl_off", h->bl_off);
    o = wos_dbg_put(o, end, "host.wakes", h->wakes);
    o = wos_dbg_put(o, end, "host.keys", h->keys);
    o = wos_dbg_put(o, end, "host.esd_stops", h->esd_stops);
    o = wos_dbg_put(o, end, "host.esd_held", h->esd_held);
    o = wos_dbg_put(o, end, "host.last_present", h->last_present);
    o = wos_dbg_put(o, end, "host.tick_pending", h->tick_pending);
    o = wos_dbg_put(o, end, "host.vbus", h->vbus);
    o = wos_dbg_puthex(o, end, "host.chgr_raw", h->chgr_raw);
    o = wos_dbg_put(o, end, "heap.free", heap_free());
    o = wos_dbg_put(o, end, "lcd.frames", h->lcd.frames);
    o = wos_dbg_put(o, end, "lcd.timeouts", h->lcd.timeouts);
    o = wos_dbg_put(o, end, "lcd.frame_timeouts", h->lcd.frame_timeouts);
    o = wos_dbg_put(o, end, "lcd.inits", h->lcd.inits);
    o = wos_dbg_put(o, end, "lcd.repairs", h->lcd.repairs);
    o = wos_dbg_put(o, end, "lcd.late_run", h->lcd.late_run);
    o = wos_dbg_put(o, end, "lcd.stuck", h->lcd.stuck);
    o = wos_dbg_put(o, end, "lcd.busy", h->lcd.busy);
    o = wos_dbg_put(o, end, "lcd.ready", h->lcd.ready);
    o = wos_dbg_put(o, end, "lcd.marker_ok", h->lcd.marker_ok);
    o = wos_dbg_put(o, end, "lcd.fail_why", h->lcd.fail_why);
    o = wos_dbg_put(o, end, "lcd.fail_cap_base", h->lcd.fail_cap_base);
    o = wos_dbg_put(o, end, "lcd.fail_ctl7", h->lcd.fail_ctl7);
    o = wos_dbg_put(o, end, "lcd.fail_bg", h->lcd.fail_bg);
    o = wos_dbg_put(o, end, "host.blends_dropped", h->blends_dropped);
    o = wos_dbg_put(o, end, "census.total", h->census_total);
    o = wos_dbg_put(o, end, "census.kinds", h->census_n);
    *o = 0;
    return (size_t)(o - buf);
}

/* Timer context: drive the USB link. Never allocates, never calls Rust. */
__attribute__((unused)) static void usb_cb(uint32_t param) {
    Host *h = (Host *)param;
    if (!h || h->magic != HOST_MAGIC) return;
    wos_usb_poll(&h->dbg, GET_TICK(), (int)h->vbus);
}

/* UI task, every pass: cable present? (charger status, docs/device.md). */
static void usb_vbus(Host *h, uint32_t now) {
    if (h->vbus_checked && now - h->vbus_checked < 250u) return;
    h->vbus_checked = now ? now : 1;
    h->chgr_raw = ADI_RD(FW_ADI_CHGR_STATUS);
    /* Device result 2026-11-10: with the cable in, the strip showed U0: the
     * charger bit (docs/device.md, never verified) does not see the cable under
     * stock. Without it, the USB layer asks the controller itself (DEVCTL
     * VBUS level, or stock already enumerated). WOS_USB_FORCE is kept as a
     * no-op so older build lines still work. */
    h->vbus = (h->chgr_raw & FW_ADI_CHGR_PRESENT) ? 1u : WOS_USB_VBUS_AUTO;
}

/* UI task: keys the PC sent (`itel-debug key ok`). */
static void usb_keys(Host *h, uint32_t now) {
    uint32_t code; int down;
    while (wos_dbg_key_take(&h->dbg, &code, &down)) {
        if (h->to_stock || h->fault || h->step < ST_LIVE || !h->os) continue;
        if (down) { h->keys++; if (ensure_awake(h)) h->last_present = 0; }
        if (__builtin_setjmp(h->jb) == 0) {
            if (down) wos_key(h->os, code, now);
            else wos_key_up(h->os, code);
        } else return;
        h->frame_due = 1;
    }
}

void *wos_entry_ext_signal(void **signal) {
    Host *h = host();
    if (!h || !signal || !*signal) return STOCK_DISPATCH(signal);
    uint8_t *sig = (uint8_t *)*signal;

    /* Our tick first, even after a hand-back: the loop frees whatever it
     * dispatched, so it must never free (or leave us pointing at) tick_sig. */
    if (h->tick_sig && (uint32_t *)sig == h->tick_sig) {
        void *spare = SCI_ALLOC(16u, FW_APP_POOL, "wos-tick-spare", 1);
        h->tick_pending = 0;
        if (!spare) {
            /* The loop will free tick_sig itself: forget it so tick_cb can
             * never write to or re-post freed memory. Animation stops. */
            h->tick_sig = NULL;
            return NULL;
        }
        *signal = spare; /* the loop frees the spare, we keep ours */
        h->frame_due = 1;
        return NULL;
    }
    uint16_t code = *(uint16_t *)(sig + 0);
    uint32_t sender = *(uint32_t *)(sig + 12);
    census_note(h, code, sender);
    /* Answers of the stock HTTP client to our requests (net.c): ours alone,
     * stock's MMI has no handler for them. */
    if (wos_net_signal(&h->net, sig, GET_TICK())) {
        census_swallowed(h, code, sender);
        return NULL;
    }
    if (h->to_stock) return STOCK_DISPATCH(signal);
    if (h->step < ST_LIVE || !h->os) return STOCK_DISPATCH(signal);
    if (h->fault) {
        /* Never call into WeaverOS again this boot. Keys only end the hold. */
        if (sender == FW_SIG_SENDER_KEYPAD && (code == FW_SIG_KEY_DOWN || code == FW_SIG_KEY_UP)) {
            if (code == FW_SIG_KEY_DOWN && GET_TICK() - h->fault >= FAULT_HOLD_MS) hand_back(h);
            return NULL;
        }
        return STOCK_DISPATCH(signal);
    }

    if (sender == FW_SIG_SENDER_KEYPAD && (code == FW_SIG_KEY_DOWN || code == FW_SIG_KEY_UP)) {
        uint32_t key = *(uint32_t *)(sig + 16);
        uint32_t now = GET_TICK();
        if (code == FW_SIG_KEY_DOWN) h->keys++;
        if (key == FW_KEY_STAR) wos_escape_key(&h->star_down, code == FW_SIG_KEY_DOWN, now);
        if (key == FW_KEY_HASH) wos_escape_key(&h->hash_down, code == FW_SIG_KEY_DOWN, now);
        if (wos_escape_due(h->star_down, h->hash_down, now)) {
            hand_back(h);
            return NULL;
        }
        if (code == FW_SIG_KEY_DOWN && ensure_awake(h)) h->last_present = 0; /* force a present */
        if (__builtin_setjmp(h->jb) == 0) {
            if (code == FW_SIG_KEY_DOWN) wos_key(h->os, key, now);
            else wos_key_up(h->os, key);
        } else {
            /* panicked: on the fault screen (keys stay ours) or handed back */
            return h->fault ? NULL : STOCK_DISPATCH(signal);
        }
        h->frame_due = 1;
        census_swallowed(h, code, sender);
        return NULL; /* swallowed; the loop frees the signal */
    }

    /* Modem / system signals: WeaverOS sees them first, stock keeps them. */
    uint32_t r = 0;
    if (__builtin_setjmp(h->jb) == 0) r = wos_signal(h->os, sig);
    else return STOCK_DISPATCH(signal);
    if (r & 2u) h->frame_due = 1;
    if (r & 1u) { census_swallowed(h, code, sender); return NULL; }
    return STOCK_DISPATCH(signal);
}

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) {
    Host *h = host();
    if (h && !h->to_stock && h->step >= ST_LIVE) return 0; /* only WeaverOS reaches the panel */
    return STOCK_LCD(a, b, c, d, e, f);
}

/* Stock widgets (lists, scrolling strings, menu layers) also blit layers
 * through ui_layer.c's blend+flush wrapper, which reaches LCD_InvalidateRect
 * without passing the GUILCD core: the stock UI flashing over WeaverOS
 * (docs/history.md). Drop it the same way while WeaverOS owns the screen. Both stock
 * callers ignore the return value. */
#define STOCK_LAYER_BLEND ((int (*)(int, int, int, int, int))FW_STOCK_LAYER_BLEND)
int wos_entry_layer_gate(int a, int b, int c, int d, int e) {
#ifndef WOS_LAYER_PASS
    /* Device result 2026-11-09 (image 68d21f19): dropping these blits while
     * live left the panel black with the backlight on. This blit is what
     * carries the main buffer to the panel, so let it through, but refill
     * the main buffer with WeaverOS's frame first: whatever stock drew into
     * it since our last present never reaches the screen. */
    Host *h = host();
    /* Our own panel path: no stock blit may reach the LCDC or the SPI. */
    if (h && !h->to_stock && h->step >= ST_LIVE && h->own) return 0;
    if (h && !h->to_stock && h->step >= ST_LIVE && h->os) {
        uint16_t *px = GET_BUFFER();
        const uint16_t *src = wos_fb_pixels(h->os);
        if (px && src)
            for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) px[i] = src[i];
    }
#endif
    /* WOS_LAYER_PASS: plain pass-through, the display path of the
     * device-proven image edc9189b (stock blits reach the panel). */
    return STOCK_LAYER_BLEND(a, b, c, d, e);
}

/* Every stock call of the kernel blend (which programs the LCDC and the SPI
 * and starts a transfer) comes through one import veneer, re-pointed here.
 * While our own panel path is live, none may run: the two BL gates above
 * missed three ui_layer.c callers, and on the phone stock's transfers fought
 * ours (mangled picture, panel re-inits; 2026-11-10). */
#define KERNEL_BLEND ((int (*)(int, int, int, int, int))FW_KERNEL_LAYER_BLEND)
int wos_entry_blend_gate(int a, int b, int c, int d, int e) {
    Host *h = host();
    if (h) {
        if (!h->to_stock && h->step >= ST_LIVE && h->own) {
            h->blends_dropped++;
            return 0;
        }
        /* Stock flush path (WOS_STOCK_FLUSH builds): the blend carries the
         * main buffer to the panel, so it must run, but with our frame in
         * the main buffer, for every caller and not only the two BL sites. */
        if (!h->to_stock && h->step >= ST_LIVE && h->os) {
            uint16_t *px = GET_BUFFER();
            const uint16_t *src = wos_fb_pixels(h->os);
            if (px && src)
                for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) px[i] = src[i];
            h->blends_dropped++;
        }
        return KERNEL_BLEND(a, b, c, d, e);
    }
    /* Not the UI task, or before WeaverOS claimed it: the Host block is out
     * of reach, so ask the hardware whether our set-up is in place. */
    if (wos_lcd_own_marked()) return 0;
    return KERNEL_BLEND(a, b, c, d, e);
}

int wos_entry_mmi_update(int argument) {
    int result = STOCK_UPDATE(argument); /* stock first, every pass */

    uint32_t *t = app_thread();
    if (!t) return result;
    Host *h = host();
    uint32_t now = GET_TICK();
    if (h) usb_vbus(h, now);   /* the debug link keeps running after a hand-back */
    if (h && h->to_stock) return result;

    if (!h) {
        if (now < T_READY_MS || LCD_RAW_SLOT == 0u || heap_free() < HEAP_START) return result;
        Host *n = (Host *)SCI_ALLOC(sizeof(Host), FW_APP_POOL, "weaveros-host", 1);
        if (!n) return result;
        uint8_t *b = (uint8_t *)n;
        for (size_t i = 0; i < sizeof(Host); i++) b[i] = 0;
        n->magic = HOST_MAGIC;
        n->step = ST_CLAIMED;
        n->t0 = now ? now : 1;
        wos_dbg_init(&n->dbg);
        t[FW_THREAD_PARAM_WORD] = (uint32_t)n;
#ifndef WOS_NO_USBDBG
        usb_vbus(n, now);
        (void)PERIOD_TIMER("wos-usb", usb_cb, (uint32_t)n, USB_POLL_MS, 1u);
#else
        n->dbg.enabled = 0;
#endif
        wos_log("weaveros hosted: host block %p, %u bytes", (void *)n, (unsigned)sizeof(Host));
        return result;
    }

    if (h->step == ST_CLAIMED) {
        if (now - h->t0 < STEP_MS || heap_free() < HEAP_INIT) return result;
        if (__builtin_setjmp(h->jb) == 0) h->os = wos_init_own(now);
        else return result; /* panicked in init: handed back */
        if (!h->os) { hand_back(h); return result; }
        h->tick_sig = (uint32_t *)SCI_ALLOC(16u, FW_APP_POOL, "wos-tick", 1);
        h->step = ST_LIVE;
        (void)ensure_awake(h);
#ifndef WOS_STOCK_FLUSH
        (void)own_lcd_start(h);
#endif
        if (__builtin_setjmp(h->jb) == 0) (void)wos_frame(h->os, now);
        else return result;
        present(h, now);
        h->last_keep = now ? now : 1;
        if (h->tick_sig) (void)PERIOD_TIMER("wos-tick", tick_cb, (uint32_t)h, TICK_MS, 1u);
        return result;
    }

    /* Live. */
    if (h->fault) {
        if (h->own) esd_hold(h);
        return result;
    }
    if (h->own) esd_hold(h);
    usb_keys(h, now);
    wos_net_tick(&h->net, now);
    if (h->net.changed) { h->net.changed = 0; h->frame_due = 1; }
    /* Check on timer-driven updates too: holding keys need not emit repeats. */
    if (wos_escape_due(h->star_down, h->hash_down, now)) {
        hand_back(h);
        return result;
    }
    if (now - h->last_keep >= KEEP_MS) {
        KEEP_AWAKE();
        h->last_keep = now ? now : 1;
        h->bl_off = 0; /* if stock's keep-awake lit the backlight, the next asleep frame turns it off again */
    }
    int force = ensure_awake(h);
    if (h->frame_due || force || now - h->last_present >= 1000u) {
        h->frame_due = 0;
        uint32_t f = 0;
        if (__builtin_setjmp(h->jb) == 0) f = wos_frame(h->os, now);
        else return result;
        if (f & 4u) {                              /* WeaverOS is asleep */
            backlight_off(h);
            h->last_present = now ? now : 1;       /* idle at 1 frame/s */
        }
        else if ((f & 1u) || force) present(h, now);
        else backlight_on(h, now);
    }
    return result;
}
