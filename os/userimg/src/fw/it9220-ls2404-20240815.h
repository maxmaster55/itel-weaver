/* Firmware map: itel IT9220, UMS9117 MOCOR LS2404, the phone's own build
 * (KernelImg + UserImg from dump/backup-20261106-093440, kernel dated
 * 2024-08-15). Every value here is specific to this exact pair of images.
 * The stock PAC Itel_IT9220_UMS9117_LS2404_EG_20240919 is a DIFFERENT build:
 * its UserImg and parts of its kernel sit at other addresses (docs/history.md).
 *
 * Function addresses carry the Thumb bit. Where each was proven: docs/history.md,
 * docs/modem.md, docs/device.md, docs/history.md and the comments in host.c / glue.c.
 * Included only through fw.h. */
#ifndef WOS_FW_MAP_H
#define WOS_FW_MAP_H

#define WOS_FW_NAME "it9220-ls2404-20240815"

/* ---- KernelImg: OS services ---------------------------------------- */
#define FW_SCI_ALLOC_APP        0x8151e879u /* (size, pool, file, line) */
#define FW_SCI_FREE             0x8151ebe3u /* (ptr, file, line) */
#define FW_SCI_GET_TICK         0x8151e24fu /* ms since boot, wraps */
#define FW_SCI_PERIOD_TIMER     0x8151cfafu /* (name, cb, param, ms, auto) */
/* Timer control (veneers 0x880da380/368/370; stock calls IsActive then
 * Deactive, Change then Active). */
#define FW_SCI_ACTIVE_TIMER     0x8151d34du /* (timer) */
#define FW_SCI_DEACTIVE_TIMER   0x8151d49bu /* (timer) */
#define FW_SCI_IS_TIMER_ACTIVE  0x8151d53fu /* (timer) -> nonzero if running */
/* mainapp.c ESD block 0x81c24320: +3 esd init done, +0x14 ESD_TIMER (2 s
 * period, callback 0x8805f9f8 posts to esd_TASK, which runs the kernel LCD
 * check 0x880d9510 and on failure 0x88b32aa6 repaints). It reaches the panel
 * from its own task, outside every gate. */
#define FW_ESD_TIMER_SLOT       0x81c24334u
#define FW_SCI_SEND_SIGNAL      0x8151ad71u /* (sig, task id) */
#define FW_TX_CURRENT_THREAD    0x81c21f78u /* ThreadX _tx_thread_current_ptr */
#define FW_TX_THREAD_TAG        0x20021201u /* MOCOR header word before TX_THREAD */
#define FW_P_APP_TASK_ID        21u         /* T_P_APP, the MMI task */
#define FW_THREAD_PARAM_WORD    25u         /* TX_THREAD entry parameter (+100) */
#define FW_APP_POOL             0x44444444u /* stock application byte pool */
#define FW_APP_POOL_BASE        0x81c903d4u /* that pool's control block */
#define FW_APP_POOL_MAGIC       0x42595445u /* 'BYTE' at +0, available at +8 */
#define FW_RAM_LO               0x80000000u /* plausible RAM pointer range */
#define FW_RAM_HI               0x84000000u

/* ---- KernelImg: LCD and backlight ---------------------------------- */
#define FW_LCD_GET_MAIN_BUFFER  0x81010609u /* allocates while RAW_SLOT is 0 */
#define FW_LCD_RAW_SLOT         0x81c20038u /* main buffer pointer, 0 until set up */
#define FW_LCD_INVALIDATE_RECT  0x80eaa149u /* (lcd, l, t, r, b) */
#define FW_KERNEL_LAYER_BLEND   0x80fb83cdu /* kernel blend + flush; stock import veneer 0x8838bb94 (5 args) */
#define FW_LCD_W                240
#define FW_LCD_H                320
#define FW_ADI_READ             0x8102f9b9u
#define FW_ADI_WRITE            0x8102f9e3u
#define FW_ADI_BL_REG           0x40608480u /* backlight enable, bit 12 */
#define FW_ADI_BL_BIT           0x1000u
#define FW_ADI_CHGR_STATUS      0x40608e14u /* SC2720 charger status (docs/device.md) */
#define FW_ADI_CHGR_PRESENT     0x8u        /* bit 3: charger / USB cable present */
#define FW_BL_SET_BRIGHTNESS    0x8105ae79u /* (percent) */

