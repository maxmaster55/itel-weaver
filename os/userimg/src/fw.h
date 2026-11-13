/* Selects the firmware map: every stock address the hosted build uses.
 *
 * Porting WeaverOS to another MOCOR build or phone means writing one new
 * file in fw/ with the same FW_* names, then building with
 *   HOST_CFLAGS='-DWOS_FW_MAP="fw/<name>.h"'
 * (plus the patch sites in src/re/userimg_patch_plan.py and the blob address
 * in userimg.ld; see docs/25-porting.md). Nothing outside fw/ may hard-code
 * a firmware address. */
#ifndef WOS_FW_H
#define WOS_FW_H

#ifdef WOS_FW_MAP
#include WOS_FW_MAP
#else
#include "fw/it9220-ls2404-20240815.h"
#endif

/* A map that forgets an entry fails the build, never runs with a guess. */
#if !defined(WOS_FW_NAME) || !defined(FW_SCI_ALLOC_APP) || !defined(FW_SCI_FREE) \
 || !defined(FW_SCI_GET_TICK) || !defined(FW_SCI_PERIOD_TIMER) || !defined(FW_SCI_SEND_SIGNAL) \
 || !defined(FW_TX_CURRENT_THREAD) || !defined(FW_TX_THREAD_TAG) || !defined(FW_P_APP_TASK_ID) \
 || !defined(FW_THREAD_PARAM_WORD) || !defined(FW_APP_POOL) || !defined(FW_APP_POOL_BASE) \
 || !defined(FW_APP_POOL_MAGIC) || !defined(FW_RAM_LO) || !defined(FW_RAM_HI) \
 || !defined(FW_LCD_GET_MAIN_BUFFER) || !defined(FW_LCD_RAW_SLOT) || !defined(FW_LCD_INVALIDATE_RECT) \
 || !defined(FW_LCD_W) || !defined(FW_LCD_H) || !defined(FW_ADI_READ) || !defined(FW_ADI_WRITE) \
 || !defined(FW_ADI_BL_REG) || !defined(FW_ADI_BL_BIT) || !defined(FW_ADI_CHGR_STATUS) || !defined(FW_ADI_CHGR_PRESENT) || !defined(FW_BL_SET_BRIGHTNESS) \
 || !defined(FW_STOCK_EXT_DISPATCH) || !defined(FW_STOCK_MMI_UPDATE) || !defined(FW_STOCK_GUILCD_FLUSH) \
 || !defined(FW_STOCK_LAYER_BLEND) \
 || !defined(FW_STOCK_LCD_WAKE) || !defined(FW_STOCK_LCD_KEEP_AWAKE) || !defined(FW_STOCK_LCD_IS_ON) \
 || !defined(FW_MMI_MAKE_CALL) || !defined(FW_MMI_HANG_UP_CALL) || !defined(FW_MMI_ANSWER_CALL) \
 || !defined(FW_PHONE_SIM_OK) || !defined(FW_CC_CALL_STATE) || !defined(FW_CC_SEND_DTMF) || !defined(FW_CC_SWITCH_AUDIO) \
 || !defined(FW_MMI_SET_CALL_VOLUME) || !defined(FW_MMI_ENABLE_MUTE) || !defined(FW_ARMVB_DOWNLINK_MUTE) \
 || !defined(FW_FM_OPEN) || !defined(FW_FM_MANUAL_SEEK) || !defined(FW_FM_PLAY_STOP) || !defined(FW_FM_CLOSE) \
 || !defined(FW_ARMVB_FM_SET_VOLUME) || !defined(FW_ARMVB_FM_SET_MUTE) \
 || !defined(FW_SIG_KEY_DOWN) || !defined(FW_SIG_KEY_UP) || !defined(FW_SIG_SENDER_KEYPAD) \
 || !defined(FW_KEY_STAR) || !defined(FW_KEY_HASH)
#error "firmware map is missing an FW_* entry (see fw/it9220-ls2404-20240815.h)"
#endif

#endif
