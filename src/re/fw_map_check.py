#!/usr/bin/env python3
"""Check a WeaverOS firmware map (os/userimg/src/fw/*.h). Never touches the phone.

    python3 src/re/fw_map_check.py [MAP.h] [--userimg USER.bin] [--kernel KERNEL.bin]

1. Every FW_* name that fw.h requires is defined in the map.
2. Addresses that the patch plan (src/re/userimg_patch_plan.py) also names
   agree with the map: the hook targets and the kernel functions WeaverOS calls.
3. With --userimg / --kernel (images with their DHTB header, as dumped from the
   phone): every function address in the map lands on a Thumb function entry
   (a PUSH with LR; a leaf function can legitimately fail, so check any
   reported address by hand). A map written for another build fails this check, which is
   the point: run it before building an image for a new phone or firmware.
"""
import argparse
import os
import re
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
SRC = os.path.join(ROOT, "os", "userimg", "src")
DEFAULT_MAP = os.path.join(SRC, "fw", "it9220-ls2404-20240815.h")
USER_BASE = 0x88000000
KERNEL_BASE = 0x80E65E00

# Function entries (Thumb bit set) and where they live.
FUNCS = {
    "FW_SCI_ALLOC_APP": "k", "FW_SCI_FREE": "k", "FW_SCI_GET_TICK": "k",
    "FW_SCI_PERIOD_TIMER": "k", "FW_SCI_SEND_SIGNAL": "k",
    "FW_SCI_ACTIVE_TIMER": "k", "FW_SCI_DEACTIVE_TIMER": "k", "FW_SCI_IS_TIMER_ACTIVE": "k",
    "FW_LCD_GET_MAIN_BUFFER": "k", "FW_LCD_INVALIDATE_RECT": "k",
    "FW_KERNEL_LAYER_BLEND": "k", "FW_ADI_READ": "k", "FW_ADI_WRITE": "k", "FW_BL_SET_BRIGHTNESS": "k",
    "FW_STOCK_EXT_DISPATCH": "u", "FW_STOCK_MMI_UPDATE": "u",
    "FW_STOCK_GUILCD_FLUSH": "u", "FW_STOCK_LAYER_BLEND": "u", "FW_STOCK_LCD_WAKE": "u",
    "FW_STOCK_LCD_KEEP_AWAKE": "u", "FW_STOCK_LCD_IS_ON": "u",
    "FW_MMI_MAKE_CALL": "u", "FW_MMI_HANG_UP_CALL": "u", "FW_MMI_ANSWER_CALL": "u",
    "FW_MMI_SET_CALL_VOLUME": "u", "FW_MMI_ENABLE_MUTE": "u",
    "FW_CC_CALL_STATE": "u", "FW_CC_SEND_DTMF": "u", "FW_CC_SWITCH_AUDIO": "u",
    "FW_ARMVB_DOWNLINK_MUTE": "u", "FW_ARMVB_FM_SET_VOLUME": "u",
    "FW_ARMVB_FM_SET_MUTE": "u",
    "FW_PHONE_SIGNAL_BARS": "u", "FW_PHONE_PLMN_STATUS": "u", "FW_PHONE_SIM_STATUS": "u",
    "FW_PHONE_PS_READY": "u", "FW_PHONE_SIM_OK": "u", "FW_PHONE_NETWORK_NAME": "u",
    "FW_SMS_DECODE": "u", "FW_BCD_TO_ASCII": "u",
    "FW_PHONE_PS_OFF": "u", "FW_PHONE_SAVE_OFF_TIME": "u", "FW_MMI_PRE_SHUTDOWN": "u",
    "FW_MMI_PRE_SHUTDOWN2": "u",
    "FW_PDP_ACTIVE": "u", "FW_PDP_DEACTIVE": "u", "FW_PDP_LINK_SETTING": "u",
    "FW_HTTP_INIT": "u", "FW_HTTP_GET": "u", "FW_HTTP_POST": "u", "FW_HTTP_HEADER_RSP": "u",
    "FW_HTTP_SSL_CERT_RSP": "u", "FW_HTTP_CLOSE": "u",
    "FW_SFS_CREATE_FILE": "u", "FW_SFS_CREATE_DIR": "u", "FW_SFS_DELETE_FILE": "u",
    "FW_SFS_DELETE_DIR": "u", "FW_SFS_CLOSE_FILE": "u", "FW_SFS_READ_FILE": "u",
    "FW_SFS_WRITE_FILE": "u", "FW_SFS_GET_FILE_SIZE": "u", "FW_SFS_FIND_FIRST": "u",
    "FW_SFS_FIND_NEXT": "u", "FW_SFS_FIND_CLOSE": "u",
    "FW_AUD_REQUEST": "u", "FW_AUD_FREE": "u", "FW_AUD_PLAY": "u", "FW_AUD_STOP": "u",
    "FW_AUD_SET_VOLUME": "u", "FW_AUD_TONE_REQUEST": "u", "FW_AUD_TONE_STOP": "u",
}
# Entries checked by hand that legitimately start without PUSH {lr}:
# leaf functions or wrappers that tail-call. Only add one after reading its
# disassembly in that build.
HAND_CHECKED = {
    "FW_STOCK_LCD_IS_ON",   # leaf: ldr r0, =state; ldr r0, [r0, #0x24]; ... (device-proven)
    "FW_MMI_HANG_UP_CALL",  # mov r2, r0; ... tail-calls 0x880e184a (docs/calls-and-sms.md)
    "FW_CC_CALL_STATE",     # leaf: ldr r1, =ctx; ldrb r0, [r1, #5]; cmp r0, #7; ... (docs/calls-and-sms.md)
    # sfs_api.c public stubs: a single b.w to the file-task wrapper (docs/history.md)
    "FW_SFS_CREATE_FILE", "FW_SFS_DELETE_FILE", "FW_SFS_CLOSE_FILE", "FW_SFS_GET_FILE_SIZE",
}
# FM_* entries are ARM import veneers (ldr pc, [pc, #-4]), not Thumb functions.
VENEERS = ["FW_FM_OPEN", "FW_FM_MANUAL_SEEK", "FW_FM_PLAY_STOP", "FW_FM_CLOSE",
           "FW_SMS_GET_SMSC", "FW_SMS_SEND_PDU", "FW_SIM_PIN_RESPONSE", "FW_SCI_SLEEP", "FW_POWER_OFF", "FW_POWER_RESET",
           "FW_CHG_MODULE_INFO", "FW_TM_GET_DATE", "FW_TM_GET_TIME", "FW_TM_SET_DATE", "FW_TM_SET_TIME"]


