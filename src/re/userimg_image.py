#!/usr/bin/env python3
"""Build and check a WeaverOS UserImg partition image. It never touches the phone.

The phone's UserImg partition (dump/backup-20261106-093440/user.bin) is
0x1180000 bytes:

    0x000  DHTB header: b"DHTB", u32 version (1), zeros, u32 payload size @0x30
    0x200  payload, loaded at 0x88000200 (file offset 0 = 0x88000000)
    0x200+size .. end   0xFF padding (erased NAND)

The phone runs a different UserImg build from the one in firmware/stock.pac,
so all patches are made against the phone's own backup, never the pac.

Commands:
    check IMAGE                 validate the header and padding, print facts
    build PLAN.json OUT         apply a patch plan to the backup, write OUT
    diff A B                    list the changed byte ranges

Plan format (JSON, offsets are file offsets in the image, hex strings ok):
    {
      "base": "dump/backup-20261106-093440/user.bin",
      "base_sha256": "efb3...",
      "patches": [ {"off": "0x1234", "orig": "2de9f041", "new": "00bf00bf",
                    "why": "divert idle screen"} ],
      "blobs":   [ {"off": "0xcda020", "file": "os/phone/weaveros-user.bin",
                    "max": "0x400000", "why": "WeaverOS code"} ],
      "grow_size_to_cover_blobs": true
    }

Every patch must state the original bytes; the build refuses if they do not
match, if a blob overlaps the stock payload or another blob, or if the
result does not fit the partition.
"""
import hashlib
import json
import sys

PART_SIZE = 0x1180000
HDR = 0x200
LOAD = 0x88000000
BACKUP = "dump/backup-20261106-093440/user.bin"
BACKUP_SHA256 = "efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf"


def num(v):
    return int(v, 0) if isinstance(v, str) else int(v)


def header(img):
    if img[:4] != b"DHTB":
        raise SystemExit("not a DHTB image (bad magic)")
    ver = int.from_bytes(img[4:8], "little")
    size = int.from_bytes(img[0x30:0x34], "little")
    other = img[8:0x30] + img[0x34:HDR]
    return ver, size, any(other)


def check(img, quiet=False):
    errs = []
    if len(img) != PART_SIZE:
        errs.append(f"length {len(img):#x}, partition is {PART_SIZE:#x}")
    ver, size, other = header(img)
    if ver != 1:
        errs.append(f"DHTB version {ver}, stock is 1")
    if other:
        errs.append("header has non-zero bytes outside magic/version/size")
    end = HDR + size
    if end > len(img):
        errs.append(f"payload end {end:#x} past image end")
    elif any(b != 0xFF for b in img[end:]):
        errs.append("bytes after the payload are not all 0xFF")
    if not quiet:
        print(f"DHTB v{ver}, payload {size:#x} bytes, "
              f"RAM {LOAD + HDR:#x}..{LOAD + end:#x}, "
              f"free in partition {len(img) - end:#x}")
        print("sha256", hashlib.sha256(img).hexdigest())
    return errs


def ranges(a, b):
    out, start = [], None
    for i in range(max(len(a), len(b))):
        d = i >= len(a) or i >= len(b) or a[i] != b[i]
        if d and start is None:
            start = i
        elif not d and start is not None:
            out.append((start, i))
            start = None
    if start is not None:
        out.append((start, max(len(a), len(b))))
    return out


def build(plan_path, out_path):
    plan = json.load(open(plan_path))
    base_path = plan.get("base", BACKUP)
    base = open(base_path, "rb").read()
    want = plan.get("base_sha256", BACKUP_SHA256)
    got = hashlib.sha256(base).hexdigest()
    if got != want:
        raise SystemExit(f"base {base_path} sha256 {got} != plan {want}")
    errs = check(base, quiet=True)
    if errs:
        raise SystemExit("base image is not clean: " + "; ".join(errs))
    img = bytearray(base)
    _, size, _ = header(img)
    stock_end = HDR + size

    for p in plan.get("patches", []):
        off, orig, new = num(p["off"]), bytes.fromhex(p["orig"]), bytes.fromhex(p["new"])
        if len(orig) != len(new):
            raise SystemExit(f"patch at {off:#x}: orig and new lengths differ")
        if not (HDR <= off and off + len(new) <= stock_end):
            raise SystemExit(f"patch at {off:#x} is outside the stock payload")
        if bytes(img[off:off + len(orig)]) != orig:
            raise SystemExit(f"patch at {off:#x}: original bytes do not match "
                             f"(found {img[off:off + len(orig)].hex()})")
        img[off:off + len(new)] = new

    used = []
    end = stock_end
    for b in plan.get("blobs", []):
        off, data = num(b["off"]), open(b["file"], "rb").read()
        lim = num(b.get("max", PART_SIZE - off))
        if len(data) > lim:
            raise SystemExit(f"blob {b['file']}: {len(data):#x} bytes > max {lim:#x}")
        if off < stock_end:
            raise SystemExit(f"blob at {off:#x} overlaps the stock payload")
        if off + len(data) > PART_SIZE:
            raise SystemExit(f"blob at {off:#x} does not fit the partition")
        for s, e in used:
            if off < e and s < off + len(data):
                raise SystemExit(f"blob at {off:#x} overlaps another blob")
        used.append((off, off + len(data)))
        img[off:off + len(data)] = data
        end = max(end, off + len(data))

    if used and plan.get("grow_size_to_cover_blobs", True):
        new_size = end - HDR
        # Fill any gap between the stock payload and the first blob with zeros,
        # so the loaded region is defined (0xFF would be loaded as data too).
        for i in range(stock_end, end):
            if not any(s <= i < e for s, e in used):
                img[i] = 0
        img[0x30:0x34] = new_size.to_bytes(4, "little")

    errs = check(bytes(img), quiet=True)
    if errs:
        raise SystemExit("result fails checks: " + "; ".join(errs))
    open(out_path, "wb").write(img)
    print(f"wrote {out_path}")
    check(bytes(img))
    print("changed ranges vs base:")
    for s, e in ranges(base, img):
        print(f"  {s:#09x}..{e:#09x}  ({e - s} bytes, RAM {LOAD + s:#x})")


def main(argv):
    if len(argv) >= 2 and argv[0] == "check":
        img = open(argv[1], "rb").read()
        errs = check(img)
        for e in errs:
            print("FAIL", e)
        return 1 if errs else 0
    if len(argv) == 3 and argv[0] == "build":
        build(argv[1], argv[2])
        return 0
    if len(argv) == 3 and argv[0] == "diff":
        a, b = open(argv[1], "rb").read(), open(argv[2], "rb").read()
        for s, e in ranges(a, b):
            print(f"{s:#09x}..{e:#09x}  ({e - s} bytes, RAM {LOAD + s:#x})")
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
