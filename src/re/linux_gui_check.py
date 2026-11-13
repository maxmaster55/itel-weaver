#!/usr/bin/env python3
"""Drive the WeaverOS Linux GUI (os/linux/gui) with fake keypad events.

    python3 src/re/linux_gui_check.py BINARY OUT_DIR [--qemu qemu-arm-static]

BINARY is the weaveros program (a host build, or the armv7 one under
qemu-arm). The screen is a plain file, the keypad a FIFO of struct
input_event records, written with the keypad driver's Linux key codes.
Writes home.png, apps.png, power.png, confirm.png to OUT_DIR and checks:
  1. the program draws (the screen is not blank after the boot animation);
  2. a key changes the screen (OK opens the apps);
  3. holding the red key opens Power, which offers Terminal;
  4. picking Terminal ends the program with status 0 (getty-loop then
     starts the text shell).
"""
import os
import struct
import subprocess
import sys
import tempfile
import time

from PIL import Image

binary, out = sys.argv[1], sys.argv[2]
qemu = sys.argv[sys.argv.index('--qemu') + 1] if '--qemu' in sys.argv else None
# struct timeval is two longs: 8 bytes each on a 64-bit host, 4 on armv7
long_fmt = 'i' if qemu else 'q'
os.makedirs(out, exist_ok=True)
W, H = 240, 320
tmp = tempfile.mkdtemp()
fb, fifo, root = f'{tmp}/fb', f'{tmp}/kbd', f'{tmp}/sd'
open(fb, 'wb').write(bytes(W * H * 2))
os.mkfifo(fifo)
os.mkdir(root)
os.makedirs(f'{root}/notes')
open(f'{root}/notes/hello.txt', 'w').write('hello from Linux\n')

KEY = dict(up=103, down=108, left=105, right=106, ok=28, l=14, r=57, call=15, end=1, star=55, hash=0x20b)
cmd = ([qemu] if qemu else []) + [binary, '--fb', fb, '--input', fifo, '--tty', 'none',
                                   '--root', root, '--prefs', f'{tmp}/prefs', '--exit-after', '60000']
p = subprocess.Popen(cmd, stderr=subprocess.PIPE, text=True)
kbd = open(fifo, 'wb', buffering=0)


def ev(code, value):
    return struct.pack('<' + long_fmt * 2 + 'HHi', 0, 0, 1, code, value) + struct.pack('<' + long_fmt * 2 + 'HHi', 0, 0, 0, 0, 0)


def press(k, hold=0.08):
    try:
        kbd.write(ev(KEY[k], 1))
        time.sleep(hold)
        kbd.write(ev(KEY[k], 0))
    except BrokenPipeError:     # the program already left (Terminal)
        pass
    time.sleep(0.6)


def snap(name):
    raw = open(fb, 'rb').read()
    px = struct.unpack(f'<{W * H}H', raw)
    im = Image.new('RGB', (W, H))
    im.putdata([((v >> 11) << 3, (v >> 5 & 63) << 2, (v & 31) << 3) for v in px])
    im.save(f'{out}/{name}.png')
    return raw


ok = True


def check(c, what):
    global ok
    print(('PASS ' if c else 'FAIL ') + what)
    ok &= bool(c)


time.sleep(6 if qemu else 4.5)       # boot animation
home = snap('home')
check(len(set(home)) > 2, 'home screen drawn')
press('ok')
apps = snap('apps')
check(apps != home, 'OK changed the screen (apps)')
press('end', hold=1.6)                # hold red (from an app; on home a red
                                      # press sleeps first): Power
power = snap('power')
check(power != home, 'holding red opened Power')
press('down')
press('down')
press('ok')
snap('confirm')
press('ok')
try:
    rc = p.wait(10)
except subprocess.TimeoutExpired:
    p.kill()
    rc = None
err = p.stderr.read()
print(err.strip())
check(rc == 0 and 'to the terminal' in err, f'Terminal ended the program (status {rc})')
sys.exit(0 if ok else 1)
