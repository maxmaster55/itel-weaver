#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include "fw.h"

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
extern void* wos_init(uint32_t now, uint16_t* fb);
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
/* Prototypes read from the stock code and run under src/re/calls_emu.py
 * (docs/calls-and-sms.md). MakeCall returns 0 when it sent the call to the modem and 1
 * when it showed an error instead; the sixth argument is the SIM choice
 * (0, 1, or 4 = stock picks), not an account. */
typedef uint32_t (*mmiapicc_make_call_fn)(uint32_t dual_sys, const uint8_t* number_str, uint32_t number_len,
                                          uint32_t call_type, uint32_t call_origin, uint32_t sim_type,
                                          uint32_t flag1, uint32_t flag2);
#define MMIAPICC_MakeCall ((mmiapicc_make_call_fn)FW_MMI_MAKE_CALL)

typedef int (*mmiapicc_hangup_call_fn)(uint32_t cause);
#define MMIAPICC_HangUpCall ((mmiapicc_hangup_call_fn)FW_MMI_HANG_UP_CALL)

typedef uint32_t (*mmicc_answer_call_fn)(void); /* 1 = handled, 0 = no call to answer */
#define MMICC_AnswerCall ((mmicc_answer_call_fn)FW_MMI_ANSWER_CALL)

// 2. Audio & Volume Control
typedef void (*mmiapicc_set_call_volume_fn)(uint32_t volume);
#define MMIAPICC_SetCallVolume ((mmiapicc_set_call_volume_fn)FW_MMI_SET_CALL_VOLUME)

typedef int (*mmicc_enable_mute_fn)(int is_mute);
#define MMICC_EnableMute ((mmicc_enable_mute_fn)FW_MMI_ENABLE_MUTE)

typedef int (*armvb_set_downlink_mute_fn)(int is_mute);
#define ARMVB_SetDownlinkMute ((armvb_set_downlink_mute_fn)FW_ARMVB_DOWNLINK_MUTE)

// 3. FM Radio (UserImg ARM veneers -> Kernel drivers)
typedef int (*fm_open_fn)(void);
#define FM_Open ((fm_open_fn)FW_FM_OPEN)

typedef int (*fm_manual_seek_fn)(uint32_t freq_100khz, uint32_t arg2, uint32_t arg3, uint32_t arg4);
#define FM_ManualSeek ((fm_manual_seek_fn)FW_FM_MANUAL_SEEK)

typedef int (*fm_play_stop_fn)(void);
#define FM_PlayStop ((fm_play_stop_fn)FW_FM_PLAY_STOP)

typedef int (*fm_close_fn)(void);
#define FM_Close ((fm_close_fn)FW_FM_CLOSE)

typedef int (*armvb_fm_set_volume_fn)(uint32_t volume);
/* ARMVB_FM_SetVolume (FW_ARMVB_FM_SET_VOLUME) is not called: see wos_fm_set_volume. */

typedef int (*armvb_fm_set_mute_fn)(int is_mute);
#define ARMVB_FM_SetMute ((armvb_fm_set_mute_fn)FW_ARMVB_FM_SET_MUTE)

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

/* Radio status from the stock phone app (fw map, docs/calls-and-sms.md). out[0] bars 0..5,
 * out[1] plmn_status, out[2] sim_status, out[3] radio powered. */
void wos_phone_status(uint32_t sim, uint32_t *out) {
    if (!out || sim > 1u) return;
    out[0] = ((uint32_t (*)(uint32_t))FW_PHONE_SIGNAL_BARS)(sim) & 0xffu;
    out[1] = ((uint32_t (*)(uint32_t))FW_PHONE_PLMN_STATUS)(sim);
    out[2] = ((uint32_t (*)(uint32_t))FW_PHONE_SIM_STATUS)(sim);
    out[3] = ((uint32_t (*)(uint32_t))FW_PHONE_PS_READY)(sim) & 0xffu;
}

/* 1 when stock would dial on this SIM: present, read, not in flight mode. */
int wos_phone_sim_ok(uint32_t sim) {
    return sim <= 1u && ((uint32_t (*)(uint32_t))FW_PHONE_SIM_OK)(sim) != 0;
}

/* Operator name as UCS2 into buf (cap chars, cap >= 64). Returns its length
 * in chars. The stock caller (0x88369640) hands a zeroed 0x7C-byte buffer;
 * ours is cap chars and the reported length is clamped to it. */
/* Send one SMS-SUBMIT TPDU (len <= 251 bytes) the way stock ATC +CMGS does
 * (0x884520e0 -> 0x88452314): the SIM's cached SMSC re-encoded as
 * {u16 len; toa; bcd...}, the TPDU in a zeroed 256-byte {u16 len; bytes}
 * (the kernel reads all 254), and 0 for the "more messages" flag.
 * Returns 0 when queued; the network result comes as APP_MN_SEND_SMS_CNF. */
