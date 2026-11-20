#!/usr/bin/env python3
"""Does any stock boot stage leave the ARM Secure state? (docs/calls-and-sms.md, route C)

    nix develop .#kernel -c python3 src/re/secure_state_scan.py IMAGE [IMAGE...]

Running a second system beside the stock kernel needs a mode above it:
Monitor mode (TrustZone) or HYP mode. Both are reachable from our code only
if the processor is still in the Secure state when the stock kernel runs,
that is, if no earlier stage has set SCR.NS and dropped to the Normal world.
This scans images (BOOT0, BOOT1, the TF loader, KernelImg) for every
instruction that could do so or that a Normal-world system would need:

  SCR write / read        mcr|mrc p15, 0, rX, c1, c1, 0
  MVBAR write             mcr p15, 0, rX, c12, c0, 1   (install a monitor)
  NSACR write             mcr p15, 0, rX, c1, c1, 2
  SMC                     call into a monitor
  CPS to Monitor mode     cps #0x16

and for the GIC registers a split would use (GICD_IGROUPR, GICH, GICV).
ARM encodings are searched at 4-byte, Thumb-2 at 2-byte alignment. A hit of
an ARM pattern inside Thumb code is shown with its Thumb decoding so it can
be told apart. SCR.NS can only be set by an SCR write, so no SCR access in
any stage means the whole chain runs in the Secure state; no MVBAR write
and no SMC means nothing is installed above the kernel and nothing calls up.
"""
import struct
import sys

from capstone import Cs, CS_ARCH_ARM, CS_MODE_ARM, CS_MODE_THUMB

ARM, THUMB = Cs(CS_ARCH_ARM, CS_MODE_ARM), Cs(CS_ARCH_ARM, CS_MODE_THUMB)
GIC = 0x12000000
GIC_WORDS = {GIC + 0x1080: "GICD_IGROUPR0", GIC + 0x4000: "GICH", GIC + 0x6000: "GICV"}


def dis(md, data, off, n=4):
    return "; ".join("%s %s" % (i.mnemonic, i.op_str) for i in md.disasm(data[off:off + n], off))


def scan(path):
    data = open(path, "rb").read()
    hits = []
    for i in range(0, len(data) - 4, 2):
        h1, h2 = struct.unpack_from("<HH", data, i)
        w = h1 | h2 << 16
        if i % 4 == 0:
            cp15 = w & 0x0FF00FFF if (w >> 28) == 0xE else 0
            name = None
            if (w & 0x0FF000F0) == 0x01600070 and (w >> 28) == 0xE:
                name = "ARM smc"
            elif cp15 in (0x0E010F11, 0x0E110F11):
                name = "ARM SCR access"
            elif cp15 == 0x0E0C0F30:
                name = "ARM MVBAR write"
            elif cp15 == 0x0E010F51:
                name = "ARM NSACR write"
            elif (w & 0xFFF1FE20) == 0xF1000000 and (w & 0x20000) and (w & 0x1F) == 0x16:
                name = "ARM cps to Monitor"
            elif w in GIC_WORDS:
                name = "literal " + GIC_WORDS[w]
            if name:
                hits.append((i, name, "as ARM: %s | as Thumb: %s" % (dis(ARM, data, i), dis(THUMB, data, i))))
        name = None
        if h1 in (0xEE01, 0xEE11) and (h2 & 0x0FFF) == 0x0F11:
            name = "Thumb SCR access"
        elif h1 == 0xEE0C and (h2 & 0x0FFF) == 0x0F30:
            name = "Thumb MVBAR write"
        elif h1 == 0xEE01 and (h2 & 0x0FFF) == 0x0F51:
            name = "Thumb NSACR write"
        elif (h1 & 0xFFF0) == 0xF7F0 and h2 == 0x8000:
            name = "Thumb smc"
        elif h1 == 0xF3AF and (h2 & 0xFF1F) == 0x8116:
            name = "Thumb cps to Monitor"
        if name:
            hits.append((i, name, "as Thumb: %s" % dis(THUMB, data, i)))
    return len(data), hits


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    total = 0
    for path in sys.argv[1:]:
        size, hits = scan(path)
        print("%s: %d bytes, %d candidate(s)" % (path, size, len(hits)))
        for off, name, text in hits:
            print("   +%#x  %-28s %s" % (off, name, text))
        total += len(hits)
    print("candidates in all images: %d" % total)
    print("(an ARM pattern whose Thumb decoding is ordinary code, in an image that is Thumb-2, is not a hit)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
