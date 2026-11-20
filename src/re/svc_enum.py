"""Dump the APP_MN_* enum name list (user file 0xcc04e8) with codes,
anchored on APP_MN_CALL_START_IND = 41311 (proven, docs/history.md)."""
import sys; sys.path.insert(0, '/mnt/data/proj/itel/src/re'); import svc_lib as L
o = 0xcc04e8; names = []
# list may be a string table (NUL separated) or pointer table; detect
b = L.U
while len(names) < 400:
    e = b.find(b'\0', o); s = b[o:e].decode('latin1')
    names.append((L.UB + o, s)); o = e + 1
    while b[o] == 0: o += 1
idx = [i for i, (_, s) in enumerate(names) if s == 'APP_MN_CALL_START_IND']
base = 41311 - idx[0] if idx else 0
for i, (a, s) in enumerate(names):
    print('%5d 0x%04x  %08x %s' % (base + i, base + i, a, s))