/* ---- UserImg: stock MMI the hooks wrap ----------------------------- */
#define FW_STOCK_EXT_DISPATCH   0x88b0a779u /* external-signal dispatch */
#define FW_STOCK_MMI_UPDATE     0x882ce7fbu /* screen update, run first each pass */
#define FW_STOCK_GUILCD_FLUSH   0x882baa15u /* GUILCD core, gated by lcd_gate */
#define FW_STOCK_LAYER_BLEND    0x88af6ba5u /* ui_layer.c blend+flush wrapper (5 args),
                                               gated by layer_gate (docs/history.md) */
#define FW_STOCK_LCD_WAKE       0x88b2f3e9u /* exit sleep + backlight + timer */
#define FW_STOCK_LCD_KEEP_AWAKE 0x88b2f06du /* re-arm the idle timer */
#define FW_STOCK_LCD_IS_ON      0x88b2ee91u /* 1 on/dim, 0 asleep */

/* ---- UserImg: call, audio and FM services (not device-verified) ---- */
#define FW_MMI_MAKE_CALL        0x880e1d25u
#define FW_MMI_HANG_UP_CALL     0x880e5507u
#define FW_MMI_ANSWER_CALL      0x880e6191u
#define FW_MMI_SET_CALL_VOLUME  0x8804bb3fu
/* docs/calls-and-sms.md: read against the stock call app (ccapp.c, context 0x81cec214,
 * 0x370 bytes per call, current call index at +5, state at +0x4b4).
 * MAKE_CALL is (dual_sys, number, len, 0, 0, sim_type, 0, 0) -> 0 sent to
 * the modem, 1 stock showed an error instead (src/re/calls_emu.py);
 * every stock dialer passes dual_sys 2 and sim_type 4 ("pick the SIM"), an
 * explicit SIM is dual_sys = sim_type = 0 or 1 (0x880e7680).
 * HANG_UP_CALL(cause) -> 0 when the release was queued (0x880e184a). */
#define FW_CC_CALL_STATE        0x880e24bbu /* () -> state of the current call: 0 none, 2 outgoing,
                                               3 active, 4 incoming, 5 held, 6 waiting. Leaf, reads only */
#define FW_CC_SEND_DTMF         0x880e4fadu /* (2 = the call's SIM, ascii key, 1 = start and stop) -> 0 ok;
                                               stock's DTMF-string sender 0x880e5a1c calls it this way */
#define FW_CC_SWITCH_AUDIO      0x8804b979u /* (0, device: 0 earpiece, 2 loudspeaker) -> nonzero ok; what
                                               the in-call H-Free softkey does (0x880a6bf0) */
#define FW_CC_STATE_OUTGOING    2u
#define FW_CC_STATE_ACTIVE      3u
#define FW_CC_STATE_INCOMING    4u
#define FW_CC_DEV_EARPIECE      0u
#define FW_CC_DEV_SPEAKER       2u
#define FW_CC_SIM_AUTO          2u          /* dual_sys for "stock picks", with sim_type 4 */
#define FW_CC_SIM_TYPE_AUTO     4u
#define FW_MMI_ENABLE_MUTE      0x8804c055u
#define FW_ARMVB_DOWNLINK_MUTE  0x8867faefu
#define FW_FM_OPEN              0x8838be84u
#define FW_FM_MANUAL_SEEK       0x8838be94u
#define FW_FM_PLAY_STOP         0x8838b6ccu
#define FW_FM_CLOSE             0x8838be8cu
/* docs/modem.md listed 0x8868252e / 0x886820f2 for the two below: those are the
 * trace calls INSIDE the functions, not their entries (checked against the
 * backup with fw_map_check.py, 2026-11-09). Calling them jumped mid-function. */
#define FW_ARMVB_FM_SET_VOLUME  0x88682519u /* takes (r0, r1): prototype unverified */
#define FW_ARMVB_FM_SET_MUTE    0x886820cbu /* (is_mute); string names it */

