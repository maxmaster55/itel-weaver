/* WeaverOS boot-loop bisect image (diagnostic, not the product).
 *
 * The stock UI keeps running normally. A 12-block status band at the top
 * of the screen (rows 0..19) shows one block per step. Steps run at fixed
 * times after boot, so if the phone reboots, the number of coloured blocks
 * seen just before the reboot tells us which step kills it.
 *
 *   block 0   (always)   white: the hook runs
 *   block 1-5 (20..36 s) code pages deep in the blob (pager test):
 *                        after .text, +256K, +1M, +2M, +4.5M. green = ran
 *   block 6   (40 s)     P_APP thread found: green; not found: red.
 *                        yellow = its entry-parameter slot is not zero
 *   block 7   (44 s)     slot write (as the full image does, even when the
 *                        slot was not zero): green = stored and read back
 *   block 8   (48 s)     3 x 153600-byte SCI allocations: green / red
 *   block 9   (52 s)     wos_init (Rust shell init): green / red
 *   block 10  (56 s)     wos_frame (Rust draws into its own buffer): green
 *   block 11  (60 s)     WeaverOS frame copied over the screen below the
 *                        band (stock still draws too, so it flickers)
 *
 * grey = not reached yet. Only P_APP-state steps use the slot; steps 0-6
 * are stateless (recomputed on every MMI update).
 */
#include <stdint.h>
#include <stddef.h>

#define STOCK_DISPATCH ((void *(*)(void **))0x88b0a779u)
#define STOCK_UPDATE ((int (*)(int))0x882ce7fbu)
#define STOCK_LCD ((int (*)(int,int,int,int,int,int))0x882baa15u)
#define GET_BUFFER ((uint16_t *(*)(void))0x81010609u)
#define GET_TICK ((uint32_t (*)(void))0x8151e24fu)
#define INVALIDATE ((int (*)(int,int,int,int,int))0x80eaa149u)
#define SCI_ALLOC ((void *(*)(uint32_t, uint32_t, const char *, uint32_t))0x8151e879u)

#define GREY 0x8410u
#define WHITE 0xffffu
#define GREEN 0x07e0u
#define RED 0xf800u
#define YELLOW 0xffe0u
#define BLUE 0x001fu

#define DIAG_MAGIC 0x44494147u /* 'DIAG' */

extern void *wos_init(uint32_t now);
extern uint32_t wos_frame(void *os, uint32_t now);
extern const uint16_t *wos_fb_pixels(void *os);

typedef struct {
    uint32_t magic;
    uint32_t alloc_ok;   /* 0 untried, 1 ok, 2 failed */
    uint32_t init_ok;    /* same */
    uint32_t frame_ok;
    void *big[3];
    void *os;
    size_t text_size;
} Diag;

/* Pager probes, placed at fixed offsets by userimg-diag.ld. */
__attribute__((section(".probe0"), noinline)) uint16_t probe0(void) { return GREEN; }
__attribute__((section(".probe1"), noinline)) uint16_t probe1(void) { return GREEN; }
__attribute__((section(".probe2"), noinline)) uint16_t probe2(void) { return GREEN; }
__attribute__((section(".probe3"), noinline)) uint16_t probe3(void) { return GREEN; }
__attribute__((section(".probe4"), noinline)) uint16_t probe4(void) { return GREEN; }

static uint32_t *app_thread(void) {
    uint32_t *thread = *(uint32_t **)0x81c21f78u;
    uintptr_t a = (uintptr_t)thread;
    if (a < 0x80000008u || a > 0x83fff000u || (a & 3u)) return NULL;
    if (thread[-2] != 0x20021201u || thread[-1] != 21u) return NULL;
    return thread;
}

