#!/usr/bin/env python3
"""Write the WeaverOS UserImg patch plan (docs/history.md). Never touches the phone.

Reads only dump/backup-20261106-093440/user.bin (the phone's own UserImg) and
writes, into OUTDIR (default /mnt/data/agent-scratch/weaveros-userimg):

  patch-plan.json      plan in src/re/userimg_image.py format, plus facts
  passthrough.bin      a hook blob whose every entry tail-jumps to the stock
                       function it replaces, so the built image must behave
                       exactly like stock (the first image worth testing)

Every patch site is a Thumb-2 BL. The script decodes each original BL,
checks it still targets the stock function named in SITES, and encodes a
new BL to the matching blob entry. Run:

    python3 src/re/userimg_patch_plan.py [OUTDIR]
    python3 src/re/userimg_image.py build OUTDIR/patch-plan.json OUTDIR/user-weaveros.bin
"""
import hashlib
import json
import os
import struct
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BACKUP = "dump/backup-20261106-093440/user.bin"
BACKUP_SHA256 = "efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf"
LOAD = 0x88000000            # VA of file offset 0 (demand-paged window)
PART_SIZE = 0x1180000        # UserImg partition (phone readback length)
WINDOW_END = 0x89200000      # mmu_vm.c window 0x88000000 + 0x1200000
BLOB_OFF = 0xCDB000          # first 4 KiB page after the stock payload
ENTRY_STRIDE = 0x10

# Blob entries: (name, stock function the entry replaces, Thumb address)
ENTRIES = [
    ("ext_signal", 0x88B0A778, "APP_Task external-signal dispatch (arg r0 = &signal_ptr)"),
    ("mmi_update", 0x882CE7FA, "MMI screen update after every message (no args)"),
    ("lcd_gate",   0x882BAA14, "GUILCD invalidate core (r0..r3 + stack args)"),
    ("layer_gate", 0x88AF6BA4, "ui_layer.c blend+flush wrapper (r0..r3 + 1 stack arg)"),
    ("blend_gate", 0x80FB83CC, "kernel layer blend + LCD flush, behind the stock import veneer (5 args)"),
]

# Import veneers re-pointed to a blob entry: (file offset of the address word
# after `ldr pc, [pc, #-4]`, original bytes, entry name, why). One veneer is
# the single door for every stock caller of that kernel function.
VENEERS = [
    # Device runs 2026-11-10: with only the two BL sites above gated, stock
    # still reached the panel (ui_layer.c 0x88af67ce / 0x88af67f4 / 0x88af6840
    # call the blend directly) and fought WeaverOS's own panel path.
    (0x38BB98, "cd83fb80", "blend_gate", "import veneer 0x8838bb94 of the kernel blend 0x80fb83cd (6 stock callers)"),
]

# Patch sites: (file offset, original bytes, entry name, why)
SITES = [
    (0xA6004E, "aaf093fb", "ext_signal", "APP_Task: BL dispatch of each external signal (keys, MN events, timers)"),
    (0xA5FFFE, "6ef4fcf3", "mmi_update", "APP_Task: BL screen update after an internal MMI message"),
    (0xA60064, "6ef4c9f3", "mmi_update", "APP_Task: BL screen update after an external signal"),
    (0x2BAE1C, "fff7fafd", "lcd_gate", "GUILCD wrapper 0x882bae0e -> core"),
    (0x2BAE30, "fff7f0fd", "lcd_gate", "GUILCD wrapper 0x882bae22 -> core"),
    (0x2BAE86, "fff7c5fd", "lcd_gate", "GUILCD full-screen wrapper 0x882bae4c -> core"),
    (0x2BAE9C, "fff7bafd", "lcd_gate", "GUILCD wrapper 0x882bae8e -> core"),
    # The other route to the panel (docs/history.md): stock widgets (lists, scrolling
    # strings, menu layers) blit through this wrapper -> kernel blend 0x80fb83cd
    # -> LCD_InvalidateRect, bypassing the GUILCD core. Both callers ignore r0.
    (0xAF5228, "01f0bcfc", "layer_gate", "UILAYER blit 0x88af509e -> blend wrapper"),
    (0xAF5B68, "01f01cf8", "layer_gate", "UILAYER blit 0x88af5a2c -> blend wrapper"),
]