int wos_sms_send_pdu(uint32_t sim, const uint8_t *tpdu, uint32_t len) {
    uint32_t smsc_w[46];               /* 184 bytes, word aligned */
    uint32_t enc_w[8];
    uint32_t tp_w[64];
    uint8_t *smsc = (uint8_t *)smsc_w, *enc = (uint8_t *)enc_w, *tp = (uint8_t *)tp_w;
    if (!tpdu || len == 0 || len > 251u || sim > 1u) return -1;
    for (int i = 0; i < 46; i++) smsc_w[i] = 0;
    for (int i = 0; i < 8; i++) enc_w[i] = 0;
    for (int i = 0; i < 64; i++) tp_w[i] = 0;
    if (((uint32_t (*)(uint32_t, uint8_t *))FW_SMS_GET_SMSC)(sim, smsc) != 0) return -2; /* no SMSC */
    uint32_t type = smsc_w[0], plan = smsc_w[1];
    uint32_t bcd = (uint32_t)smsc[8] | (uint32_t)smsc[9] << 8;
    if (bcd == 0) return -2;
    if (bcd > 10u) bcd = 10u;
    enc[0] = (uint8_t)(bcd + 1u);
    enc[1] = 0;
    enc[2] = (uint8_t)(0x80u | (type & 7u) << 4 | (plan & 15u));
    for (uint32_t i = 0; i < bcd; i++) enc[3 + i] = smsc[16 + i];
    tp[0] = (uint8_t)len;
    tp[1] = 0;
    for (uint32_t i = 0; i < len; i++) tp[2 + i] = tpdu[i];
    return (int)((uint32_t (*)(uint32_t, uint8_t *, uint8_t *, uint32_t))FW_SMS_SEND_PDU)(sim, enc, tp, 0);
}

/* APP_MN_SMS_IND (0xa1c8): sender as ASCII, the user data decoded by the
 * stock wrapper (unpacked: GSM default bytes, raw 8-bit, or UCS2 BE), the
 * alphabet (sig+0x1a0: 0 GSM, 1 8-bit, 2 UCS2) and the 7 SCTS bytes (yy mm dd
 * hh mi ss tz, decimal). Stock has already stored the message and keeps
 * handling it after us. Returns the user-data length, or -1. */
int wos_sms_decode(const uint8_t *sig, char *from, uint32_t from_cap,
                   uint8_t *text, uint32_t text_cap, uint32_t *alphabet, uint8_t *scts) {
    if (!sig || !from || from_cap < 48u || !text || !alphabet || !scts) return -1;
    if (*(const uint16_t *)(sig + 2) < 0x344u) return -1;
    uint32_t sim = *(const uint32_t *)(sig + 0x340);
    if (sim > 1u) return -1;
    for (uint32_t i = 0; i < from_cap; i++) from[i] = 0;
    uint32_t ton = *(const uint32_t *)(sig + 0xd4);
    uint32_t bcd = *(const uint16_t *)(sig + 0xdc);
    if (bcd > 20u) bcd = 20u;
    ((void (*)(uint32_t, uint32_t, const uint8_t *, char *, uint32_t))FW_BCD_TO_ASCII)(ton, bcd, sig + 0xe4, from, 0x2a);
    from[from_cap - 1] = 0;
    uint32_t out_w[96];                /* 0x180 bytes; stock zeroes 0x130 */
    uint8_t *out = (uint8_t *)out_w;
    for (int i = 0; i < 96; i++) out_w[i] = 0;
    ((void (*)(uint32_t, uint32_t, const uint8_t *, const uint8_t *, uint8_t *))FW_SMS_DECODE)(
        sim, sig[0x1c], sig + 0x18c, sig + 0x1b3, out);
    uint32_t n = out[0x8d];
    if (n > sizeof out_w - 0x8eu) n = sizeof out_w - 0x8eu;
    if (n > text_cap) n = text_cap;
    for (uint32_t i = 0; i < n; i++) text[i] = out[0x8e + i];
    *alphabet = *(const uint32_t *)(sig + 0x1a0);
    for (int i = 0; i < 7; i++) scts[i] = sig[0x1ac + i];
    return (int)n;
}

/* Answer the SIM's PIN request (APP_MN 0xa10d) the way stock's PIN window
 * does (0x88aafe32 -> 0x88aafe7c): MN_BLOCK = {u16 len; 100 ASCII digits}.
 * op 0 = verify (assumed: stock uses 1 = change, 4 = unblock with PUK +
 * new PIN). The answer arrives as 0xa111, then 0xa10e (SIM ready) or a new
 * 0xa10d when the code was wrong. */
