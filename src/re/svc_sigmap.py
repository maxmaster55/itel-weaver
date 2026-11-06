"""Map APP_MN_* names to signal codes by emulating stock dispatchers.
For each function that references a 'receive APP_MN_X'-style trace string,
call it with every code 0xa100..0xa2ff in r0/r1/r2 (or as u16 at sig+0) and
record which APP_MN names the traces print. Output: sigmap.json (scratch)."""
import sys, re, json, collections
sys.path.insert(0, '/mnt/data/proj/itel/src/re')
import svc_lib as L, svc_emu as E
rx = re.compile(r'(APP_MN_[A-Z0-9_]+|MN_APP_[A-Z0-9_]+)')
funcs = set()
for a, s in L.strs_like(rb'APP_MN_[A-Z]'):
    if 0x88cc04e8 <= a < 0x88cc2400: continue
    for x in L.xref_str(a):
        f = L.func_start(x)
        if f: funcs.add(f)
funcs |= {int(x, 16) for x in sys.argv[1:]}
e = E.Emu(); hits = collections.defaultdict(set)
for f in sorted(funcs):
    for mode in ('r0', 'r1', 'r2', 'sig0'):
        names = {}
        for code in range(0xa100, 0xa300):
            sig = e.alloc(b'\0' * 256); e.hp = E.HEAP  # reuse
            e.mu.mem_write(sig, b'\0' * 256)
            if mode == 'sig0':
                e.mu.mem_write(sig, code.to_bytes(2, 'little')); args = (sig, sig, sig)
            else:
                args = [0, 0, sig]; args[int(mode[1])] = code
                if mode != 'r2': args[2] = sig
            cs = e.run(f, tuple(args), limit=3000)
            ns = set()
            for c in cs:
                t = E.trace_str(c)
                if t: ns |= set(rx.findall(t))
            names[code] = ns
        # a name printed for only one code is a case label
        cnt = collections.Counter(n for ns in names.values() for n in ns)
        for code, ns in names.items():
            for n in ns:
                if cnt[n] == 1: hits[n].add((code, hex(f), mode))
out = {n: sorted(v) for n, v in sorted(hits.items())}
json.dump(out, open(L.SCR + '/sigmap.json', 'w'), indent=1)
for n, v in out.items(): print(n, [(hex(c), f, m) for c, f, m in v])
