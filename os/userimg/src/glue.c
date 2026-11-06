#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>

#define WEAVER_MAGIC 0x57454156 // 'WEAV'

typedef struct WeaverState {
    uint32_t magic;           // WEAVER_MAGIC
    uint32_t active;          // 1 = WeaverOS owns UI, 0 = Stock MMI owns UI
    uint32_t star_down_time;  // ms when * was pressed down, 0 if up
    uint32_t hash_down_time;  // ms when # was pressed down, 0 if up
    size_t   text_size;       // text size slot for wp_text_size_slot()
    void*    os_ptr;          // Rust Box<Os> pointer
    uint32_t last_frame_time;
    uint32_t panic_tripped;
    uint32_t first_frame_done;
    void*    test_buf;        // diagnostic: 150 KB heap self-test block
} WeaverState;

// Rust exports
extern void* wos_init(uint32_t now);
extern void wos_key(void* os_ptr, uint32_t code, uint32_t now);
extern void wos_key_up(void* os_ptr, uint32_t code);
extern uint32_t wos_frame(void* os_ptr, uint32_t now);
extern const uint16_t* wos_fb_pixels(void* os_ptr);
extern uint32_t wos_fps(void* os_ptr);
extern int wos_incoming_call(void* os_ptr, const uint8_t* sig);
extern void wos_call_signal(void* os_ptr, uint16_t code, const uint8_t* sig);

// ============================================================
// Stock MOCOR Telephony & Audio Services (Stage 2)
// ============================================================

// 1. Voice Calls
typedef void (*mmiapicc_make_call_fn)(uint32_t dual_sys, const uint8_t* number_str, uint32_t number_len,
                                      uint32_t call_type, uint32_t call_origin, uint32_t sim_account,
                                      uint32_t flag1, uint32_t flag2);
#define MMIAPICC_MakeCall ((mmiapicc_make_call_fn)0x880E1D25)

typedef int (*mmiapicc_hangup_call_fn)(uint32_t cause);
#define MMIAPICC_HangUpCall ((mmiapicc_hangup_call_fn)0x880E5507)

typedef void (*mmicc_answer_call_fn)(void);
#define MMICC_AnswerCall ((mmicc_answer_call_fn)0x880E6191)

// 2. Audio & Volume Control
typedef void (*mmiapicc_set_call_volume_fn)(uint32_t volume);
#define MMIAPICC_SetCallVolume ((mmiapicc_set_call_volume_fn)0x8804BB3F)

typedef int (*mmicc_enable_mute_fn)(int is_mute);
#define MMICC_EnableMute ((mmicc_enable_mute_fn)0x8804C055)

typedef int (*armvb_set_downlink_mute_fn)(int is_mute);
#define ARMVB_SetDownlinkMute ((armvb_set_downlink_mute_fn)0x8867FAEF)

// 3. FM Radio (UserImg ARM veneers -> Kernel drivers)
typedef int (*fm_open_fn)(void);
#define FM_Open ((fm_open_fn)0x8838BE84)

typedef int (*fm_manual_seek_fn)(uint32_t freq_100khz, uint32_t arg2, uint32_t arg3, uint32_t arg4);
#define FM_ManualSeek ((fm_manual_seek_fn)0x8838BE94)

typedef int (*fm_play_stop_fn)(void);
#define FM_PlayStop ((fm_play_stop_fn)0x8838B6CC)

typedef int (*fm_close_fn)(void);
#define FM_Close ((fm_close_fn)0x8838BE8C)

typedef int (*armvb_fm_set_volume_fn)(uint32_t volume);
#define ARMVB_FM_SetVolume ((armvb_fm_set_volume_fn)0x8868252F)

typedef int (*armvb_fm_set_mute_fn)(int is_mute);
#define ARMVB_FM_SetMute ((armvb_fm_set_mute_fn)0x886820F3)