# Kernel functions WeaverOS calls directly (Thumb bit set). "veneer" is the
# stock UserImg import that proves the address; None = not imported by stock.
KERNEL = {
    "SCI_ALLOC_APP(size, 0x44444444, file, line)": (0x8151E879, 0x880DA2F8),
    "SCI_FREE(ptr, file, line)": (0x8151EBE3, 0x880DA450),
    "SCI_SendSignal(sig, thread_id)": (0x8151AD71, 0x880DA310),
    "SCI_GetSignal(thread_id)": (0x8151A403, 0x880DA240),
    "SCI_IdentifyThread()": (0x8151C2F3, 0x880DA430),
    "SCI_CreateThread(id, name, entry, argc, argv, stack, stack_size, prio, preempt, qname, queue, qnum, auto)": (0x8151A975, 0x88B49EF4),
    "SCI_CreateTimer(name, fn, param, ms, auto)": (0x8151CE45, 0x880DA0D0),
    "SCI_CreatePeriodTimer(name, fn, param, ms, auto)": (0x8151CFAF, 0x880DA0B8),
    "SCI_ChangeTimer(timer, fn, ms) [name by line order]": (0x8151D123, 0x880DA378),
    "SCI_ActiveTimer(timer) [name by line order]": (0x8151D34D, 0x880DA380),
    "SCI_DeactiveTimer(timer) [name by line order]": (0x8151D49B, 0x880DA368),
    "SCI_IsTimerActive(timer) [name by line order]": (0x8151D53F, 0x880DA370),
    "SCI_GetTickCount() ms [used for APP_INT(ms) timing]": (0x8151E24F, 0x880DA3E8),
    "SCI_GetMutex(mutex, wait)": (0x8151D933, 0x880DA448),
    "SCI_PutMutex(mutex)": (0x8151D9FB, 0x880DA440),
    "LCD_GetInfo(lcd_id, info32) info+24 = buffer": (0x80EA9CBD, 0x8838BE34),
    "LCD_GetInfo locked wrapper (used by GUI)": (0x80F9FB91, 0x8838A86C),
    "LCD_InvalidateRect(lcd_id, l, t, r, b)": (0x80EAA149, None),
    "LCD main buffer getter (153856 B, 256-aligned)": (0x81010609, None),
}

# Stock UserImg functions WeaverOS calls (Thumb).
USER = {
    "GUILCD_InvalidateRect(lcd_id, rect_lo, rect_hi, mode)": 0x882BAE0F,
    "GUILCD full-screen invalidate(lcd_id, mode)": 0x882BAE4D,
    "GUILCD core (bypasses the gate)": 0x882BAA15,
    "MMITHEME_UpdateRect screen update (stock)": 0x882CE7FB,
    "APP_Task external dispatch (stock)": 0x88B0A779,
    "MMK key handler for sender T_KPDSVR": 0x8854BF05,
    "CC_ConnectCallReq (answer, mmicc)": 0x880E1679,
}


def bl_decode(hw, at):
    h1, h2 = struct.unpack("<HH", hw)
    if (h1 & 0xF800) != 0xF000 or (h2 & 0xD000) != 0xD000:
        raise ValueError(f"not a Thumb BL at {at:#x}: {hw.hex()}")
    s = (h1 >> 10) & 1
    i1 = 1 - (((h2 >> 13) & 1) ^ s)
    i2 = 1 - (((h2 >> 11) & 1) ^ s)
    off = (s << 24) | (i1 << 23) | (i2 << 22) | ((h1 & 0x3FF) << 12) | ((h2 & 0x7FF) << 1)
    if s:
        off -= 1 << 25
    return at + 4 + off


def bl_encode(at, target):
    off = target - (at + 4)
    if not -(1 << 24) <= off < (1 << 24) or off & 1:
        raise ValueError(f"BL {at:#x} -> {target:#x} out of range")
    off &= (1 << 25) - 1
    s = (off >> 24) & 1
    i1 = (off >> 23) & 1
    i2 = (off >> 22) & 1
    j1 = (1 - i1) ^ s
    j2 = (1 - i2) ^ s
    h1 = 0xF000 | (s << 10) | ((off >> 12) & 0x3FF)
    h2 = 0xD000 | (j1 << 13) | (j2 << 11) | ((off >> 1) & 0x7FF)
    return struct.pack("<HH", h1, h2)