static Diag *diag_state(void) {
    uint32_t *t = app_thread();
    if (!t) return NULL;
    Diag *d = (Diag *)t[25];
    uintptr_t a = (uintptr_t)d;
    if (a >= 0x80000000u && a <= 0x84000000u - sizeof(Diag) && !(a & 3u) && d->magic == DIAG_MAGIC)
        return d;
    return NULL;
}

size_t *wos_text_size_slot(void) {
    static const size_t fallback = 0; /* rodata; never written */
    Diag *d = diag_state();
    return d ? &d->text_size : (size_t *)&fallback;
}

void *wos_entry_ext_signal(void **signal) { return STOCK_DISPATCH(signal); }

int wos_entry_lcd_gate(int a, int b, int c, int d, int e, int f) { return STOCK_LCD(a, b, c, d, e, f); }

static void block(uint16_t *px, int i, uint16_t colour) {
    for (int y = 2; y < 18; y++)
        for (int x = i * 20 + 2; x < i * 20 + 18; x++) px[y * 240 + x] = colour;
}

int wos_entry_mmi_update(int argument) {
    int result = STOCK_UPDATE(argument);
    uint16_t *px = GET_BUFFER();
    if (!px) return result;
    uint32_t s = GET_TICK() / 1000u;
    uint16_t c[12];
    for (int i = 0; i < 12; i++) c[i] = GREY;
    c[0] = WHITE;

    if (s >= 20) c[1] = probe0();
    if (s >= 24) c[2] = probe1();
    if (s >= 28) c[3] = probe2();
    if (s >= 32) c[4] = probe3();
    if (s >= 36) c[5] = probe4();

    uint32_t *t = (s >= 40) ? app_thread() : NULL;
    if (s >= 40) {
        if (!t) c[6] = RED;
        else c[6] = (t[25] == 0 || diag_state()) ? GREEN : YELLOW;
    }

    Diag *d = diag_state();
    /* Like the full image: overwrite the slot even if stock left a value
     * there (block 6 yellow records that it was not zero). */
    if (s >= 44 && t && !d) {
        Diag *n = SCI_ALLOC(sizeof(Diag), 0x44444444u, "wos-diag", 1);
        if (n) {
            uint8_t *b = (uint8_t *)n;
            for (size_t i = 0; i < sizeof(Diag); i++) b[i] = 0;
            n->magic = DIAG_MAGIC;
            t[25] = (uint32_t)n;
        }
        d = diag_state();
    }
    if (s >= 44) c[7] = d ? GREEN : RED;

    if (d && s >= 48) {
        if (!d->alloc_ok) {
            d->alloc_ok = 1;
            for (int i = 0; i < 3; i++) {
                d->big[i] = SCI_ALLOC(153600, 0x44444444u, "wos-diag-fb", 2);
                if (!d->big[i]) d->alloc_ok = 2;
            }
        }
        c[8] = d->alloc_ok == 1 ? GREEN : RED;
    }
    if (d && s >= 52 && d->alloc_ok == 1) {
        if (!d->init_ok) {
            d->init_ok = 2; /* if this never returns, the phone resets */
            d->os = wos_init(GET_TICK());
            d->init_ok = d->os ? 1 : 2;
        }
        c[9] = d->init_ok == 1 ? GREEN : RED;
    }
    if (d && s >= 56 && d->init_ok == 1) {
        wos_frame(d->os, GET_TICK());
        d->frame_ok = 1;
        c[10] = GREEN;
    }
    if (d && s >= 60 && d->frame_ok) {
        const uint16_t *src = wos_fb_pixels(d->os);
        if (src) {
            for (int i = 240 * 20; i < 240 * 320; i++) px[i] = src[i];
            c[11] = BLUE;
        } else {
            c[11] = RED;
        }
    }

    for (int i = 0; i < 240 * 20; i++) px[i] = 0;
    for (int i = 0; i < 12; i++) block(px, i, c[i]);
    INVALIDATE(0, 0, 0, 239, (s >= 60 && c[11] == BLUE) ? 319 : 19);
    return result;
}
