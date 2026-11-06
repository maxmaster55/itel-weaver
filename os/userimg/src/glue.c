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

static WeaverState* init_state(void) {
    uint32_t* cur_thread = app_thread();
    if (!cur_thread) return NULL;

    WeaverState* s = (WeaverState*)SCI_ALLOC_APP(sizeof(WeaverState), WEAVER_ALLOC_POOL, "weaveros", 1);
    if (!s) return NULL;

    uint8_t* p = (uint8_t*)s;
    for (size_t i = 0; i < sizeof(WeaverState); i++) p[i] = 0;

    s->magic = WEAVER_MAGIC;
    s->active = 1; // WeaverOS active on boot
    s->text_size = 0;

    cur_thread[25] = (uint32_t)s;

    uint32_t now = SCI_GetTickCount();
    s->os_ptr = wos_init(now);
    if (!s->os_ptr) {
        s->active = 0;
        return s;
    }
    s->last_frame_time = now;

    return s;
}

#ifndef WOS_DIAG /* the bisect image (diag.c) supplies its own hooks */
// ------------------------------------------------------------ hooks

/* Device result (bisect image e53b911): every WeaverOS step works once the
 * stock system has finished booting, while images that started WeaverOS at
 * the first hook call (during the power-on logo) reset in a loop. So stock
 * boots untouched and WeaverOS takes over after TAKEOVER_MS. */
#define TAKEOVER_MS 30000u
static inline int booting(void) { return SCI_GetTickCount() < TAKEOVER_MS; }

void* wos_entry_ext_signal(void** sig_ptr_ptr) {
    if (booting()) return STOCK_EXT_DISPATCH(sig_ptr_ptr);
    WeaverState* s = get_state();
    if (!s) {
        s = init_state();
    }
    if (!s || !s->active || s->panic_tripped) {
        return STOCK_EXT_DISPATCH(sig_ptr_ptr);
    }

    if (!sig_ptr_ptr || !*sig_ptr_ptr) {
        return STOCK_EXT_DISPATCH(sig_ptr_ptr);
    }

    uint8_t* sig = (uint8_t*)(*sig_ptr_ptr);
    uint16_t code = *(uint16_t*)(sig + 0);
    uint32_t sender = *(uint32_t*)(sig + 12);
    uint32_t now = SCI_GetTickCount();

    // Telephony call signals (41311..=41317)
    if (code >= 41311 && code <= 41317) {
        if (code == 41317) {
            // Signal 41317: APP_MN_SETUP_IND (Incoming call)
            // Extract caller ID and notify WeaverOS.
            int handled = wos_incoming_call(s->os_ptr, sig);
            if (!handled) {
                // If not handled by WeaverOS (e.g. minimal test signal < 38 bytes),
                // fall back to stock MMI as safety net
                s->active = 0;
            }
        } else {
            wos_call_signal(s->os_ptr, code, sig);
        }
        return STOCK_EXT_DISPATCH(sig_ptr_ptr);
    }

    // Keypad event from sender 2 (T_KPDSVR)
    // 0x201 = KPD_DOWN, 0x202 = KPD_UP
    if (sender == 2 && (code == 0x201 || code == 0x202)) {
        uint32_t key_code = *(uint32_t*)(sig + 16);

        // Escape combo: * (0x2a) + # (0x23) held for 3 seconds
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
                // Escape triggered!
                s->active = 0;
                s->star_down_time = 0;
                s->hash_down_time = 0;
                return STOCK_EXT_DISPATCH(sig_ptr_ptr);
            }
        }

        // Pass key to WeaverOS shell
        if (code == 0x201) {
            wos_key(s->os_ptr, key_code, now);
        } else {
            wos_key_up(s->os_ptr, key_code);
        }

        // Swallow key so stock MMI does not process it
        return NULL;
    }

    // Pass all other signals to stock external dispatch
    return STOCK_EXT_DISPATCH(sig_ptr_ptr);
}

int wos_entry_mmi_update(int arg) {
    /* Stock keeps its own update (its windows, timers and state stay
     * consistent); it draws into the shared buffer, which our frame then
     * overwrites. Its flushes are dropped by lcd_gate while we are active. */
    int result = STOCK_MMI_UPDATE(arg);
    if (booting()) return result;
    WeaverState* s = get_state();
    if (!s) {
        s = init_state();
    }
    if (!s || !s->active || s->panic_tripped) {
        return result;
    }

    uint32_t now = SCI_GetTickCount();
    (void)wos_frame(s->os_ptr, now);

    /* Copy every time: stock may have drawn into the buffer since. */
    {
        s->first_frame_done = 1;
        const uint16_t* src = wos_fb_pixels(s->os_ptr);
        uint16_t* dst = LCD_GetMainBuffer();
        if (src && dst) {
            uint32_t* d32 = (uint32_t*)dst;
            const uint32_t* s32 = (const uint32_t*)src;
            for (int i = 0; i < (240 * 320 * 2) / 4; i++) {
                d32[i] = s32[i];
            }
            LCD_InvalidateRect(0, 0, 0, 239, 319);
        }
    }

    return result;
}

int wos_entry_lcd_gate(int a1, int a2, int a3, int a4, int a5, int a6) {
    if (booting()) return STOCK_LCD_GATE(a1, a2, a3, a4, a5, a6);
    /* Never drop a stock flush: stock may hold a lock or wait for the flush
     * (dropping them reset the phone at takeover, 6666bf89). Instead put
     * the WeaverOS frame in the shared buffer first, so the stock flush
     * shows our picture. */
    WeaverState* s = get_state();
    if (s && s->active && !s->panic_tripped && s->os_ptr) {
        const uint16_t* src = wos_fb_pixels(s->os_ptr);
        uint16_t* dst = LCD_GetMainBuffer();
        if (src && dst) {
            uint32_t* d32 = (uint32_t*)dst;
            const uint32_t* s32 = (const uint32_t*)src;
            for (int i = 0; i < (240 * 320 * 2) / 4; i++) d32[i] = s32[i];
        }
    }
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
    WeaverState* s = get_state();
    if (!s) {
        s = init_state();
    }
    return &s->text_size;
}
#endif

void wos_c_log(const uint8_t* p, size_t n) {
    (void)p;
    (void)n;
}