// 4. Signal 41317 (APP_MN_SETUP_IND) struct layout
typedef struct __attribute__((packed)) {
    uint16_t signal_code;         // offset 0x00
    uint16_t signal_size;         // offset 0x02
    void*    pre_ptr;             // offset 0x04
    void*    suc_ptr;             // offset 0x08
    uint32_t sender;              // offset 0x0c
    uint8_t  call_id;             // offset 0x10 (16)
    uint8_t  calling_num_present; // offset 0x11 (17)
    uint8_t  reserved1[2];        // offset 0x12 (18..19)
    uint32_t number_type;         // offset 0x14 (20)
    uint8_t  reserved2[12];       // offset 0x18 (24..35)
    uint16_t bcd_len;             // offset 0x24 (36)
    uint8_t  bcd_number[20];      // offset 0x26 (38..57)
    uint8_t  reserved3[58];       // offset 0x3a (58..115)
    uint32_t dual_sys;            // offset 0x74 (116)
    uint32_t call_type;           // offset 0x78 (120)
    uint32_t reserved4;           // offset 0x7c (124)
    uint32_t is_ip_call;          // offset 0x80 (128)
    char     calling_uri[128];    // offset 0x84 (132..259)
    uint8_t  reserved5[4];        // offset 0x104 (260..263)
} app_mn_setup_ind_t;

_Static_assert(sizeof(app_mn_setup_ind_t) == 264, "app_mn_setup_ind_t must be 264 bytes");
_Static_assert(offsetof(app_mn_setup_ind_t, call_id) == 16, "call_id offset must be 16");
_Static_assert(offsetof(app_mn_setup_ind_t, bcd_number) == 38, "bcd_number offset must be 38");
_Static_assert(offsetof(app_mn_setup_ind_t, dual_sys) == 116, "dual_sys offset must be 116");
_Static_assert(offsetof(app_mn_setup_ind_t, calling_uri) == 132, "calling_uri offset must be 132");

// 5. Glue wrappers called by Rust services module
void wos_mmi_make_call(uint32_t dual_sys, const uint8_t* number_str, uint32_t number_len) {
    if (!number_str || number_len == 0) return;
    uint8_t buf[48];
    uint32_t len = number_len < 40 ? number_len : 40;
    for (uint32_t i = 0; i < len; i++) {
        buf[i] = number_str[i];
    }
    buf[len] = '\0';
    MMIAPICC_MakeCall(dual_sys, buf, len, 0, 0, dual_sys, 0, 0);
}

int wos_mmi_hangup_call(uint32_t cause) {
    return MMIAPICC_HangUpCall(cause);
}

void wos_mmi_answer_call(void) {
    MMICC_AnswerCall();
}

void wos_mmi_set_call_volume(uint32_t volume) {
    MMIAPICC_SetCallVolume(volume);
}

int wos_fm_open(void) {
    return FM_Open();
}

int wos_fm_manual_seek(uint32_t freq_100khz) {
    return FM_ManualSeek(freq_100khz, 1, 0, 0);
}

int wos_fm_play_stop(void) {
    return FM_PlayStop();
}

int wos_fm_close(void) {
    return FM_Close();
}

int wos_fm_set_volume(uint32_t volume) {
    return ARMVB_FM_SetVolume(volume);
}

int wos_fm_set_mute(int is_mute) {
    return ARMVB_FM_SetMute(is_mute);
}

int wos_audio_set_mic_mute(int is_mute) {
    return MMICC_EnableMute(is_mute);
}

int wos_audio_set_speaker_mute(int is_mute) {
    return ARMVB_SetDownlinkMute(is_mute);
}

// Stock MOCOR kernel allocator
typedef void* (*sci_alloc_fn)(uint32_t size, uint32_t magic, const char* file, uint32_t line);
#define SCI_ALLOC_APP ((sci_alloc_fn)0x8151E879)
/* 0x33333333 selects a 100 KiB base heap: a single framebuffer is
 * 153600 bytes. Use the stock application allocator, as the LCD does. */
#define WEAVER_ALLOC_POOL 0x44444444u

typedef void (*sci_free_fn)(void* ptr, const char* file, uint32_t line);
#define SCI_FREE ((sci_free_fn)0x8151EBE3)

// Stock MOCOR timer / tick
typedef uint32_t (*get_tick_fn)(void);
#define SCI_GetTickCount ((get_tick_fn)0x8151E24F)

// Stock UserImg functions to call/fall back to
typedef void* (*stock_ext_dispatch_fn)(void** sig_ptr_ptr);
#define STOCK_EXT_DISPATCH ((stock_ext_dispatch_fn)0x88B0A779)

typedef int (*stock_mmi_update_fn)(int arg);
#define STOCK_MMI_UPDATE ((stock_mmi_update_fn)0x882CE7FB)

typedef int (*stock_lcd_gate_fn)(int a1, int a2, int a3, int a4, int a5, int a6);
#define STOCK_LCD_GATE ((stock_lcd_gate_fn)0x882BAA15)