def passthrough_blob():
    """Each entry: ldr.w pc, [pc, #0] ; .word stock|1 ; padding (bkpt)."""
    out = bytearray()
    for _, stock, _ in ENTRIES:
        e = bytes.fromhex("dff800f0") + struct.pack("<I", stock | 1)
        out += e + b"\x00\xbe" * ((ENTRY_STRIDE - len(e)) // 2)
    return bytes(out)


def main(argv):
    outdir = argv[0] if argv else "/mnt/data/agent-scratch/weaveros-userimg"
    os.makedirs(outdir, exist_ok=True)
    img = open(os.path.join(ROOT, BACKUP), "rb").read()
    if hashlib.sha256(img).hexdigest() != BACKUP_SHA256:
        raise SystemExit("backup sha256 mismatch: not the phone's UserImg")
    size = struct.unpack_from("<I", img, 0x30)[0]
    stock_end = 0x200 + size
    if BLOB_OFF < stock_end or any(b != 0xFF for b in img[stock_end:]):
        raise SystemExit("unexpected stock layout")

    entry_va = {n: LOAD + BLOB_OFF + i * ENTRY_STRIDE for i, (n, _, _) in enumerate(ENTRIES)}
    stock_of = {n: s for n, s, _ in ENTRIES}
    patches = []
    for off, orig, name, why in SITES:
        cur = img[off:off + 4]
        if cur.hex() != orig:
            raise SystemExit(f"{off:#x}: found {cur.hex()}, expected {orig}")
        va = LOAD + off
        if bl_decode(cur, va) != stock_of[name]:
            raise SystemExit(f"{off:#x}: BL target {bl_decode(cur, va):#x} != {stock_of[name]:#x}")
        new = bl_encode(va, entry_va[name])
        assert bl_decode(new, va) == entry_va[name]
        patches.append({"off": hex(off), "orig": orig, "new": new.hex(),
                        "why": f"{why}; BL {stock_of[name]:#x} -> blob {name} {entry_va[name]:#x}"})

    # WOS_NO_BLEND_VENEER=1: diagnostic builds without the veneer patch (the
    # blob entry stays, unused), to tell a fault in it from other changes.
    for off, orig, name, why in ([] if os.environ.get("WOS_NO_BLEND_VENEER") else VENEERS):
        if img[off:off + 4].hex() != orig or img[off - 4:off].hex() != "04f01fe5":
            raise SystemExit(f"{off:#x}: not the expected import veneer")
        if struct.unpack_from("<I", img, off)[0] != (stock_of[name] | 1):
            raise SystemExit(f"{off:#x}: veneer target != {stock_of[name]:#x}")
        patches.append({"off": hex(off), "orig": orig, "new": struct.pack("<I", entry_va[name] | 1).hex(),
                        "why": f"{why}; -> blob {name} {entry_va[name]:#x}"})

    blob = passthrough_blob()
    blob_path = os.path.join(outdir, "passthrough.bin")
    open(blob_path, "wb").write(blob)
    blob_max = PART_SIZE - BLOB_OFF
    plan = {
        "base": BACKUP,
        "base_sha256": BACKUP_SHA256,
        "patches": patches,
        "blobs": [{"off": hex(BLOB_OFF), "file": blob_path, "max": hex(blob_max),
                   "why": "WeaverOS hook blob (pass-through placeholder); RO code+rodata only, "
                          f"VA {LOAD + BLOB_OFF:#x}..{LOAD + PART_SIZE:#x}, demand-paged"}],
        "grow_size_to_cover_blobs": True,
        "facts": {
            "partition_size": hex(PART_SIZE),
            "stock_payload": f"file 0x200..{stock_end:#x}, VA 0x88000200..{LOAD + stock_end:#x}",
            "dhtb_fields": "magic 'DHTB' @0, version 1 @4, payload size @0x30; no checksum; "
                           "builder grows size to cover blobs",
            "paging_window": f"{LOAD:#x}..{WINDOW_END:#x} (kernel MMU table 0x81c201e0, type 2, mmu_vm.c)",
            "page_pool": "0x81b09000..0x81c00000 (~247 x 4 KiB frames, shared with stock MMI code)",
            "blob_va": hex(LOAD + BLOB_OFF),
            "blob_max": hex(blob_max),
            "blob_rw": "none: pages are reloaded from NAND on eviction; .data/.bss must live in "
                       "SCI_ALLOC_APP memory (RWPI via r9, see docs/history.md)",
            "entries": {n: hex(entry_va[n]) for n in entry_va},
            "app_task": "0x88a5fdee (Thumb), thread id 21 T_P_APP, stack 51200, prio 228, queue Q_P_APP 500",
        },
        "kernel_imports": {k: {"addr": hex(a), "stock_veneer": hex(v) if v else None}
                           for k, (a, v) in KERNEL.items()},
        "user_functions": {k: hex(v) for k, v in USER.items()},
        "signals": {
            "KPD_DOWN": "0x201 from sender 2 (T_KPDSVR), key code u32 @+16",
            "KPD_UP": "0x202 from sender 2",
            "APP_MN_CALL_START_IND": "41311 0xa15f",
            "APP_MN_SETUP_IND (incoming call)": "41317 0xa165 (by enum order, handler checks it)",
            "APP_MN_CALL_DISCONNECTED_IND / CALL_ERR_IND": "41315 / 41316 (by enum order)",
            "APP_MN_SMS_IND": "41416 0xa1c8 (docs/modem.md)",
            "signal_header": "u16 code @0, u16 size @2, prev @4, next @8, u32 sender @12, data @16",
        },
    }
    plan_path = os.path.join(outdir, "patch-plan.json")
    json.dump(plan, open(plan_path, "w"), indent=2)
    print(f"wrote {plan_path} ({len(patches)} patches) and {blob_path} ({len(blob)} bytes)")
    for p in patches:
        print(f"  {p['off']:>9} {p['orig']} -> {p['new']}  {p['why']}")


if __name__ == "__main__":
    main(sys.argv[1:])
