#!/usr/bin/env python3
"""Prepare the stock kernel's memory images for mocord (os/linux/rootfs/src/mocord.c),
which runs stock MOCOR code inside the phone's Linux at stock's own addresses
(docs/modem.md, milestone M1).

  python3 src/re/mocord_prep.py dump/hello-20261106-092734/kernel.bin OUTDIR

Writes, for the phone's SD card (/sdcard/.weaveros/mocord/):
  code.bin   0xE00 zero bytes + kernel.bin, so it maps page-aligned at 0x80E65000
  rw.bin     the decompressed initialised RAM for 0x81C20000 (scatter record 0)
  iram.bin   stock's on-chip RAM code for address 0 (records 1 and 2), 0x2000 bytes
  nv.bin     the phone's NV items (copy of nv.trimmed.bin) for the NV hooks
  hooks.txt  "ADDRESS NAME" per line: stock OS functions mocord replaces
PC only; nothing here touches a phone.
"""
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import scatter  # noqa: E402

# Stock functions mocord replaces (names as gsmdsp_boot_emu.py NAMES).
HOOKS = {
    # stock's compressed trace calls, printed readably when MOCORD_TRACE selects them (docs/modem.md)
    0x81523192: "tr_d", 0x81519B5C: "tr_f", 0x81519AE4: "tr_0", 0x81519C9E: "tr_w",
    0x812C87F4: "tr_e", 0x816FEBE0: "tr_r",
    0x81523068: "printf",
    # ThreadX port (docs/modem.md): the CPSR writers and reader, and system return.
    # SCI's irq_off 0x81519dda / irq_restore 0x81519d8a run natively on top of them.
    0x81244A48: "tx_intctl", 0x81244A68: "tx_intctl", 0x81244A88: "zero", 0x81244AA8: "zero",
    0x80E6A5A8: "tx_sysret",
    0x812DA8AC: "zero", 0x812DAAFA: "zero",   # freq_hal.c set / restore ARM clock (SIM driver asks): Linux owns the clocks
    0x80FA89B4: "dsm_down",          # DSM downlink delivery (all RATs) -> Linux TUN (docs/connectivity.md)
    0x81063566: "dsm_down_chain",
    0x81790360: "mux_write",         # MUX_Write: AT answers and PPP bytes (docs/modem.md)
    0x8174CC94: "mn_alert",          # MNCALL_IndicateAlert: logged; mocord alerts incoming calls itself (docs/calls-and-sms.md)
    0x8174CCF0: "mn_can_connect",    # MNCALL_CanConnect: fix ATA +CME ERROR: 100 and sync ATC call table on connect
    0x80F35BBC: "sio_read",          # serial read: never any data (diagnostics task T_CM)
    0x8151FE14: "mem_set",           # osa_mem_set: page-dropping zero fill for the big pools
    0x80E67230: "tx_timer_set",      # one-shot hardware timer for ThreadX's timer thread
    0x80E684CE: "tick_read",         # 1 kHz system counter 0x4023000c
    0x8102F91E: "adi_read",          # adi_phy.c read: retry when Linux's ADI read interleaves (no assert)
    0x8151CA76: "sleep",             # the tick (0x80e684ce) runs natively: it reads the AP timer
    0x815205AE: "assert",            # 0x815208c0 / 0x81522554 branch here
    0x815224AC: "sprintf",
    0x810DFD04: "zero",              # osa_exit
    0x80E6B666: "nv_size", 0x80E6BCCC: "nv_read",
    0x813EFC68: "nv_read",           # veneer to the user image's protected read (IMEI: items 5, 0x179)
    # stock's ISR registration 0x811eaaca / 0x811eab48 only fills its tables: native
    0x81518D36: "alloc",             # osa_mem_alloc core (OSA heap not set up); size in r3
    0x81519838: "alloc",             # its checked entry points (read the OSA tables first)
    0x81518DB4: "alloc",
    0x81518E4E: "free",
    0x8151E5D0: "sci_alloc",         # threadx_mem.c SCI_ALLOC variants: size in r0
    0x8151E878: "sci_alloc",
    0x8151EBAA: "free",              # SCI_FREE
    0x81707CF8: "os_fatal",          # OSA fatal error (msg, code, err, file)
    0x80EAB854: "irq_enable", 0x80EAB8B8: "irq_disable",   # via 0x811eab84 / 0x811eab88
}


def main():
    image_path, out = Path(sys.argv[1]), Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    img = image_path.read_bytes()
    base = scatter.FILE_BASE
    assert base == 0x80E65E00
    (out / "code.bin").write_bytes(bytes(base & 0xFFF) + img)

    h = scatter.SCATTER_HEADER - base
    start, end = struct.unpack_from("<II", img, h)
    recs = list(struct.iter_unpack("<IIII", img[start + h:end + h]))
    src, dest, size, _ = recs[0]
    assert (dest, size) == (0x81C20000, 0x6E884)
    ram, _ = scatter.decode(img, src - base, size)
    (out / "rw.bin").write_bytes(bytes(ram))

    iram = bytearray(0x2000)
    for src, dest, size, fn in recs[1:3]:
        assert fn == 0x8191D8FC and dest + size <= len(iram)
        iram[dest:dest + size] = img[src - base:src - base + size]
    (out / "iram.bin").write_bytes(bytes(iram))

    nv = image_path.parent.parent / "backup-20261106-093440" / "nv.trimmed.bin"
    (out / "nv.bin").write_bytes(nv.read_bytes())
    for name in ("trace_ids.bin", "trace_files.txt", "trace_mods.txt"):
        (out / name).write_bytes((Path(__file__).parent / "data" / "trace" / name).read_bytes())
    (out / "hooks.txt").write_text("".join(f"{a:#010x} {n}\n" for a, n in sorted(HOOKS.items())))
    for name in ("code.bin", "rw.bin", "iram.bin", "nv.bin"):
        print(f"{name}: {(out / name).stat().st_size:#x} bytes")


if __name__ == "__main__":
    main()