// LCD buffer getter & invalidate
typedef uint16_t* (*lcd_get_buffer_fn)(void);
#define LCD_GetMainBuffer ((lcd_get_buffer_fn)0x81010609)

typedef int (*lcd_invalidate_fn)(int lcd_id, int left, int top, int right, int bottom);
#define LCD_InvalidateRect ((lcd_invalidate_fn)0x80EAA149)

static inline uint32_t *app_thread(void) {
    uint32_t *thread = *(uint32_t **)0x81c21f78;
    uintptr_t address = (uintptr_t)thread;
    if (address < 0x80000008u || address > 0x83fff000u || (address & 3u))
        return NULL;
    /* MOCOR's header precedes TX_THREAD by eight bytes. LCD wrappers
     * can be reached from other tasks; their entry parameter is not ours. */
    if (thread[-2] != 0x20021201u || thread[-1] != 21u) return NULL;
    return thread;
}

static inline WeaverState* get_state(void) {
    // Current thread is T_P_APP (thread id 21).
    // ThreadX _tx_thread_current_ptr is at 0x81C21F78.
    uint32_t* cur_thread = app_thread();
    if (!cur_thread) return NULL;
    // tx_thread_entry_parameter is at offset 100 (0x64), i.e. cur_thread[25]
    WeaverState* s = (WeaverState*)(cur_thread[25]);
    uintptr_t address = (uintptr_t)s;
    if (address >= 0x80000000u && address <= 0x84000000u - sizeof(*s)
        && !(address & 3u) && s->magic == WEAVER_MAGIC) {
        return s;
    }
    return NULL;
}


// ------------------------------------------------------------ on-screen fault
/* A 3x5 pixel font (rodata only) so a Rust panic paints "WEAVEROS PANIC
 * <file:line>" on the LCD and holds it, instead of rebooting silently. Each
 * glyph row uses the low three bits: bit2 = left column, bit0 = right column. */
static const uint8_t FONT_DIGIT[10][5] = {
    {7,5,5,5,7},{2,6,2,2,7},{7,1,7,4,7},{7,1,7,1,7},{5,5,7,1,1},
    {7,4,7,1,7},{7,4,7,5,7},{7,1,2,2,2},{7,5,7,5,7},{7,5,7,1,7},
};
static const uint8_t FONT_ALPHA[26][5] = {
    {7,5,7,5,5},{6,5,6,5,6},{7,4,4,4,7},{6,5,5,5,6},{7,4,6,4,7},
    {7,4,6,4,4},{7,4,5,5,7},{5,5,7,5,5},{7,2,2,2,7},{1,1,1,5,7},
    {5,5,6,5,5},{4,4,4,4,7},{5,7,7,5,5},{5,7,7,7,5},{7,5,5,5,7},
    {7,5,7,4,4},{7,5,5,7,3},{7,5,6,5,5},{7,4,7,1,7},{7,2,2,2,2},
    {5,5,5,5,7},{5,5,5,5,2},{5,5,7,7,5},{5,5,2,5,5},{5,5,2,2,2},
    {7,1,2,4,7},
};
static const uint8_t G_COLON[5]  = {0,2,0,2,0};
static const uint8_t G_SLASH[5]  = {1,1,2,4,4};
static const uint8_t G_DOT[5]    = {0,0,0,0,2};
static const uint8_t G_DASH[5]   = {0,0,7,0,0};
static const uint8_t G_USCORE[5] = {0,0,0,0,7};

static const uint8_t* glyph_for(uint8_t ch) {
    if (ch >= '0' && ch <= '9') return FONT_DIGIT[ch - '0'];
    if (ch >= 'a' && ch <= 'z') ch = (uint8_t)(ch - 32);
    if (ch >= 'A' && ch <= 'Z') return FONT_ALPHA[ch - 'A'];
    switch (ch) {
    case ':': return G_COLON;
    case '/': return G_SLASH;
    case '.': return G_DOT;
    case '-': return G_DASH;
    case '_': return G_USCORE;
    default:  return 0; /* space / unknown: blank cell */
    }
}

static void put_cell(uint16_t* px, int x, int y, const uint8_t* g, int sc, uint16_t color) {
    for (int r = 0; r < 5; r++)
        for (int c = 0; c < 3; c++)
            if (g[r] & (1 << (2 - c)))
                for (int sy = 0; sy < sc; sy++)
                    for (int sx = 0; sx < sc; sx++) {
                        int xx = x + c * sc + sx, yy = y + r * sc + sy;
                        if (xx >= 0 && xx < 240 && yy >= 0 && yy < 320)
                            px[yy * 240 + xx] = color;
                    }
}