typedef struct { uint16_t len; uint8_t d[100]; uint16_t pad; } wos_mn_block_t;
static void mn_block(wos_mn_block_t *b, const uint8_t *s, uint32_t n) {
    uint8_t *p = (uint8_t *)b;
    for (uint32_t i = 0; i < sizeof *b; i++) p[i] = 0;
    if (n > 16u) n = 16u;
    for (uint32_t i = 0; i < n; i++) b->d[i] = s[i];
    b->len = (uint16_t)n;
}
int wos_sim_pin(uint32_t sim, uint32_t op, uint32_t pin_num,
                const uint8_t *pin, uint32_t n, const uint8_t *new_pin, uint32_t n2) {
    wos_mn_block_t a, b;
    if (!pin || !n || sim > 1u) return -1;
    mn_block(&a, pin, n);
    if (new_pin) mn_block(&b, new_pin, n2);
    return (int)((uint32_t (*)(uint32_t, uint32_t, uint32_t, wos_mn_block_t *, wos_mn_block_t *))
                 FW_SIM_PIN_RESPONSE)(sim, op, pin_num, &a, new_pin ? &b : NULL);
}

/* Power off (restart = 0) or restart (1) the way stock's power-off window
 * does it, without the window: radio off for both SIMs, the fixed 2 s stock
 * waits for the network detach, save the power-off time, stock's own
 * pre-shutdown steps, then the kernel call. Does not return on success. */
void wos_power_down(int restart) {
    ((void (*)(uint32_t))FW_PHONE_PS_OFF)(0);
    ((void (*)(uint32_t))FW_PHONE_PS_OFF)(1);
    ((void (*)(uint32_t))FW_SCI_SLEEP)(2000);
    ((void (*)(void))FW_PHONE_SAVE_OFF_TIME)();
    ((void (*)(void))FW_MMI_PRE_SHUTDOWN)();
    ((void (*)(uint32_t))FW_MMI_PRE_SHUTDOWN2)(0);
    if (restart) ((void (*)(void))FW_POWER_RESET)();
    else ((void (*)(void))FW_POWER_OFF)();
}

/* Battery from the stock charge manager: out[0] percent 0..100, out[1]
 * charge state (0 idle, 1..5 charging, 6 stopping), out[2] mV. Returns 0
 * when the manager gave nothing. */
int wos_battery(uint32_t *out) {
    const uint8_t *p = ((const uint8_t *(*)(void))FW_CHG_MODULE_INFO)();
    if (!out || !p || ((uintptr_t)p & 3u)) return 0;
    out[0] = *(const uint32_t *)(p + 0x10);
    out[1] = *(const uint32_t *)(p + 0x00);
    out[2] = *(const uint32_t *)(p + 0x0c);
    return 1;
}

/* Wall clock from the kernel (RTC-backed). out: year, month, day, hour,
 * minute, second. */
void wos_clock_get(uint32_t *out) {
    uint32_t d[2] = { 0, 0 }, t = 0;
    ((void (*)(uint32_t *))FW_TM_GET_DATE)(d);
    ((void (*)(uint32_t *))FW_TM_GET_TIME)(&t);
    out[0] = d[0] >> 16;          /* u16 year */
    out[1] = (d[0] >> 8) & 0xffu; /* mon */
    out[2] = d[0] & 0xffu;        /* mday */
    out[3] = (t >> 16) & 0xffu;   /* hour */
    out[4] = (t >> 8) & 0xffu;    /* min */
    out[5] = t & 0xffu;           /* sec */
}

int wos_clock_set(uint32_t year, uint32_t mon, uint32_t day, uint32_t hour, uint32_t min, uint32_t sec) {
    if (year < 2000u || year > 2099u || mon < 1u || mon > 12u || day < 1u || day > 31u ||
        hour > 23u || min > 59u || sec > 59u) return -1;
    uint32_t d0 = day | mon << 8 | year << 16, d1 = 0;  /* wday 0: the kernel works it out */
    uint32_t t = sec | min << 8 | hour << 16;
    int a = (int)((uint32_t (*)(uint32_t, uint32_t))FW_TM_SET_DATE)(d0, d1);
    int b = (int)((uint32_t (*)(uint32_t))FW_TM_SET_TIME)(t);
    return a || b ? -1 : 0;
}

typedef struct { uint16_t *ptr; uint16_t len; uint16_t pad; } wos_ucs2_t;
uint32_t wos_phone_network_name(uint32_t sim, uint16_t *buf, uint32_t cap) {
    if (!buf || cap < 64u || sim > 1u) return 0;
    for (uint32_t i = 0; i < cap; i++) buf[i] = 0;
    wos_ucs2_t s = { buf, 0x3c, 0 };
    ((void (*)(uint32_t, wos_ucs2_t *, uint32_t))FW_PHONE_NETWORK_NAME)(sim, &s, 0);
    uint32_t n = s.len;
    return n > cap ? cap : n;
}

/* Dial through the stock call app, which then owns the call: audio path,
 * ring-back, the modem requests. sim 0 or 1 dials on that SIM; any other
 * value passes what every stock dialer passes (dual_sys 2, sim_type 4) and
 * stock picks, which is also what an emergency call without a SIM needs.
 * Returns 1 when stock sent the call to the modem, 0 when it refused (its
 * error window is never seen under WeaverOS). A number
 * longer than stock's 40 digits is refused here: stock would cut it and
 * dial the wrong number. */
