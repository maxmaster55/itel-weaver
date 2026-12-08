"""Shared helpers for the MOCOR service survey (docs/modem.md).

Exact phone images only: kernel.bin offset 0 = 0x80e65e00,
user.bin offset 0 = 0x88000000. Builds cached indexes (Thumb BL callers,
PC-relative literal loads, ARM veneers) in /mnt/data/agent-scratch/radio-re.
"""
import os, pickle, struct, re
from capstone import Cs, CS_ARCH_ARM, CS_MODE_THUMB, CS_MODE_ARM

ROOT = '/mnt/data/proj/itel'
SCR = '/mnt/data/agent-scratch/radio-re'
UB, KB = 0x88000000, 0x80e65e00
U = open(ROOT + '/dump/backup-20261106-093440/user.bin', 'rb').read()
K = open(ROOT + '/dump/hello-20261106-092734/kernel.bin', 'rb').read()
USZ = 0x200 + struct.unpack_from('<I', U, 0x30)[0]
KSZ = 0x200 + struct.unpack_from('<I', K, 0x30)[0]

def img(a):
    if UB <= a < UB + USZ: return U, UB
    if KB <= a < KB + KSZ: return K, KB
    return None, None

def rd32(a):
    b, base = img(a); return struct.unpack_from('<I', b, a - base)[0]

def cstr(a, n=200):
    b, base = img(a)
    if b is None: return None
    o = a - base; e = b.find(b'\0', o, o + n)
    s = b[o:e if e >= 0 else o + n]
    return s.decode('latin1')

_th = Cs(CS_ARCH_ARM, CS_MODE_THUMB); _th.detail = False
_arm = Cs(CS_ARCH_ARM, CS_MODE_ARM)

def dis(a, n=40, arm=False):
    a &= ~1; b, base = img(a)
    md = _arm if arm else _th
    return list(md.disasm(b[a - base:a - base + n * 4], a))[:n]

def pdis(a, n=40, arm=False):
    for i in dis(a, n, arm):
        extra = ''
        if i.mnemonic.startswith('ldr') and '[pc' in i.op_str:
            m = re.search(r'#(0x[0-9a-f]+|\d+)\]', i.op_str)
            if m:
                t = ((i.address + 4) & ~3) + int(m.group(1), 0)
                try:
                    v = rd32(t); extra = '  ; =0x%08x %s' % (v, label(v))
                except Exception: pass
        if i.mnemonic in ('bl', 'blx'):
            try: extra = '  ; ' + label(int(i.op_str.strip('#'), 0))
            except Exception: pass
        print('%08x: %-8s %s%s' % (i.address, i.mnemonic, i.op_str, extra))

def _bl_decode(h1, h2):
    S = (h1 >> 10) & 1; J1 = (h2 >> 13) & 1; J2 = (h2 >> 11) & 1
    I1 = 1 - (J1 ^ S); I2 = 1 - (J2 ^ S)
    off = (S << 24) | (I1 << 23) | (I2 << 22) | ((h1 & 0x3ff) << 12) | ((h2 & 0x7ff) << 1)
    if S: off -= 1 << 25
    return off

