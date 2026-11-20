#!/usr/bin/env python3
"""The SPI-NAND controller's 12-bit BCH, as stored on the phone's chip (PC only).

Found from a raw dump of UserImg blocks 0x160..0x161 (`wota rawdump`, ECC
off, 2112-byte pages; docs/boot-flash-recovery.md), not from the hardware manual:

  - one code word per 1024-byte sector, two per 2048-byte page
  - BCH over GF(2^14), field polynomial x^14 + x^13 + x^8 + x^4 + 1
    (0x6111), t = 12, generator g = lcm(m1..m24), degree 168 = 21 bytes
  - the message polynomial takes the sector's bytes from LAST to FIRST
    (byte 1023 is the highest power), each byte MSB first
  - parity = message * x^168 mod g, stored as 21 bytes MSB first in spare
    bytes 4..24 of the sector's 32-byte spare slot
  - no mask, no scrambling, the spare bytes 0..3 (`ff d4 40 ff`) and 25..31
    (ff) are not covered

So per sector the spare is: ff d4 40 ff | parity(21) | ff x7. That is what
the driver's page program (ums9117-nand-seq.h un_program_page + the spare
from un_fill_spare) must leave on the chip.

  python3 src/re/nand_bch.py selftest
      derives g from 0x6111 and checks it equals the constant below
  python3 src/re/nand_bch.py check RAWDUMP [IMAGE [PAGE_OFFSET]]
      every sector of a raw dump: tag, parity = model, padding; with IMAGE,
      the main data must also equal IMAGE from page PAGE_OFFSET (default 0)
  python3 src/re/nand_bch.py expect IMAGE FIRST_PAGE NPAGES OUT
      the raw pages (2112 bytes) a correct program of IMAGE pages leaves
"""
import sys

FIELD = 0x6111
T = 12
PAR_BITS = 168
PAR_BYTES = 21
G = 0x160D461998EAF3C76BD7459FA40188BACD5254BBA09
SECT, SPARE_SECT, SPP, PAGE = 1024, 32, 2, 2048
RAW_PAGE = PAGE + SPP * SPARE_SECT
TAG = bytes.fromhex("ffd440ff")


def pmod(a, b):
    db = b.bit_length()
    while a.bit_length() >= db:
        a ^= b << (a.bit_length() - db)
    return a


def pmul(a, b):
    r = 0
    while b:
        if b & 1:
            r ^= a
        b >>= 1
        a <<= 1
    return r


def derive_g():
    n = (1 << 14) - 1

    def gmul(a, b):
        r = 0
        while b:
            if b & 1:
                r ^= a
            b >>= 1
            a <<= 1
            if a >> 14 & 1:
                a ^= FIELD
        return r

    def apow(k):
        r, a = 1, 2
        while k:
            if k & 1:
                r = gmul(r, a)
            a = gmul(a, a)
            k >>= 1
        return r

    g, seen = 1, set()
    for e in range(1, 2 * T + 1):
        conj, x = [], e
        while x not in conj:
            conj.append(x)
            x = 2 * x % n
        if min(conj) in seen:
            continue
        seen.add(min(conj))
        poly = [1]
        for c in conj:
            r = apow(c)
            new = [0] * (len(poly) + 1)
            for i, co in enumerate(poly):
                new[i + 1] ^= co
                new[i] ^= gmul(co, r)
            poly = new
        g = pmul(g, sum(1 << i for i, co in enumerate(poly) if co))
    return g


def parity(sector):
    assert len(sector) == SECT
    m = int.from_bytes(sector[::-1], "big")
    return pmod(m << PAR_BITS, G).to_bytes(PAR_BYTES, "big")


def spare_for(main):
    out = b""
    for s in range(SPP):
        out += TAG + parity(main[s * SECT:(s + 1) * SECT]) + b"\xff" * (SPARE_SECT - 4 - PAR_BYTES)
    return out


def check(raw, image=None, off=0):
    if len(raw) % RAW_PAGE:
        raise SystemExit(f"raw dump size {len(raw)} is not a multiple of {RAW_PAGE}")
    bad = 0
    n = len(raw) // RAW_PAGE
    for p in range(n):
        pg = raw[p * RAW_PAGE:(p + 1) * RAW_PAGE]
        main, spare = pg[:PAGE], pg[PAGE:]
        if spare != spare_for(main):
            for s in range(SPP):
                got = spare[s * SPARE_SECT:(s + 1) * SPARE_SECT]
                want = spare_for(main)[s * SPARE_SECT:(s + 1) * SPARE_SECT]
                if got != want:
                    print(f"page {p} sector {s}: spare {got.hex()}\n{'':17}model {want.hex()}")
                    bad += 1
        if image is not None:
            ref = image[(off + p) * PAGE:(off + p + 1) * PAGE].ljust(PAGE, b"\xff")
            if main != ref:
                print(f"page {p}: main data differs from the image page {off + p}")
                bad += 1
    print(f"{n} pages, {n * SPP} sectors: {'all match the model' if not bad else f'{bad} MISMATCHES'}"
          + (" and the image" if image is not None and not bad else ""))
    return bad


def main():
    a = sys.argv[1:]
    if a[:1] == ["selftest"]:
        ok = derive_g() == G
        print("g = lcm(m1..m24) over GF(2^14)/0x6111:", "equal" if ok else "DIFFERENT")
        sys.exit(0 if ok else 1)
    if a[:1] == ["check"] and len(a) in (2, 3, 4):
        raw = open(a[1], "rb").read()
        image = open(a[2], "rb").read() if len(a) > 2 else None
        sys.exit(1 if check(raw, image, int(a[3], 0) if len(a) > 3 else 0) else 0)
    if a[:1] == ["expect"] and len(a) == 5:
        image = open(a[1], "rb").read()
        first, n = int(a[2], 0), int(a[3], 0)
        with open(a[4], "wb") as f:
            for p in range(first, first + n):
                main = image[p * PAGE:(p + 1) * PAGE].ljust(PAGE, b"\xff")
                f.write(main + spare_for(main))
        return
    raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