def parse_header(path):
    vals = {}
    for m in re.finditer(r"^#define\s+(FW_\w+)\s+(0x[0-9a-fA-F]+|\d+)u?\b", open(path).read(), re.M):
        vals[m.group(1)] = int(m.group(2), 0)
    return vals


def required_names():
    text = open(os.path.join(SRC, "fw.h")).read()
    return sorted(set(re.findall(r"!defined\((FW_\w+)\)", text)))


def is_thumb_entry(img, base, addr):
    off = (addr & ~1) - base
    if off < 0 or off + 4 > len(img):
        return False
    h1, h2 = struct.unpack_from("<HH", img, off)
    if (h1 & 0xFF00) == 0xB500:            # push {..., lr}
        return True
    if (h1 & 0xFF00) == 0xB400 and off + 6 <= len(img):   # push {r0-r3} (varargs spill), then
        h1, h2 = struct.unpack_from("<HH", img, off + 2)  # the real prologue
        return (h1 & 0xFF00) == 0xB500 or (h1 == 0xE92D and bool(h2 & 0x4000))
    if h1 == 0xE92D and (h2 & 0x4000):     # push.w {..., lr}
        return True
    if (h1 & 0xF800) == 0x2800 and (h2 & 0xFF00) == 0xB500:  # cmp rN, #imm; push {..., lr}
        return True                        # (stock's dual_sys range check comes first)
    if (h1 & 0xF800) == 0x4800 and off + 6 <= len(img):  # ldr rN,[pc]; adr rM; push {..., lr}
        h2b, h3 = struct.unpack_from("<HH", img, off + 2)  # (a trace call's arguments first)
        return (h2b & 0xF800) == 0xA000 and (h3 & 0xFF00) == 0xB500
    return False