/* ---- UserImg: stock phone-app state getters (docs/calls-and-sms.md) ---------------
 * The stock status bar (0x882EC5E4) calls the first three. All take
 * dual_sys (0 = SIM1) and only read state the stock phone app keeps. */
#define FW_PHONE_SIGNAL_BARS    0x882ed71bu /* (sim) -> 0..5 */
#define FW_PHONE_PLMN_STATUS    0x883850cdu /* (sim) -> 1,2,3 = in service */
#define FW_PHONE_SIM_STATUS     0x88385729u /* (sim) -> 0 ready, 7 absent, 8 not yet */
#define FW_PHONE_PS_READY       0x88389861u /* (sim) -> 0/1, radio powered */
#define FW_PHONE_SIM_OK         0x883892a5u /* (sim) -> 1 when the SIM can be used: status 0, initialised,
                                               not in flight mode. The stock dialer's own test (docs/calls-and-sms.md) */
#define FW_PHONE_NETWORK_NAME   0x883004fdu /* (sim, {u16 *buf; u16 len} *, 0): UCS2, len in chars */

/* ---- SMS (docs/modem.md, docs/calls-and-sms.md): the path stock ATC +CMGS uses ----------
 * Veneers are ARM (`ldr pc,[pc,#-4]`): call them with bit 0 clear. */
#define FW_SMS_GET_SMSC         0x880d9aa4u /* veneer: (sim, addr180 *out) -> 0 if set */
#define FW_SMS_SEND_PDU         0x8838a9f4u /* veneer: (sim, smsc_enc *, tpdu256 *, more) -> 0 queued */
#define FW_SMS_DECODE           0x88080d15u /* (sim, sig[0x1c], sig+0x18c, sig+0x1b3, out0x130) */
#define FW_BCD_TO_ASCII         0x88b2d441u /* (ton, bcd_len, bcd *, out, cap 0x2a) */

#define FW_SIM_PIN_RESPONSE     0x88604c08u /* veneer: (sim, op 0 verify / 4 unblock, pin_num,
                                               MN_BLOCK *pin, MN_BLOCK *new_or_NULL) */

/* ---- Power, battery, clock (docs/calls-and-sms.md) -------------------------------- */
#define FW_PHONE_PS_OFF         0x88389ab7u /* (sim): MMIAPIPHONE_PoweroffPSorSim */
#define FW_PHONE_SAVE_OFF_TIME  0x88362ca9u /* (): NV "last power-off time" */
#define FW_MMI_PRE_SHUTDOWN     0x88b2ff99u /* (): mmi_default.c, stock runs it first */
#define FW_MMI_PRE_SHUTDOWN2    0x88b2f119u /* (0) */
#define FW_SCI_SLEEP            0x880da418u /* veneer: (ms) */
#define FW_POWER_OFF            0x880d9dc8u /* veneer: noreturn */
#define FW_POWER_RESET          0x8838bac4u /* veneer: noreturn */
#define FW_CHG_MODULE_INFO      0x8838bb44u /* veneer: () -> {u32 state @0; u32 mV @0xc; u32 pct @0x10; ...} */
#define FW_TM_GET_DATE          0x880da1c0u /* veneer: (u8 mday, u8 mon, u16 year, u8 wday, pad[3] *) */
#define FW_TM_GET_TIME          0x880da1b8u /* veneer: (u8 sec, u8 min, u8 hour, pad *) */
#define FW_TM_SET_DATE          0x88604cb8u /* veneer: (date by value: r0, r1) -> 0 ok */
#define FW_TM_SET_TIME          0x88604cc0u /* veneer: (time by value: r0) -> 0 ok */

/* ---- Mobile data and HTTP(S) (docs/connectivity.md, not device-verified) ----------
 * The stock PDP manager and the DAPS HTTP client (http2, does https itself).
 * Templates in this image: the sales client 0x882f0f3e / 0x882f1f6e (PDP,
 * POST) and the TF upgrade client 0x8835fc20 (GET). All run in T_P_APP. */