static void draw_text(uint16_t* px, int x0, int y0, const uint8_t* s, int n, int sc, uint16_t color) {
    int x = x0, y = y0;
    int cw = 4 * sc, ch = 6 * sc; /* 3x5 glyph + 1px spacing, scaled */
    for (int i = 0; i < n; i++) {
        uint8_t c = s[i];
        if (c == '\n') { x = x0; y += ch; continue; }
        if (x + cw > 238) { x = x0; y += ch; }
        if (y + ch > 316) break;
        const uint8_t* g = glyph_for(c);
        if (g) put_cell(px, x, y, g, sc, color);
        x += cw;
    }
}

/* Called from the Rust panic handler (lib.rs). Paints the panic text so the
 * owner can read file:line, then holds it on screen. */
void wos_c_fault(const uint8_t* p, size_t n) {
    WeaverState* s = get_state();
    if (s) s->panic_tripped = 1;
    uint16_t* px = LCD_GetMainBuffer();
    if (px) {
        for (int i = 0; i < 240 * 320; i++) px[i] = 0x0008; /* near-black */
        draw_text(px, 4, 4, (const uint8_t*)"WEAVEROS PANIC", 14, 2, 0xf800);
        if (p && n) draw_text(px, 4, 26, p, (int)n, 2, 0xffff);
        LCD_InvalidateRect(0, 0, 0, 239, 319);
    }
    for (;;) __asm__ __volatile__("" ::: "memory");
}

#ifndef WOS_DIAG /* the bisect image (diag.c) supplies its own hooks */
// ------------------------------------------------------------ hooks
/*
 * Device history (docs/19-userimg-bootloop.md):
 * - images that started WeaverOS on the first hook (power-on logo) looped;
 * - the bisect image (diag.c) ran every step without a reset: stock
 *   untouched, one step per MMI update, starting ~44 s after boot;
 * - 6666bf89 (15 s, all at once, dropped stock flushes, Rust handled call
 *   signals) and 5e6a0f66 (30 s, flushes forwarded) both reset at takeover.
 * So this follows the bisect image exactly: stock untouched until
 * TAKEOVER_MS, then one step per MMI update (slot, Rust init, first frame,
 * take over), a status band until WeaverOS is on screen, and no Rust code
 * on modem signals (an incoming call just hands the screen back to stock).
 */
#define TAKEOVER_MS 45000u
static inline int booting(void) { return SCI_GetTickCount() < TAKEOVER_MS; }

/* Diagnostic staging: each value is the big on-screen digit = milestone
 * survived. 1 state block, 2 a fresh 150 KB heap block returned, 3 wrote every
 * page of it (heap really usable), 4 wos_init returned, 5 first wos_frame
 * returned, 6 live. The last digit seen before a reset is the failing step. */
enum { HS_STATE = 1, HS_ALLOC = 2, HS_WRITE = 3, HS_INIT = 4, HS_FRAME = 5, HS_LIVE = 6 };

static void band(uint16_t* px, int stage) {
    /* One big readable digit = the milestone survived so far, so a crash during
     * takeover tells us the exact step:
     *   0 state alloc failed   1 state block ok, about to run wos_init
     *   2 wos_init ok          3 first frame ok, about to take over the screen
     * The last number seen before a reset is where it died. Rows 0..45. */
    for (int i = 0; i < 240 * 46; i++) px[i] = 0;
    if (stage >= 0 && stage <= 9)
        put_cell(px, 10, 3, FONT_DIGIT[stage], 8, 0x07e0u);
}

static int live(WeaverState* s) {
    return s && s->active && !s->panic_tripped && s->os_ptr && s->first_frame_done >= HS_LIVE;
}

static void copy_frame(WeaverState* s) {
    const uint16_t* src = wos_fb_pixels(s->os_ptr);
    uint16_t* dst = LCD_GetMainBuffer();
    if (src && dst) {
        uint32_t* d32 = (uint32_t*)dst;
        const uint32_t* s32 = (const uint32_t*)src;
        for (int i = 0; i < (240 * 320 * 2) / 4; i++) d32[i] = s32[i];
    }
}

