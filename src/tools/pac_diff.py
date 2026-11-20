#!/usr/bin/env python3
"""Compare two .pac files payload by payload.

Used as a safety check before flashing: everything except the partitions we
intentionally replaced must be byte-identical.

Usage:
    pac_diff.py <a.pac> <b.pac>
"""

from __future__ import annotations

import hashlib
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pac_extract import Pac  # noqa: E402


def digest(pac: Pac, entry) -> str:
    with open(pac.path, "rb") as fh:
        fh.seek(entry.real_offset)
        return hashlib.sha256(fh.read(entry.real_size)).hexdigest()


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2

    a = Pac(sys.argv[1])
    b = Pac(sys.argv[2])

    print(f"A: {os.path.basename(a.path)}  {a.size} bytes")
    print(f"B: {os.path.basename(b.path)}  {b.size} bytes")
    print()

    ha = {e.file_id: e for e in a.entries if e.real_size}
    hb = {e.file_id: e for e in b.entries if e.real_size}

    changed, same = [], 0
    for fid in sorted(set(ha) | set(hb)):
        ea, eb = ha.get(fid), hb.get(fid)
        if ea is None or eb is None:
            changed.append((fid, "added" if ea is None else "removed", ""))
            continue
        if ea.real_size != eb.real_size:
            changed.append((fid, f"size {ea.real_size} -> {eb.real_size}", ""))
            continue
        da, db = digest(a, ea), digest(b, eb)
        if da != db:
            changed.append((fid, "content", f"{da[:16]} -> {db[:16]}"))
        else:
            same += 1

    print(f"identical payloads: {same}")
    print(f"changed payloads  : {len(changed)}")
    for fid, what, extra in changed:
        print(f"  {fid:<14} {what}  {extra}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