#define FW_PDP_ACTIVE           0x88aba3c1u /* MMIAPIPDP_Active(info 0x6c *) -> nonzero when started */
#define FW_PDP_DEACTIVE         0x88aba59du /* MMIAPIPDP_Deactive(app_handler) */
#define FW_PDP_LINK_SETTING     0x88393dbdu /* (sim, index) -> link setting or NULL */
#define FW_PDP_LINK_APN_OFF     0xd7u       /* APN string in the link setting */
#define FW_PDP_LINK_APN_SET     0xf6u       /* byte: nonzero when the APN is set */
#define FW_PDP_INFO_SIZE        0x6cu       /* +0 app_handler +4 apn +8 user +0xc pass +0x10 sim
                                               +0x54 = 3 +0x5c callback +0x60 0 (1 = Wi-Fi) +0x64 = 2 */
#define FW_PDP_MSG_ACTIVE_CNF   2u          /* callback msg: +4 net_id, +0xc id, +0x14 result (0 ok) */
#define FW_PDP_MSG_DEACTIVE_CNF 4u
#define FW_PDP_MSG_DEACTIVE_IND 5u
#define FW_HTTP_INIT            0x88123275u /* HTTP_InitRequest(module_id, app_param, init 0x44c *) -> 0 ok */
#define FW_HTTP_GET             0x881232ffu /* HTTP_GetRequest(context, param 0x458 *, app_instance) -> 0 ok */
#define FW_HTTP_POST            0x88123481u /* HTTP_PostRequest(context, param 0x664 *, app_instance) -> 0 ok */
#define FW_HTTP_HEADER_RSP      0x8812397fu /* (context, app_instance, request_id, style 1 = buffer, 0, 0) */
#define FW_HTTP_SSL_CERT_RSP    0x88123bc3u /* (context, app_instance, request_id, trust) */
#define FW_HTTP_CLOSE           0x8812389bu /* HTTP_CloseRequest(context) */
#define FW_HTTP_INIT_SIZE       0x44cu      /* +0x18 net_id */
#define FW_HTTP_GET_SIZE        0x458u      /* +0 uri +4 accept +8 charset +0xc language +0x10 = 2
                                               +0x14 user agent +0x40 = 1 (to buffer) +0x44c byte 1 */
#define FW_HTTP_POST_SIZE       0x664u      /* same header fields; +0x44c content type +0x450 body
                                               +0x454 length +0x458 byte 1 */
/* Signals the HTTP task sends back to the task that called it. Common
 * layout: +0x10 context, +0x14 request_id, +0x18 app_instance. */
#define FW_HTTP_SIG_FIRST       0xad0fu
#define FW_HTTP_SIG_LAST        0xad3fu
#define FW_HTTP_SIG_INIT_CNF    0xad12u     /* +0x10 context +0x14 module_id +0x18 app_param +0x1c result */
#define FW_HTTP_SIG_CLOSE_CNF   0xad13u
#define FW_HTTP_SIG_GET_CNF     0xad15u
#define FW_HTTP_SIG_ERROR_IND   0xad1au     /* +0x1c result */
#define FW_HTTP_SIG_NEED_AUTH   0xad1bu
#define FW_HTTP_SIG_HEADER_IND  0xad1du     /* +0x1c response code */
#define FW_HTTP_SIG_DATA_IND    0xad1fu     /* +0x1c data (inside the signal) +0x20 length */
#define FW_HTTP_SIG_POST_CNF    0xad25u
#define FW_HTTP_SIG_REDIRECT    0xad29u
#define FW_HTTP_SIG_REQUEST_ID  0xad2bu
#define FW_HTTP_SIG_SSL_UNTRUST 0xad2cu

/* ---- PMIC drivers reached over ADI: vibration motor, keypad light ----
 * Hardware registers (SC2720), from the stock kernel's analog_phy.c
 * (0x80f46f50 keypad light, 0x80f46f98 vibrator; docs/device.md). */
#define FW_ANA_KPLED_CTRL       0x40608df8u /* [15:12] current step, bit 11 power down */
#define FW_ANA_KPLED_PD         0x0800u
#define FW_ANA_VIBR_CTRL        0x40608e00u /* [2:0] level, bits 8 and 9 power down */
#define FW_ANA_VIBR_PD          0x0300u
#define FW_ANA_FLASH_CTRL        0x40608df4u /* bit 15 enable, [3:0] current (stock uses 7); docs/device.md */
#define FW_ANA_FLASH_ENABLE      0x8000u

