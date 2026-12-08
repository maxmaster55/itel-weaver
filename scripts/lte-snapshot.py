#!/usr/bin/env python3
"""Read the LTE hand-off snapshot (os/userimg/src/launch.c lte_snapshot) from
the phone and print it, or diff it against the live registers.

  scripts/with-phone.sh python3 scripts/lte-snapshot.py           # print
  scripts/with-phone.sh python3 scripts/lte-snapshot.py --live    # + live values, changed ones marked

Read only: 263 devmem word reads of 0x83FFF000.. (outside Linux's RAM) and,
with --live, single-word reads of the same PMU/AON/AHB registers (the ones
stock reads; no ADI, no 0xE0xxxxxx, no 0x50800000)."""
import re, subprocess, sys

HEX = re.compile(r"^0x[0-9A-Fa-f]{1,8}$")

def sh(cmd):
    return subprocess.run([sys.executable, "scripts/phone-sh.py", "--timeout", "40", cmd],
                          capture_output=True, text=True).stdout

# busybox dd cannot seek past 2 GiB in /dev/mem ("Bad address"): read word by word
out = sh("i=0; while [ $i -lt 263 ]; do devmem $(printf 0x%X $((0x83FFF000 + 4*i))) 32; "
         "i=$((i+1)); done")
words = [int(l.strip(), 16) for l in out.splitlines() if HEX.match(l.strip())]
if len(words) < 3 or words[0] != 0x4C544553:
    sys.exit("no snapshot (magic %s): the launcher did not write one this boot" %
             (hex(words[0]) if words else "none"))
n = words[2]
regs = [(words[3 + 2 * i], words[4 + 2 * i]) for i in range(n)]
k = 3 + 2 * n
shared, ring = words[k:k + 128], words[k + 128:k + 160]
live = {}
if "--live" in sys.argv:
    cmd = "; ".join("devmem 0x%08X 32" % a for a, _ in regs)
    vals = [l.strip() for l in sh(cmd).splitlines() if HEX.match(l.strip())]
    live = {a: int(v, 16) for (a, _), v in zip(regs, vals)}
print("register     hand-off    %s" % ("linux now" if live else ""))
for a, v in regs:
    mark = ""
    if a in live:
        mark = "%08x %s" % (live[a], "  <-- changed" if live[a] != v else "")
    print("0x%08x   %08x    %s" % (a, v, mark))
print("\n0x80467E00..: " + " ".join("%08x" % w for w in shared[:16]) + " ...")
print("  0x80467E14 = %08x (0x55555555 at hand-off = written before Linux)" % shared[5])
print("0xE400..:     " + " ".join("%08x" % w for w in ring[:16]))