void* wos_entry_ext_signal(void** sig_ptr_ptr) {
    if (booting()) return STOCK_EXT_DISPATCH(sig_ptr_ptr);
    WeaverState* s = get_state();
    if (!live(s) || !sig_ptr_ptr || !*sig_ptr_ptr) return STOCK_EXT_DISPATCH(sig_ptr_ptr);

    uint8_t* sig = (uint8_t*)(*sig_ptr_ptr);
    uint16_t code = *(uint16_t*)(sig + 0);
    uint32_t sender = *(uint32_t*)(sig + 12);
    uint32_t now = SCI_GetTickCount();

    /* Incoming call (APP_MN_SETUP_IND, inferred 41317): give the screen to
     * the stock call UI. No Rust parsing of modem signals in this build. */
    if (code == 41317) {
        s->active = 0;
        return STOCK_EXT_DISPATCH(sig_ptr_ptr);
    }

    if (sender == 2 && (code == 0x201 || code == 0x202)) {
        uint32_t key_code = *(uint32_t*)(sig + 16);
        if (code == 0x201) {
            if (key_code == 0x2a) s->star_down_time = now ? now : 1;
            if (key_code == 0x23) s->hash_down_time = now ? now : 1;
        } else {
            if (key_code == 0x2a) s->star_down_time = 0;
            if (key_code == 0x23) s->hash_down_time = 0;
        }
        if (s->star_down_time && s->hash_down_time) {
            uint32_t earlier = s->star_down_time < s->hash_down_time ? s->star_down_time : s->hash_down_time;
            if (now >= earlier && (now - earlier) >= 3000) {
                s->active = 0;
                s->star_down_time = 0;
                s->hash_down_time = 0;
                return STOCK_EXT_DISPATCH(sig_ptr_ptr);
            }
        }
        if (code == 0x201) wos_key(s->os_ptr, key_code, now);
        else wos_key_up(s->os_ptr, key_code);
        return NULL; /* swallowed: stock never sees the key */
    }
    return STOCK_EXT_DISPATCH(sig_ptr_ptr);
}

/* DIAGNOSTIC takeover with a C heap self-test. Stock runs untouched until 45 s,
 * then one step every ~3 s, each shown as a big digit = the milestone survived.
 * The owner saw "2" (wos_init) crash with no panic/OOM text and the cable can't
 * read RAM, so this isolates the one thing suspected: writing a fresh 150 KB
 * block from the stock app heap. If step 3 (the C write) crashes, the heap hands
 * back memory that is not usable yet; if it survives and wos_init (step 4) still
 * crashes, the big buffers are fine and the fault is elsewhere in Rust. */
#define T_STATE 45u
#define T_ALLOC 48u
#define T_WRITE 51u
#define T_INIT 54u
#define T_FRAME 57u
#define T_LIVE 60u
#define WOS_TESTLEN 153600u