def _build():
    calls = {}; lits = {}; ven = {}; adrs = {}
    for b, base, sz in ((U, UB, USZ), (K, KB, KSZ)):
        hw = struct.unpack_from('<%dH' % ((sz - 0x200) // 2), b, 0x200)
        for k in range(len(hw) - 1):
            h1 = hw[k]; a = base + 0x200 + 2 * k
            if (h1 & 0xf800) == 0xf000:
                h2 = hw[k + 1]
                if (h2 & 0xd000) in (0xd000, 0xc000):
                    t = a + 4 + _bl_decode(h1, h2)
                    if (h2 & 0x1000) == 0: t &= ~3
                    calls.setdefault(t, []).append(a)
                elif h1 == 0xf8df:  # ldr.w rt,[pc,#imm12]
                    t = ((a + 4) & ~3) + (h2 & 0xfff)
                    lits.setdefault(t, []).append(a)
                elif (h1 & 0xfbff) in (0xf20f, 0xf2af):  # addw/subw rd,pc (adr.w)
                    h2 = hw[k + 1]
                    imm = ((h1 >> 10) & 1) << 11 | ((h2 >> 12) & 7) << 8 | (h2 & 0xff)
                    t = ((a + 4) & ~3) + (imm if (h1 & 0xfbff) == 0xf20f else -imm)
                    adrs.setdefault(t, []).append(a)
            elif (h1 & 0xf800) == 0x4800:
                t = ((a + 4) & ~3) + (h1 & 0xff) * 4
                lits.setdefault(t, []).append(a)
            elif (h1 & 0xf800) == 0xa000:  # adr rd,#imm8*4
                t = ((a + 4) & ~3) + (h1 & 0xff) * 4
                adrs.setdefault(t, []).append(a)
        if b is U:
            for i in range(0x200, sz - 8, 4):
                if b[i:i + 4] == b'\x04\xf0\x1f\xe5':
                    ven[base + i] = struct.unpack_from('<I', b, i + 4)[0]
    return calls, lits, ven, adrs

_p = SCR + '/index.pkl'
if os.path.exists(_p):
    CALLS, LITS, VEN, ADRS = pickle.load(open(_p, 'rb'))
else:
    CALLS, LITS, VEN, ADRS = _build(); pickle.dump((CALLS, LITS, VEN, ADRS), open(_p, 'wb'))
KVEN = {}
for v, t in VEN.items(): KVEN.setdefault(t, []).append(v)

def label(a):
    if a in VEN: return 'veneer->0x%08x' % VEN[a]
    s = cstr(a, 60) if img(a)[0] is not None else None
    if s and len(s) >= 4 and all(32 <= ord(c) < 127 for c in s): return repr(s)
    return ''

def find_str(s, whole=False):
    """addresses of byte string s (bytes) in both images"""
    out = []
    for b, base in ((U, UB), (K, KB)):
        i = b.find(s)
        while i >= 0:
            out.append(base + i); i = b.find(s, i + 1)
    return out

def words_eq(v):
    """aligned literal-pool words equal to v"""
    out = []; pat = struct.pack('<I', v)
    for b, base in ((U, UB), (K, KB)):
        i = b.find(pat)
        while i >= 0:
            if i % 4 == 0: out.append(base + i)
            i = b.find(pat, i + 1)
    return out

def xref_str(a):
    """code addresses loading address a via literal pool"""
    r = []
    for w in words_eq(a): r += LITS.get(w, [])
    r += ADRS.get(a, [])
    return sorted(r)

def callers(t):
    t &= ~1; r = list(CALLS.get(t, []))
    for v in KVEN.get(t | 1, []) + KVEN.get(t, []): r += CALLS.get(v, [])
    return sorted(r)

def func_start(a, back=0x3000):
    """walk back to nearest Thumb push {...,lr}"""
    a &= ~1; b, base = img(a)
    for x in range(a, a - back, -2):
        o = x - base; h = struct.unpack_from('<H', b, o)[0]
        if (h & 0xff00) == 0xb500: return x
        if h == 0xe92d and struct.unpack_from('<H', b, o + 2)[0] & 0x4000: return x
    return None

def strs_like(rx, img_sel='U', minlen=4):
    b, base = (U, UB) if img_sel == 'U' else (K, KB)
    out = []
    for m in re.finditer(rb'[\x20-\x7e]{%d,}' % minlen, b):
        if re.search(rx, m.group()): out.append((base + m.start(), m.group().decode()))
    return out

def func_strs(f, n=600):
    """strings referenced (ADR / literal) by code in [f, f+n*2) up to first pop pc"""
    out = []
    for i in dis(f, n):
        a = i.address
        for t in [t for t, xs in ADRS.items() if False]: pass
        if i.mnemonic.startswith('adr') or (i.mnemonic in ('addw', 'subw') and 'pc' in i.op_str):
            m = re.search(r'#(-?0x[0-9a-f]+|-?\d+)', i.op_str)
            if m:
                imm = int(m.group(1), 0)
                if i.mnemonic == 'subw': imm = -imm
                t = ((a + 4) & ~3) + imm; s = cstr(t, 90)
                if s and len(s) > 3: out.append((a, t, s))
        elif i.mnemonic.startswith('ldr') and '[pc' in i.op_str:
            m = re.search(r'#(0x[0-9a-f]+|\d+)\]', i.op_str)
            if m:
                t = ((a + 4) & ~3) + int(m.group(1), 0)
                try:
                    v = rd32(t)
                    if img(v)[0] is not None:
                        s = cstr(v, 90)
                        if s and len(s) > 3 and all(32 <= ord(c) < 127 for c in s[:8]): out.append((a, v, s))
                except Exception: pass
    return out
