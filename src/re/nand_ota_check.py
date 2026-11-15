#!/usr/bin/env python3
"""Compare the Linux SPI-NAND driver's register sequences with the stock FDL2's.

  python3 src/re/nand_ota_check.py work/loaders/fdl2.bin [ID]  (needs unicorn, cc)

ID: the two READ ID bytes, default C881 (the phone's GigaDevice chip, read
by `wota info` 2026-11-15). FDL2's sequences for C881 and C8C1 differ only
in the block count of the chip record.

1. src/re/nand_ota_emu.py runs FDL2's own NAND code in Unicorn and records
   every controller register write (read id, get/set feature, status, page
   read with and without ECC, the HAL page write the FTL uses for UserImg,
   block erase).
2. src/re/nand_ota_check.c builds the driver's sequence file
   (os/linux/kernel/drivers/itel/ums9117-nand-seq.h) for the PC and records
   the same operations with the same buffer addresses.
3. Per operation the controller writes outside the micro-code RAM must be
   equal in order and value, and the micro-program at every start must be
   equal. The program/erase range lock is checked too.
PC only; nothing touches a phone.
"""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

here = Path(__file__).resolve().parent
UC_LO, UC_HI = 0x220, 0x2A0


def stock_view(op):
    w = [[e[1], e[3]] for e in op["log"]
         if e[0] == "w" and not (UC_LO <= e[1] < UC_HI)]
    return w, [d["ucode"] for d in op.get("dma", [])] or None


def main():
    fdl2 = sys.argv[1] if len(sys.argv) > 1 else "work/loaders/fdl2.bin"
    chip = sys.argv[2] if len(sys.argv) > 2 else "C881"
    blk, page = 0x160, 5
    with tempfile.TemporaryDirectory() as tmp:
        sj = Path(tmp) / "stock.json"
        subprocess.run([sys.executable, str(here / "nand_ota_emu.py"), fdl2,
                        f"--block={blk}", f"--page={page}", f"--json={sj}",
                        f"--id={chip}"],
                       check=True, stdout=subprocess.DEVNULL)
        stock = json.loads(sj.read_text())
        exe = Path(tmp) / "chk"
        subprocess.run(["cc", "-O1", "-Wall", "-Wextra", "-Werror", "-o", str(exe),
                        str(here / "nand_ota_check.c")], check=True)

        def addr(op, reg):
            return [e[3] for e in stock[op]["log"] if e[0] == "w" and e[1] == reg][-1]
        main_dma = addr("read", 0x204)
        spare = addr("read", 0x20C)
        st = addr("read", 0x214)
        wspare = addr("write", 0x20C)
        wst = addr("write", 0x214)
        out = subprocess.run([str(exe), hex(blk), hex(page), hex(main_dma), hex(spare),
                              hex(st), hex(wspare), hex(wst)],
                             check=True, capture_output=True, text=True).stdout
        drv = json.loads(out)

    results = []

    def check(name, got, want):
        ok = got == want
        results.append(ok)
        print(f"{'ok  ' if ok else 'FAIL'} {name}")
        if not ok:
            print(f"       driver: {got}\n       stock:  {want}")

    # the emulator records ucode only for ops that start the controller with a
    # DMA snapshot; ops without "dma" are compared by their writes alone
    def ucodes_of(name):
        d = stock[name].get("dma")
        return [x["ucode"] for x in d] if d else None

    for name, why in (("id_op", "read id = FDL2 0x80100c60"),
                      ("getf_b0", "get feature B0 = FDL2 0x80100d3c"),
                      ("setf_b0_9", "set feature B0=9 = FDL2 0x80100df0"),
                      ("status", "chip status = FDL2 0x80100bbc"),
                      ("read", "page read, ECC = FDL2 0x80101918"),
                      ("raw", "page read, raw = FDL2 0x80101918 (a9 = 0)"),
                      ("write", "page program = FDL2 HAL write 0x8010cd08"),
                      ("erase", "block erase = FDL2 0x80100fe0")):
        sw, _ = stock_view(stock[name])
        check(f"{why}: {len(sw)} register writes", drv[name]["w"], sw)
        su = ucodes_of(name)
        if su is not None:
            check(f"{why}: {len(su)} micro-programs", drv[name]["ucode"], su)

    # read_locked = the stock read without its first set-feature (A0 = 0)
    sw, _ = stock_view(stock["read"])
    first = next(i for i in range(1, len(sw)) if sw[i] == [0x004, 2])
    check("read without unlock = stock read minus 'set feature A0 = 0'",
          drv["read_locked"]["w"], sw[first:])
    check("read without unlock never sends set-feature A0",
          [u for u in drv["read_locked"]["ucode"] if u[:2] == [0x1F, 0xA0]], [])
    check("program/erase refuse every row/block outside UserImg 0x160..0x1eb, "
          "with no register access", [drv["refused"]["ret"], drv["refused"]["w"]], [0, []])
    sp = stock["write"]["dma"][-1].get("spare_out", "")[:128]
    check("spare buffer = the one the stock HAL builds", drv["spare"], sp)
    print(f"{sum(results)}/{len(results)} checks passed")
    sys.exit(0 if all(results) else 1)


if __name__ == "__main__":
    main()