int wos_entry_mmi_update(int arg) {
    int result = STOCK_MMI_UPDATE(arg);
    uint32_t sec = SCI_GetTickCount() / 1000u;
    if (sec < T_STATE) return result; /* booting: leave stock completely alone */

    uint16_t* px = LCD_GetMainBuffer();
    WeaverState* s = get_state();

    if (!s) {
        /* 1: state block in the P_APP slot (no Rust yet) */
        uint32_t* t = app_thread();
        if (t) {
            WeaverState* n = (WeaverState*)SCI_ALLOC_APP(sizeof(WeaverState), WEAVER_ALLOC_POOL, "weaveros", 1);
            if (n) {
                uint8_t* p = (uint8_t*)n;
                for (size_t i = 0; i < sizeof(WeaverState); i++) p[i] = 0;
                n->magic = WEAVER_MAGIC;
                n->active = 1;
                n->first_frame_done = HS_STATE;
                t[25] = (uint32_t)n;
            }
        }
        if (px) { band(px, get_state() ? HS_STATE : 0); LCD_InvalidateRect(0, 0, 0, 239, 45); }
        return result;
    }
    if (!s->active || s->panic_tripped) return result;

    uint32_t now = SCI_GetTickCount();
    switch (s->first_frame_done) {
    case HS_STATE: /* 2 (>=48 s): allocate a fresh 150 KB block from the app heap */
        if (sec >= T_ALLOC) {
            s->test_buf = SCI_ALLOC_APP(WOS_TESTLEN, WEAVER_ALLOC_POOL, "heaptest", 1);
            if (!s->test_buf) { s->active = 0; if (px) { band(px, 0); LCD_InvalidateRect(0, 0, 0, 239, 45); } return result; }
            s->first_frame_done = HS_ALLOC;
        }
        if (px) { band(px, s->first_frame_done); LCD_InvalidateRect(0, 0, 0, 239, 45); }
        return result;
    case HS_ALLOC: /* 3 (>=51 s): touch every page of that block (the real heap test) */
        if (sec >= T_WRITE) {
            volatile uint8_t* b = (volatile uint8_t*)s->test_buf;
            for (uint32_t i = 0; i < WOS_TESTLEN; i += 64u) b[i] = (uint8_t)i;
            b[WOS_TESTLEN - 1] = 0xA5u;
            s->first_frame_done = HS_WRITE;
        }
        if (px) { band(px, s->first_frame_done); LCD_InvalidateRect(0, 0, 0, 239, 45); }
        return result;
    case HS_WRITE: /* 4 (>=54 s): Rust init (shell + a second 150 KB framebuffer) */
        if (sec >= T_INIT) {
            s->os_ptr = wos_init(now);
            if (!s->os_ptr) { s->active = 0; return result; }
            s->first_frame_done = HS_INIT;
        }
        if (px) { band(px, s->first_frame_done); LCD_InvalidateRect(0, 0, 0, 239, 45); }
        return result;
    case HS_INIT: /* 5 (>=57 s): first frame into our own buffer */
        if (sec >= T_FRAME) {
            (void)wos_frame(s->os_ptr, now);
            s->first_frame_done = HS_FRAME;
        }
        if (px) { band(px, s->first_frame_done); LCD_InvalidateRect(0, 0, 0, 239, 45); }
        return result;
    case HS_FRAME: /* 6 (>=60 s): take over the whole screen */
        if (sec < T_LIVE) {
            if (px) { band(px, HS_FRAME); LCD_InvalidateRect(0, 0, 0, 239, 45); }
            return result;
        }
        s->first_frame_done = HS_LIVE;
        /* fall through to the first live present */
    default: /* live: render and present the whole screen */
        (void)wos_frame(s->os_ptr, now);
        copy_frame(s);
        LCD_InvalidateRect(0, 0, 0, 239, 319);
        return result;
    }
}

int wos_entry_lcd_gate(int a1, int a2, int a3, int a4, int a5, int a6) {
    /* Pure pass-through, exactly like the bisect image that kept running.
     * Every image that did anything here after takeover (drop: 6666bf89,
     * copy into the buffer: 5e6a0f66, dc815343) reset at that moment.
     * WeaverOS redraws after each stock update instead (mmi_update). */
    return STOCK_LCD_GATE(a1, a2, a3, a4, a5, a6);
}


#endif /* WOS_DIAG */

// ------------------------------------------------------------ C runtime stubs

void* malloc(size_t size) {
    return SCI_ALLOC_APP(size, WEAVER_ALLOC_POOL, "rust_alloc", 1);
}

void free(void* ptr) {
    if (ptr) {
        SCI_FREE(ptr, "rust_free", 1);
    }
}

void* calloc(size_t nmemb, size_t size) {
    size_t total = nmemb * size;
    void* ptr = malloc(total);
    if (ptr) {
        uint8_t* p = (uint8_t*)ptr;
        for (size_t i = 0; i < total; i++) p[i] = 0;
    }
    return ptr;
}

int memcmp(const void *s1, const void *s2, size_t n) {
    const unsigned char *p1 = (const unsigned char *)s1;
    const unsigned char *p2 = (const unsigned char *)s2;
    while (n--) {
        if (*p1 != *p2) {
            return (int)*p1 - (int)*p2;
        }
        p1++;
        p2++;
    }
    return 0;
}

size_t strlen(const char* s) {
    size_t len = 0;
    if (s) {
        while (*s++) len++;
    }
    return len;
}

#ifndef WOS_DIAG
size_t* wos_text_size_slot(void) {
    /* Rust only runs after the state block exists (hook step 1). The
     * fallback is a harmless writable word (top-left pixels of the LCD
     * buffer) so a stray early call can never fault or allocate. */
    WeaverState* s = get_state();
    if (s) return &s->text_size;
    return (size_t*)LCD_GetMainBuffer();
}
#endif

void wos_c_log(const uint8_t* p, size_t n) {
    (void)p;
    (void)n;
}
