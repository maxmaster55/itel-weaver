#!/usr/bin/env python3
"""Read-only map of the phone's stock UserImg (docs/boot-flash-recovery.md, Phase 1).

Usage:
  userimg_map.py USER_BIN callers ADDR...   BL/BLX sites and pc-relative refs to ADDR
  userimg_map.py USER_BIN strings ADDR...   strings a function references (name hints)
  userimg_map.py USER_BIN kids ADDR         direct BL/BLX callees of a function
  userimg_map.py USER_BIN apptable          the PS-signal routing table (0x886e1d78)
  userimg_map.py USER_BIN apptask           APP_Task power-on switch and init calls

Needs capstone (pip install capstone). File offset 0 is 0x88000000. The
addresses are for the phone build (sha256 efb33902...e8cf) only.
"""
import struct, sys
import capstone

B = 0x88000000
APP_TASK = 0x88A5FDEE
APP_TABLE = 0x886E1D78
APP_TABLE_N = 0xE4          # 0x88023d30 returns 228
POWERON_TBB = 0x88A5FE80


class Img:
    def __init__(self, path):
        self.u = open(path, 'rb').read()
        self.n = struct.unpack_from('<I', self.u, 0x30)[0]
        self.md = capstone.Cs(capstone.CS_ARCH_ARM, capstone.CS_MODE_THUMB)
        self._calls = self._refs = None

    def u32(self, a):
        o = a - B
        return struct.unpack_from('<I', self.u, o)[0] if 0 <= o <= len(self.u) - 4 else None

    def h(self, a):
        o = a - B
        return self.u[o] | (self.u[o + 1] << 8)

    def cstr(self, a):
        o = a - B
        if not 0 <= o < len(self.u):
            return None
        e = self.u.find(b'\0', o, o + 160)
        s = self.u[o:e] if e > 0 else b''
        return s.decode() if len(s) >= 3 and all(32 <= c < 127 for c in s) else None

    def scan(self):
        if self._calls is not None:
            return
        calls, refs, U, N = {}, {}, self.u, self.n

        def add(d, t, s):
            d.setdefault(t, []).append(s)
        for i in range(0x200, N - 4, 2):
            h1 = U[i] | (U[i + 1] << 8)
            h2 = U[i + 2] | (U[i + 3] << 8)
            pc = B + i
            al = (pc + 4) & ~3
            if (h1 & 0xF800) == 0xF000 and (h2 & 0xD000) in (0xD000, 0xC000):
                S = (h1 >> 10) & 1
                I1 = 1 - (((h2 >> 13) & 1) ^ S)
                I2 = 1 - (((h2 >> 11) & 1) ^ S)
                off = (S << 24) | (I1 << 23) | (I2 << 22) | ((h1 & 0x3FF) << 12) | ((h2 & 0x7FF) << 1)
                if S:
                    off -= 1 << 25
                t = pc + 4 + off
                if not h2 & 0x1000:
                    t &= ~3
                add(calls, t, pc)
            elif (h1 & 0xF800) == 0xA000:
                add(refs, al + ((h1 & 0xFF) << 2), pc)
            elif (h1 & 0xF800) == 0x4800:
                v = self.u32(al + ((h1 & 0xFF) << 2))
                if v is not None:
                    add(refs, v & ~1, pc)
            elif (h1 & 0xFBFF) in (0xF2AF, 0xF20F) and not h2 & 0x8000:
                imm = ((h1 >> 10) & 1) << 11 | ((h2 >> 12) & 7) << 8 | (h2 & 0xFF)
                add(refs, al - imm if (h1 & 0xFBFF) == 0xF2AF else al + imm, pc)
            elif (h1 & 0xFF7F) == 0xF85F:
                imm = h2 & 0xFFF
                v = self.u32(al + imm if h1 & 0x80 else al - imm)
                if v is not None:
                    add(refs, v & ~1, pc)
        self._calls, self._refs = calls, refs
        self._site2t = {}
        for t, ss in refs.items():
            for s in ss:
                self._site2t.setdefault(s, []).append(t)

    def fend(self, fn, maxn=1500):
        o, n, last = fn - B, 0, fn
        for i in self.md.disasm(self.u[o:o + maxn * 4], fn):
            n += 1
            last = i.address + i.size
            if i.mnemonic.startswith('pop') and 'pc' in i.op_str and n > 2:
                nx = self.h(last)
                if (nx & 0xFF00) == 0xB500 or nx == 0xE92D:
                    break
            if n >= maxn:
                break
        return last

    def strings(self, fn):
        self.scan()
        out = []
        for pc in range(fn, self.fend(fn), 2):
            for t in self._site2t.get(pc, []):
                s = self.cstr(t)
                if s and s not in out:
                    out.append(s)
        return out

    def kids(self, fn):
        o, e = fn - B, self.fend(fn)
        return [int(i.op_str[1:], 16) for i in self.md.disasm(self.u[o:e - B], fn)
                if i.mnemonic in ('bl', 'blx') and i.op_str.startswith('#')]

    def callers(self, a):
        self.scan()
        return self._calls.get(a & ~1, []), self._refs.get(a & ~1, [])


def label(img, fn):
    s = img.strings(fn & ~1)
    return '; '.join(x[:60] for x in s[:2])


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    img, cmd, args = Img(sys.argv[1]), sys.argv[2], sys.argv[3:]
    if cmd == 'callers':
        for a in args:
            c, r = img.callers(int(a, 16))
            print(a, 'BL:', ' '.join(hex(x) for x in c), '| refs:', ' '.join(hex(x) for x in r))
    elif cmd == 'strings':
        for a in args:
            print(a, img.strings(int(a, 16) & ~1))
    elif cmd == 'kids':
        for k in img.kids(int(args[0], 16) & ~1):
            print(hex(k), label(img, k))
    elif cmd == 'apptable':
        apps = {}
        for k in range(APP_TABLE_N):
            lo, hi, p = struct.unpack_from('<HHI', img.u, APP_TABLE - B + 8 * k)
            apps.setdefault(p, []).append((lo, hi))
        for p, rs in sorted(apps.items(), key=lambda x: -len(x[1])):
            print(f'app {p:#x}: {len(rs)} ranges:', ' '.join(
                f'{a:#x}' if a == b else f'{a:#x}-{b:#x}' for a, b in rs))
    elif cmd == 'apptask':
        tb = POWERON_TBB + 4
        for r in range(6):
            print(f'power-on reason {r}: case at {tb + 2 * img.u[tb - B + r]:#x}')
        for k in img.kids(APP_TASK):
            print(hex(k), label(img, k))
    else:
        sys.exit(__doc__)


if __name__ == '__main__':
    main()
