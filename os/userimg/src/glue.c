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

// Stock MOCOR kernel allocator
typedef void* (*sci_alloc_fn)(uint32_t size, uint32_t magic, const char* file, uint32_t line);
#define SCI_ALLOC_APP ((sci_alloc_fn)0x8151E879)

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

static inline WeaverState* get_state(void) {
    // Current thread is T_P_APP (thread id 21).
    // ThreadX _tx_thread_current_ptr is at 0x81C21F78.
    uint32_t* cur_thread = *(uint32_t**)0x81C21F78;
    if (!cur_thread) return NULL;
    // tx_thread_entry_parameter is at offset 100 (0x64), i.e. cur_thread[25]
    WeaverState* s = (WeaverState*)(cur_thread[25]);
    if (s && s->magic == WEAVER_MAGIC) {
        return s;
    }
    return NULL;
}

static WeaverState* init_state(void) {
    uint32_t* cur_thread = *(uint32_t**)0x81C21F78;
    if (!cur_thread) return NULL;

    WeaverState* s = (WeaverState*)SCI_ALLOC_APP(sizeof(WeaverState), 0x33333333, "weaveros", 1);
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

// ------------------------------------------------------------ hooks

void* wos_entry_ext_signal(void** sig_ptr_ptr) {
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

    // Incoming call: 41317 (APP_MN_SETUP_IND) or 41311 (APP_MN_CALL_START_IND)
    // Fall back to stock so stock in-call screen answers cleanly.
    if (code == 41317 || code == 41311) {
        s->active = 0;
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
    WeaverState* s = get_state();
    if (!s) {
        s = init_state();
    }
    if (!s || !s->active || s->panic_tripped) {
        return STOCK_MMI_UPDATE(arg);
    }

    uint32_t now = SCI_GetTickCount();
    uint32_t flags = wos_frame(s->os_ptr, now);
    bool changed = (flags & 1) != 0;

    if (!s->first_frame_done || changed) {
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

    return 0;
}

int wos_entry_lcd_gate(int a1, int a2, int a3, int a4, int a5, int a6) {
    WeaverState* s = get_state();
    if (s && s->active && !s->panic_tripped) {
        // Drop stock redraws
        return 0;
    }
    return STOCK_LCD_GATE(a1, a2, a3, a4, a5, a6);
}

// ------------------------------------------------------------ C runtime stubs

void* malloc(size_t size) {
    return SCI_ALLOC_APP(size, 0x33333333, "rust_alloc", 1);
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

size_t* wos_text_size_slot(void) {
    WeaverState* s = get_state();
    if (!s) {
        s = init_state();
    }
    return &s->text_size;
}

void wos_c_log(const uint8_t* p, size_t n) {
    (void)p;
    (void)n;
}