/* ---- Signals and keys ---------------------------------------------- */
#define FW_SIG_KEY_DOWN         0x201u
#define FW_SIG_KEY_UP           0x202u
#define FW_SIG_SENDER_KEYPAD    2u          /* T_KPDSVR */
#define FW_KEY_STAR             0x2au
#define FW_KEY_HASH             0x23u

/* Stock file system (sfs_api.c in the UserImg). Used for the SD card, which
 * stock mounts as E: during its own start-up. Entries marked "stub" are the
 * public b.w wrappers that sit right after each *Internal function.
 * SFS_FIND_DATA_T is 0x22c bytes: attr u16 at +0x14 (0x10 = folder),
 * length u32 at +0x18, name u16[256] at +0x1c (stock: 0x880eda60). */
#define FW_SFS_CREATE_FILE      0x880a28c3u /* stub (name, mode, 0, 0) -> handle, 0 = failed */
#define FW_SFS_CREATE_DIR       0x880a2995u /* (name) -> 0 ok */
#define FW_SFS_DELETE_FILE      0x880a2b01u /* stub (name, 0) -> 0 ok */
#define FW_SFS_DELETE_DIR       0x880a2b05u /* (name) -> 0 ok, folder must be empty */
#define FW_SFS_CLOSE_FILE       0x880a322bu /* stub (handle) */
#define FW_SFS_READ_FILE        0x880a327bu /* (handle, buf, len, *done, 0) -> 0 ok */
#define FW_SFS_WRITE_FILE       0x880a32d1u /* (handle, buf, len, *done, 0) -> 0 ok */
#define FW_SFS_GET_FILE_SIZE    0x880a341du /* stub (handle, *size) -> 0 ok */
#define FW_SFS_FIND_FIRST       0x880a3421u /* (pattern, find_data*) -> handle, 0 = none */
#define FW_SFS_FIND_NEXT        0x880a3721u /* (handle, find_data*) -> 0 ok */
#define FW_SFS_FIND_CLOSE       0x880a375fu /* (handle) */
#define FW_SFS_MODE_READ_EXISTING 0x31u    /* stock 0x8811d68a */
#define FW_SFS_MODE_WRITE_NEW     0x12u
#define FW_SFS_MODE_WRITE_ALWAYS  0x22u

/* Stock audio service (mmisrvaud in the UserImg), docs/history.md. Call on the UI
 * task only. The request block is 0x14 bytes (+0 u16 priority, +0x10 notify
 * fn), the type block 0xe8 bytes (+0 type, +0xca u16 route, +0xcc volume,
 * +0xe0 u16 = 1). Record file type 4: +4 format, +8 source, +0x14 name
 * (UTF-16), +0x18 name length (stock 0x88ad0f84 and 0x88ad12ee). */
#define FW_AUD_REQUEST          0x882df047u /* ("audio service", req*, type*) -> handle, 0 = refused */
#define FW_AUD_FREE             0x882df0f1u /* (handle) */
#define FW_AUD_PLAY             0x88a8eb77u /* (handle, 0) -> 1 started */
#define FW_AUD_STOP             0x88a8ebc9u /* (handle) */
#define FW_AUD_SET_VOLUME       0x88a8ef3du /* (handle, 0..7) */
#define FW_AUD_TONE_REQUEST     0x88a8f219u /* (priority, type, id, ms, hz, 0) -> handle; frees itself at the end */
#define FW_AUD_TONE_STOP        0x88a8f3f1u /* (type): frees the "TONE SRV" handle */
#define FW_AUD_PRI_NORMAL       0x12cu      /* stock tones and TTS */
#define FW_AUD_PRI_RECORD       0x136u      /* stock recorder */
#define FW_AUD_TYPE_TONE_CUSTOM 9u          /* 7 DTMF key, 8 generic tone id, 9 frequency */
#define FW_AUD_TYPE_RECORD_FILE 4u
#define FW_AUD_REC_FMT_AMR      1u          /* 0 ADPCM .wav, 1 .amr, 2 .mp3 (stock 0x88ad0d42) */
#define FW_AUD_REC_ROUTE        0x1au       /* stock recorder, source 0 = microphone */
#define FW_AUD_REC_VOLUME       9u

#endif