int wos_mmi_make_call(uint32_t sim, const uint8_t* number_str, uint32_t number_len) {
    if (!number_str || number_len == 0 || number_len > 40u) return 0;
    uint8_t buf[48];
    for (uint32_t i = 0; i < number_len; i++) {
        buf[i] = number_str[i];
    }
    buf[number_len] = '\0';
    uint32_t dual_sys = sim <= 1u ? sim : FW_CC_SIM_AUTO;
    uint32_t sim_type = sim <= 1u ? sim : FW_CC_SIM_TYPE_AUTO;
    return MMIAPICC_MakeCall(dual_sys, buf, number_len, 0, 0, sim_type, 0, 0) == 0;
}

int wos_mmi_hangup_call(uint32_t cause) {
    return MMIAPICC_HangUpCall(cause);
}

int wos_mmi_answer_call(void) {
    return MMICC_AnswerCall() != 0;
}

/* State of stock's current call (FW_CC_STATE_*, 0 = no call). A leaf
 * function that only reads the call app's context. */
uint32_t wos_cc_state(void) {
    return ((uint32_t (*)(void))FW_CC_CALL_STATE)();
}

/* One DTMF key ('0'-'9', '*', '#', 'A'-'D') into the current call: start,
 * then stop, the way stock sends a DTMF string. 0 = sent. */
int wos_cc_send_dtmf(uint32_t key) {
    if (wos_cc_state() != FW_CC_STATE_ACTIVE) return -1;
    return (int)((uint32_t (*)(uint32_t, uint32_t, uint32_t))FW_CC_SEND_DTMF)(2u, key & 0x7fu, 1u);
}

/* Loudspeaker on or off for the current call: what stock's in-call H-Free
 * softkey does without a Bluetooth headset. 1 = switched. */
