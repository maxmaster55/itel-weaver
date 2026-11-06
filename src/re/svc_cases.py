"""Print, for a stock dispatcher, which trace strings / first callees each
signal code reaches.  usage: svc_cases.py FUNC REG(r0|r1|r2) LO HI"""
import sys, collections
sys.path.insert(0, '/mnt/data/proj/itel/src/re')
import svc_lib as L, svc_emu as E
f = int(sys.argv[1], 16); reg = int(sys.argv[2][1]); lo, hi = int(sys.argv[3], 16), int(sys.argv[4], 16)
e = E.Emu(); res = {}
for code in range(lo, hi + 1):
    e.hp = E.HEAP; sig = e.alloc(b'\0' * 512)
    args = [int(__import__("os").environ.get("R0", "0"), 0), 0, sig, 0]; args[reg] = code
    if reg != 2: args[2] = sig
    cs = e.run(f, tuple(args), limit=4000)
    res[code] = [(E.trace_str(c) or 'k:%08x' % c[1]) for c in cs] + ['f:%08x' % h for h in e.hit]
cnt = collections.Counter(t for v in res.values() for t in set(v))
for code, v in res.items():
    u = [t for t in dict.fromkeys(v) if cnt[t] <= int(sys.argv[5] if len(sys.argv) > 5 else 3)]
    if u: print('0x%04x %d  %s' % (code, code, ' | '.join(x[:70] for x in u[:3])))