def is_veneer(img, base, addr):
    off = addr - base
    return 0 <= off and off + 8 <= len(img) and struct.unpack_from("<I", img, off)[0] == 0xE51FF004


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("map", nargs="?", default=DEFAULT_MAP)
    ap.add_argument("--userimg")
    ap.add_argument("--kernel")
    a = ap.parse_args()
    fw = parse_header(a.map)
    bad = 0

    for name in required_names():
        if name not in fw:
            print(f"MISSING {name}")
            bad += 1

    sys.path.insert(0, HERE)
    import userimg_patch_plan as plan  # constants only; main() is not run
    hooks = {n: t for n, t, _ in plan.ENTRIES}
    pairs = [("FW_STOCK_EXT_DISPATCH", hooks["ext_signal"] | 1),
             ("FW_STOCK_MMI_UPDATE", hooks["mmi_update"] | 1),
             ("FW_STOCK_GUILCD_FLUSH", hooks["lcd_gate"] | 1),
             ("FW_STOCK_LAYER_BLEND", hooks["layer_gate"] | 1)]
    kernel = {k.split("(")[0].split(" ")[0]: v[0] for k, v in plan.KERNEL.items()}
    for fw_name, plan_name in [("FW_SCI_ALLOC_APP", "SCI_ALLOC_APP"), ("FW_SCI_FREE", "SCI_FREE"),
                               ("FW_SCI_SEND_SIGNAL", "SCI_SendSignal"),
                               ("FW_SCI_PERIOD_TIMER", "SCI_CreatePeriodTimer"),
                               ("FW_SCI_ACTIVE_TIMER", "SCI_ActiveTimer"),
                               ("FW_SCI_DEACTIVE_TIMER", "SCI_DeactiveTimer"),
                               ("FW_SCI_IS_TIMER_ACTIVE", "SCI_IsTimerActive"),
                               ("FW_SCI_GET_TICK", "SCI_GetTickCount"),
                               ("FW_LCD_INVALIDATE_RECT", "LCD_InvalidateRect")]:
        if plan_name in kernel:
            pairs.append((fw_name, kernel[plan_name]))
    for fw_name, want in pairs:
        if fw.get(fw_name) != want:
            print(f"MISMATCH {fw_name}: map {fw.get(fw_name, 0):#x}, patch plan {want:#x}")
            bad += 1

    images = {}
    if a.userimg:
        images["u"] = (open(a.userimg, "rb").read(), USER_BASE)
    if a.kernel:
        images["k"] = (open(a.kernel, "rb").read(), KERNEL_BASE)
    for name, where in FUNCS.items():
        if where in images and name in fw and name not in HAND_CHECKED:
            img, base = images[where]
            if not is_thumb_entry(img, base, fw[name]):
                # A leaf function may start without PUSH {lr}: disassemble it
                # by hand before trusting or rejecting the address.
                print(f"NO PUSH-LR ENTRY {name} {fw[name]:#x}")
                bad += 1
    if "u" in images:
        img, base = images["u"]
        for name in VENEERS:
            if name in fw and not is_veneer(img, base, fw[name]):
                print(f"NOT A VENEER {name} {fw[name]:#x}")
                bad += 1

    checked = ", ".join(n for n, k in (("userimg", "u"), ("kernel", "k")) if k in images) or "no images"
    print(f"{os.path.basename(a.map)}: {len(fw)} entries, {bad} problem(s) ({checked})")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