int wos_cc_set_speaker(int on) {
    if (wos_cc_state() == 0) return 0;
    return ((uint32_t (*)(uint32_t, uint32_t))FW_CC_SWITCH_AUDIO)(
               0u, on ? FW_CC_DEV_SPEAKER : FW_CC_DEV_EARPIECE) != 0;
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
    /* The real entry takes two arguments whose meaning is unverified; report
     * "unavailable" rather than call it with a guessed second argument. */
    (void)volume;
    return -1;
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
#define SCI_ALLOC_APP ((sci_alloc_fn)FW_SCI_ALLOC_APP)
/* 0x33333333 selects a 100 KiB base heap: a single framebuffer is
 * 153600 bytes. Use the stock application allocator, as the LCD does. */
#define WEAVER_ALLOC_POOL FW_APP_POOL

typedef void (*sci_free_fn)(void* ptr, const char* file, uint32_t line);
#define SCI_FREE ((sci_free_fn)FW_SCI_FREE)

// Stock MOCOR timer / tick
typedef uint32_t (*get_tick_fn)(void);
#define SCI_GetTickCount ((get_tick_fn)FW_SCI_GET_TICK)

// Stock UserImg functions to call/fall back to
typedef void* (*stock_ext_dispatch_fn)(void** sig_ptr_ptr);
#define STOCK_EXT_DISPATCH ((stock_ext_dispatch_fn)FW_STOCK_EXT_DISPATCH)

typedef int (*stock_mmi_update_fn)(int arg);
#define STOCK_MMI_UPDATE ((stock_mmi_update_fn)FW_STOCK_MMI_UPDATE)

typedef int (*stock_lcd_gate_fn)(int a1, int a2, int a3, int a4, int a5, int a6);
#define STOCK_LCD_GATE ((stock_lcd_gate_fn)FW_STOCK_GUILCD_FLUSH)

// LCD buffer getter & invalidate
typedef uint16_t* (*lcd_get_buffer_fn)(void);
#define LCD_GetMainBuffer ((lcd_get_buffer_fn)FW_LCD_GET_MAIN_BUFFER)

typedef int (*lcd_invalidate_fn)(int lcd_id, int left, int top, int right, int bottom);
#define LCD_InvalidateRect ((lcd_invalidate_fn)FW_LCD_INVALIDATE_RECT)

static inline uint32_t *app_thread(void) {
    uint32_t *thread = *(uint32_t **)FW_TX_CURRENT_THREAD;
    uintptr_t address = (uintptr_t)thread;
    if (address < FW_RAM_LO + 8u || address > FW_RAM_HI - 0x1000u || (address & 3u))
        return NULL;
    /* MOCOR's header precedes TX_THREAD by eight bytes. LCD wrappers
     * can be reached from other tasks; their entry parameter is not ours. */
    if (thread[-2] != FW_TX_THREAD_TAG || thread[-1] != FW_P_APP_TASK_ID) return NULL;
    return thread;
}

static inline WeaverState* get_state(void) {
    // Current thread is T_P_APP (thread id 21).
    // ThreadX _tx_thread_current_ptr is at 0x81C21F78.
    uint32_t* cur_thread = app_thread();
    if (!cur_thread) return NULL;
    // tx_thread_entry_parameter is at offset 100 (0x64), i.e. cur_thread[25]
    WeaverState* s = (WeaverState*)(cur_thread[FW_THREAD_PARAM_WORD]);
    uintptr_t address = (uintptr_t)s;
    if (address >= FW_RAM_LO && address <= FW_RAM_HI - sizeof(*s)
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
                        if (xx >= 0 && xx < FW_LCD_W && yy >= 0 && yy < FW_LCD_H)
                            px[yy * FW_LCD_W + xx] = color;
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

/* For host.c (own panel path: diag strip, fault screen). */
void wos_draw_text(uint16_t* px, int x, int y, const uint8_t* s, int n, int sc, uint16_t color) {
    if (px && s && n > 0) draw_text(px, x, y, s, n, sc, color);
}

/* Called from the Rust panic handler (lib.rs). Paints the panic text so the
 * owner can read file:line, then holds it on screen. */
__attribute__((weak)) /* host.c overrides: hands the phone back to stock instead of spinning */
void wos_c_fault(const uint8_t* p, size_t n) {
    WeaverState* s = get_state();
    if (s) s->panic_tripped = 1;
    uint16_t* px = LCD_GetMainBuffer();
    if (px) {
        for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) px[i] = 0x0008; /* near-black */
        draw_text(px, 4, 4, (const uint8_t*)"WEAVEROS PANIC", 14, 2, 0xf800);
        if (p && n) draw_text(px, 4, 26, p, (int)n, 2, 0xffff);
        LCD_InvalidateRect(0, 0, 0, FW_LCD_W - 1, FW_LCD_H - 1);
    }
    for (;;) __asm__ __volatile__("" ::: "memory");
}

/* Signal census text for the shell (docs/boot-flash-recovery.md). host.c overrides it; builds
 * without a host have no census. */
__attribute__((weak))
size_t wos_census_text(char* buf, size_t cap) {
    (void)buf; (void)cap;
    return 0;
}

/* Vibration motor and keypad light: the same two PMIC registers the stock
 * analog driver writes (os/phone/haptics.c has the full notes). Stock has
 * already enabled the analog module. level 0 = off. */
int wos_vibrate_set(uint32_t level) {
    uint32_t (*rd)(uint32_t) = (uint32_t (*)(uint32_t))FW_ADI_READ;
    void (*wr)(uint32_t, uint32_t) = (void (*)(uint32_t, uint32_t))FW_ADI_WRITE;
    if (level > 7u) level = 7u;
    if (!level) {
        wr(FW_ANA_VIBR_CTRL, rd(FW_ANA_VIBR_CTRL) | FW_ANA_VIBR_PD);
        return 1;
    }
    wr(FW_ANA_VIBR_CTRL, (rd(FW_ANA_VIBR_CTRL) & ~7u) | level);
    wr(FW_ANA_VIBR_CTRL, rd(FW_ANA_VIBR_CTRL) & ~FW_ANA_VIBR_PD);
    return (rd(FW_ANA_VIBR_CTRL) & (FW_ANA_VIBR_PD | 7u)) == level;
}

int wos_keylight_set(uint32_t level) {
    uint32_t (*rd)(uint32_t) = (uint32_t (*)(uint32_t))FW_ADI_READ;
    void (*wr)(uint32_t, uint32_t) = (void (*)(uint32_t, uint32_t))FW_ADI_WRITE;
    if (level > 15u) level = 15u;
    if (!level) {
        wr(FW_ANA_KPLED_CTRL, rd(FW_ANA_KPLED_CTRL) | FW_ANA_KPLED_PD);
        return 1;
    }
    wr(FW_ANA_KPLED_CTRL, (rd(FW_ANA_KPLED_CTRL) & 0x0fffu) | level << 12);
    wr(FW_ANA_KPLED_CTRL, rd(FW_ANA_KPLED_CTRL) & ~FW_ANA_KPLED_PD);
    return (rd(FW_ANA_KPLED_CTRL) & (0xf000u | FW_ANA_KPLED_PD)) == level << 12;
}

/* SD card through the stock file system (docs/history.md). Paths arrive as
 * NUL-terminated UTF-16 with the stock drive letter ("E:\apps\x.wapp").
 * Every call blocks in the caller (P_APP), the way stock's own apps use it. */
typedef struct {
    uint8_t  dates[0x14];
    uint16_t attr;
    uint16_t pad;
    uint32_t length;
    uint16_t name[256];
    uint8_t  short_name[16];
} WosFindData;
_Static_assert(sizeof(WosFindData) == 0x22c, "SFS_FIND_DATA_T");

typedef uint32_t (*SfsCreate)(const uint16_t *, uint32_t, uint32_t, uint32_t);
typedef uint32_t (*SfsRw)(uint32_t, void *, uint32_t, uint32_t *, void *);

static uint32_t sfs_open(const uint16_t *path, uint32_t mode) {
    return ((SfsCreate)FW_SFS_CREATE_FILE)(path, mode, 0, 0);
}
static void sfs_close(uint32_t h) { ((uint32_t (*)(uint32_t))FW_SFS_CLOSE_FILE)(h); }

typedef void (*WosFsEntry)(void *, const uint16_t *, uint32_t, uint32_t);
/* pattern = folder + "\*". Returns the entry count, or -1 when the folder
 * cannot be opened (no card, no such folder) or is empty. */
int wos_fs_list(const uint16_t *pattern, WosFsEntry cb, void *data) {
    WosFindData fd;
    uint32_t h;
    int count = 0;
    if (!pattern || !cb) return -1;
    for (uint32_t i = 0; i < sizeof fd; i++) ((uint8_t *)&fd)[i] = 0;
    h = ((uint32_t (*)(const uint16_t *, WosFindData *))FW_SFS_FIND_FIRST)(pattern, &fd);
    if (!h) return -1;
    do {
        fd.name[255] = 0;
        cb(data, fd.name, (fd.attr & 0x10u) != 0, fd.length);
        count++;
    } while (count < 4096 && ((uint32_t (*)(uint32_t, WosFindData *))FW_SFS_FIND_NEXT)(h, &fd) == 0);
    ((uint32_t (*)(uint32_t))FW_SFS_FIND_CLOSE)(h);
    return count;
}

int wos_fs_size(const uint16_t *path) {
    uint32_t size = 0, h, r;
    if (!path || !(h = sfs_open(path, FW_SFS_MODE_READ_EXISTING))) return -1;
    r = ((uint32_t (*)(uint32_t, uint32_t *))FW_SFS_GET_FILE_SIZE)(h, &size);
    sfs_close(h);
    return (r == 0 && size <= 0x7fffffffu) ? (int)size : -1;
}

int wos_fs_read(const uint16_t *path, uint8_t *buf, uint32_t cap) {
    uint32_t done = 0, h, r;
    if (!path || (!buf && cap) || cap > 0x7fffffffu) return -1;
    if (!(h = sfs_open(path, FW_SFS_MODE_READ_EXISTING))) return -1;
    r = cap ? ((SfsRw)FW_SFS_READ_FILE)(h, buf, cap, &done, 0) : 0;
    sfs_close(h);
    return (r == 0 && done <= cap) ? (int)done : -1;
}

/* 0 = written, 8 = the name exists and overwrite is off, 1 = failed. */
int wos_fs_write(const uint16_t *path, const uint8_t *data, uint32_t len, uint32_t overwrite) {
    uint32_t done = 0, h, r = 0;
    if (!path || (!data && len)) return 1;
    if (!overwrite && (h = sfs_open(path, FW_SFS_MODE_READ_EXISTING))) {
        sfs_close(h);
        return 8;
    }
    h = sfs_open(path, overwrite ? FW_SFS_MODE_WRITE_ALWAYS : FW_SFS_MODE_WRITE_NEW);
    if (!h) return 1;
    if (len) r = ((SfsRw)FW_SFS_WRITE_FILE)(h, (void *)(uintptr_t)data, len, &done, 0);
    sfs_close(h);
    if (r == 0 && done == len) return 0;
    ((uint32_t (*)(const uint16_t *, void *))FW_SFS_DELETE_FILE)(path, 0); /* no half files */
    return 1;
}

int wos_fs_mkdir(const uint16_t *path) {
    return path && ((uint32_t (*)(const uint16_t *))FW_SFS_CREATE_DIR)(path) == 0 ? 0 : 1;
}

/* A file, or an empty folder. */
int wos_fs_remove(const uint16_t *path) {
    if (!path) return 1;
    if (((uint32_t (*)(const uint16_t *, void *))FW_SFS_DELETE_FILE)(path, 0) == 0) return 0;
    return ((uint32_t (*)(const uint16_t *))FW_SFS_DELETE_DIR)(path) == 0 ? 0 : 1;
}

/* Flashlight: the same PMIC register os/phone/torch.c drives (docs/device.md).
 * Stock has already enabled the LED module and its clock. */
int wos_torch_get(void) {
    uint32_t (*rd)(uint32_t) = (uint32_t (*)(uint32_t))FW_ADI_READ;
    return (rd(FW_ANA_FLASH_CTRL) & FW_ANA_FLASH_ENABLE) != 0;
}

int wos_torch_set(uint32_t on) {
    uint32_t (*rd)(uint32_t) = (uint32_t (*)(uint32_t))FW_ADI_READ;
    void (*wr)(uint32_t, uint32_t) = (void (*)(uint32_t, uint32_t))FW_ADI_WRITE;
    uint32_t v = rd(FW_ANA_FLASH_CTRL);
    wr(FW_ANA_FLASH_CTRL, on ? ((v & ~0x800fu) | FW_ANA_FLASH_ENABLE | 7u) : (v & ~FW_ANA_FLASH_ENABLE));
    return wos_torch_get() == (on != 0);
}

/* Sound and microphone through the stock audio service (docs/history.md). The
 * stock kernel owns the codec and the audio DSP, so WeaverOS asks the same
 * service the stock ringer, TTS and recorder use. UI task only.
 *
 * A tone is one frequency for a time; the service ends and frees it by
 * itself, and a new tone replaces the one playing. */
int wos_tone(uint32_t hz, uint32_t ms, uint32_t volume) {
    if (!hz || !ms) return 0;
    void *h = ((void *(*)(uint32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t))FW_AUD_TONE_REQUEST)(
        FW_AUD_PRI_NORMAL, FW_AUD_TYPE_TONE_CUSTOM, 0, ms, hz, 0);
    if (!h) return 0;
    ((void (*)(void *, uint32_t))FW_AUD_SET_VOLUME)(h, volume > 7u ? 7u : volume);
    return ((int (*)(void *, uint32_t))FW_AUD_PLAY)(h, 0) == 1;
}

void wos_tone_stop(void) {
    ((void (*)(uint32_t))FW_AUD_TONE_STOP)(FW_AUD_TYPE_TONE_CUSTOM);
}

static int rec_notify(void *handle, void *param) {
    (void)handle; (void)param;
    return 1;
}

/* Record the microphone into a new file (AMR). Returns the handle, 0 when
 * the service refused or could not start. Stop with wos_rec_stop: the file
 * is complete only after that. */
uint32_t wos_rec_start(const uint16_t *name, uint32_t chars) {
    volatile uint32_t req[0x14 / 4], ty[0xe8 / 4];
    if (!name || !chars) return 0;
    for (unsigned i = 0; i < sizeof req / 4; i++) req[i] = 0;
    for (unsigned i = 0; i < sizeof ty / 4; i++) ty[i] = 0;
    *(volatile uint16_t *)&req[0] = FW_AUD_PRI_RECORD;
    req[4] = (uint32_t)(uintptr_t)rec_notify;
    ty[0] = FW_AUD_TYPE_RECORD_FILE;
    ty[1] = FW_AUD_REC_FMT_AMR;
    ty[5] = (uint32_t)(uintptr_t)name;
    ty[6] = chars;
    *(volatile uint16_t *)((volatile uint8_t *)ty + 0xca) = FW_AUD_REC_ROUTE;
    ty[0xcc / 4] = FW_AUD_REC_VOLUME;
    *(volatile uint16_t *)((volatile uint8_t *)ty + 0xe0) = 1;
    void *h = ((void *(*)(const char *, void *, void *))FW_AUD_REQUEST)("audio service", (void *)req, (void *)ty);
    if (!h) return 0;
    if (((int (*)(void *, uint32_t))FW_AUD_PLAY)(h, 0) != 1) {
        ((void (*)(void *))FW_AUD_FREE)(h);
        return 0;
    }
    return (uint32_t)(uintptr_t)h;
}

void wos_rec_stop(uint32_t handle) {
    if (!handle) return;
    ((void (*)(void *))FW_AUD_STOP)((void *)(uintptr_t)handle);
    ((void (*)(void *))FW_AUD_FREE)((void *)(uintptr_t)handle);
}

/* Mobile data + HTTP (net.c, hosted build only). Builds without it link
 * these and the shell says "not in this build". */
__attribute__((weak)) uint32_t wos_net_available(void) { return 0; }
__attribute__((weak)) int wos_net_connect(void) { return 2; }
__attribute__((weak)) void wos_net_disconnect(void) {}
__attribute__((weak)) void wos_net_status(uint32_t *out) { if (out) for (int i = 0; i < 5; i++) out[i] = 0; }
__attribute__((weak)) uint32_t wos_net_apn(char *dst, uint32_t cap) { if (dst && cap) dst[0] = 0; return 0; }
__attribute__((weak)) int wos_http_start(const char *url, uint32_t url_len, const char *ctype, uint32_t ctype_len,
                                         const uint8_t *body, uint32_t body_len, uint32_t opt, uint32_t max_body) {
    (void)url; (void)url_len; (void)ctype; (void)ctype_len; (void)body; (void)body_len; (void)opt; (void)max_body;
    return 6;
}
__attribute__((weak)) void wos_http_status(uint32_t *out) { if (out) for (int i = 0; i < 6; i++) out[i] = 0; }
__attribute__((weak)) uint32_t wos_http_take(uint8_t *dst, uint32_t cap) { (void)dst; (void)cap; return 0; }
__attribute__((weak)) void wos_http_cancel(void) {}

#ifndef WOS_DIAG /* the bisect image (diag.c) supplies its own hooks */
// ------------------------------------------------------------ hooks
/*
 * Device history (docs/history.md):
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
/* Seconds to let the kernel, LCD and heap come up; then WeaverOS takes the
 * screen and OWNS it (stock's flushes are dropped in lcd_gate). No long wait. */
#define T_READY 3u

/* Each value is the big full-screen digit = milestone survived.
 * WeaverOS renders straight into the stock LCD buffer (no 150 KB stock-heap
 * allocations, which is what faulted), so wos_init is light. */
enum { ST_STATE = 1, ST_INIT = 2, ST_LIVE = 3 };

static void band(uint16_t* px, int stage) {
    /* Fill the WHOLE screen and draw one big centred digit, so it cannot be
     * missed and stock cannot paint over it. The full-screen fill also tests
     * that the whole LCD buffer is writable (the thing that faulted next):
     *   1 state block ok + full LCD write ok   2 wos_init ok
     * Then the first live frame draws WeaverOS itself. A digit that stays on
     * screen is the last step that survived. */
    for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) px[i] = 0x0008u; /* near-black */
    if (stage >= 0 && stage <= 9)
        put_cell(px, 96, 120, FONT_DIGIT[stage], 16, 0x07e0u);
}

static int live(WeaverState* s) {
    return s && s->active && !s->panic_tripped && s->os_ptr && s->first_frame_done >= ST_LIVE;
}

void* wos_entry_ext_signal(void** sig_ptr_ptr) {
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

/* Early takeover: let stock boot for T_READY seconds, then WeaverOS owns the
 * screen. We still call the stock MMI update (keeps stock's timers and signals
 * alive, so APP_Task keeps calling us and the radio keeps running), but stock's
 * screen flushes are dropped in lcd_gate, so only WeaverOS is visible. Each
 * step is a big full-screen digit; the first live frame is WeaverOS itself. */
int wos_entry_mmi_update(int arg) {
    int result = STOCK_MMI_UPDATE(arg); /* keep stock's machinery alive */
    uint32_t sec = SCI_GetTickCount() / 1000u;
    /* Take over only once STOCK has set up the LCD: it caches the buffer pointer
     * at 0x81c20038. Calling LCD_GetMainBuffer ourselves before stock does would
     * trigger stock's 150 KB allocation early and boot-loop; reading the cached
     * pointer never triggers it. A small T_READY floor avoids the first instant. */
    uint16_t* px = *(uint16_t* volatile*)FW_LCD_RAW_SLOT;
    uintptr_t pa = (uintptr_t)px;
    if (sec < T_READY || pa < FW_RAM_LO || pa >= FW_RAM_HI) return result;

    WeaverState* s = get_state();
    if (!s) {
        /* 1: state block in the P_APP slot, then a full-screen "1" -- which also
         * proves the whole LCD buffer is writable (the next thing that faulted). */
        uint32_t* t = app_thread();
        if (t) {
            WeaverState* n = (WeaverState*)SCI_ALLOC_APP(sizeof(WeaverState), WEAVER_ALLOC_POOL, "weaveros", 1);
            if (n) {
                uint8_t* p = (uint8_t*)n;
                for (size_t i = 0; i < sizeof(WeaverState); i++) p[i] = 0;
                n->magic = WEAVER_MAGIC;
                n->active = 1;
                n->first_frame_done = ST_STATE;
                t[FW_THREAD_PARAM_WORD] = (uint32_t)n;
            }
        }
        band(px, get_state() ? ST_STATE : 0);
        LCD_InvalidateRect(0, 0, 0, FW_LCD_W - 1, FW_LCD_H - 1);
        return result;
    }
    if (!s->active || s->panic_tripped) return result;

    uint32_t now = SCI_GetTickCount();
    switch (s->first_frame_done) {
    case ST_STATE: /* 2: Rust init, rendering into the LCD buffer (no big alloc) */
        if (sec >= T_READY + 1u) {
            s->os_ptr = wos_init(now, px);
            if (!s->os_ptr) { s->active = 0; return result; }
            s->first_frame_done = ST_INIT;
        }
        band(px, s->first_frame_done);
        LCD_InvalidateRect(0, 0, 0, FW_LCD_W - 1, FW_LCD_H - 1);
        return result;
    case ST_INIT: /* hold "2" a moment, then go live */
        if (sec < T_READY + 2u) {
            band(px, ST_INIT);
            LCD_InvalidateRect(0, 0, 0, FW_LCD_W - 1, FW_LCD_H - 1);
            return result;
        }
        s->first_frame_done = ST_LIVE;
        /* fall through to the first live frame */
    default: /* live: WeaverOS renders the whole screen itself */
        for (int i = 0; i < FW_LCD_W * FW_LCD_H; i++) px[i] = 0;
        (void)wos_frame(s->os_ptr, now);
        LCD_InvalidateRect(0, 0, 0, FW_LCD_W - 1, FW_LCD_H - 1);
        return result;
    }
}

int wos_entry_lcd_gate(int a1, int a2, int a3, int a4, int a5, int a6) {
    /* Once WeaverOS owns the screen, drop stock's flushes so stock can never
     * paint over it. WeaverOS flushes with its own LCD_InvalidateRect, not
     * through here, so this only stops the stock UI. */
    WeaverState* s = get_state();
    if (s && s->active && !s->panic_tripped)
        return 0;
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

__attribute__((weak)) /* host.c overrides: lines go to the USB debug ring */
void wos_c_log(const uint8_t* p, size_t n) {
    (void)p;
    (void)n;
}
