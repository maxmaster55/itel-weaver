#!/usr/bin/env python3
"""Build a self-describing OTA bundle directory (PC side).

  ota-publish.py --id ID --title T --notes "a;b;c" --image user-linux.bin \
      [--base prev1.bin --base prev2.bin ...] [--apps wtui-apps] [--phoned phoned] \
      [--mocord mocord] [--seq N] --out DIR

DIR/bundle.json (written last, atomically, so a half-built bundle is never picked up):

  {"format": 1, "id", "title", "notes": [..], "seq": int,
   "image": {"sha256", "size", "gz": {"file", "sha256", "size"}},
   "deltas": [{"base_sha256", "target_sha256",
               "patches": [{"offset", "len", "sha256", "file", "gz_sha256", "gz_size"}]}],
   "components": {"apps"|"phoned"|"mocord": {"sha256", "size", "gz": {"file", "sha256", "size"}}}}

`seq` orders bundles (highest wins in ota-relay.py); default is the current unix time.
Patch offsets are 4096-aligned; a delta applies to a copy of the base image with dd.
All gzip output is deterministic (mtime 0).
"""

import argparse
import json
import os
import sys
import time

import otalib
from otalib import PAGE, OtaError, sha256_bytes

GAP = 16384  # coalesce changed pages closer than this


def write_gz(out, rel, raw):
    gz = otalib.gz_bytes(raw)
    path = os.path.join(out, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(gz)
    return {"file": rel, "sha256": sha256_bytes(gz), "size": len(gz)}


def changed_ranges(old, new):
    ranges = []
    for i in range(0, len(new), PAGE):
        if old[i:i + PAGE] != new[i:i + PAGE]:
            end = min(i + PAGE, len(new))
            if ranges and i - ranges[-1][1] <= GAP:
                ranges[-1][1] = end
            else:
                ranges.append([i, end])
    return ranges


def build_delta(out, base, target):
    base_sha, target_sha = sha256_bytes(base), sha256_bytes(target)
    patches = []
    for n, (s, e) in enumerate(changed_ranges(base, target)):
        blob = target[s:e]
        gz = write_gz(out, f"delta-{base_sha[:12]}/p{n:04d}.bin.gz", blob)
        patches.append({"offset": s, "len": len(blob), "sha256": sha256_bytes(blob),
                        "file": gz["file"], "gz_sha256": gz["sha256"], "gz_size": gz["size"]})
    return {"base_sha256": base_sha, "target_sha256": target_sha, "patches": patches}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--id", required=True)
    ap.add_argument("--title", required=True)
    ap.add_argument("--notes", default="", help="semicolon-separated changelog items")
    ap.add_argument("--image", help="user-linux.bin (exactly 18350080 bytes, starts with DHTB)")
    ap.add_argument("--base", action="append", default=[], help="previous image to build a delta from (repeatable)")
    ap.add_argument("--apps", help="wtui-apps binary")
    ap.add_argument("--phoned", help="phoned binary")
    ap.add_argument("--mocord", help="mocord binary")
    ap.add_argument("--seq", type=int, default=None, help="ordering number (default: unix time)")
    ap.add_argument("--out", required=True)
    a = ap.parse_args(argv)
    try:
        otalib.check_id(a.id)
        if a.base and not a.image:
            raise OtaError("--base needs --image")
        comps = {n: p for n, p in (("apps", a.apps), ("phoned", a.phoned), ("mocord", a.mocord)) if p}
        if not a.image and not comps:
            raise OtaError("nothing to publish: give --image and/or --apps/--phoned/--mocord")
        os.makedirs(a.out, exist_ok=True)
        j = {"format": otalib.BUNDLE_FORMAT, "id": a.id, "title": otalib.one_line(a.title),
             "notes": [otalib.one_line(n) for n in a.notes.split(";") if n.strip()],
             "seq": a.seq if a.seq is not None else int(time.time())}
        if a.image:
            img = otalib.read_image(a.image)
            j["image"] = {"sha256": sha256_bytes(img), "size": len(img), "gz": write_gz(a.out, "user-linux.bin.gz", img)}
            j["deltas"], seen = [], {j["image"]["sha256"]}
            for b in a.base:
                base = otalib.read_image(b)
                if sha256_bytes(base) in seen:
                    print(f"skipping --base {b}: same as the target or another base", file=sys.stderr)
                    continue
                seen.add(sha256_bytes(base))
                j["deltas"].append(build_delta(a.out, base, img))
        j["components"] = {}
        for name, path in comps.items():
            with open(path, "rb") as f:
                raw = f.read()
            if not raw:
                raise OtaError(f"{path} is empty")
            j["components"][name] = {"sha256": sha256_bytes(raw), "size": len(raw), "gz": write_gz(a.out, f"{name}.gz", raw)}
        tmp = os.path.join(a.out, "bundle.json.tmp")
        with open(tmp, "w") as f:
            json.dump(j, f, indent=2, sort_keys=True)
            f.write("\n")
        os.replace(tmp, os.path.join(a.out, "bundle.json"))
    except OtaError as e:
        print(f"ota-publish: {e}", file=sys.stderr)
        return 1
    print(f"bundle {a.id} -> {a.out}")
    for d in j.get("deltas", []):
        print(f"  delta from {d['base_sha256'][:12]}: {len(d['patches'])} patches, {sum(p['gz_size'] for p in d['patches']) >> 10} KB gz")
    return 0


if __name__ == "__main__":
    sys.exit(main())
