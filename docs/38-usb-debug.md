# USB debug link (2026-11-10)

The phone's own USB cable, used as a live debug channel to WeaverOS. Until
now the only diagnostics were counters drawn on the screen and read from
photos. The link has two halves:

- phone: `os/usbdbg/` (one driver for both builds);
- PC: `src/dumper/itel_debug.py` (Linux one-file build:
  `python3 src/dumper/build.py --tool debug --no-loaders`).

## What the PC can do

| command | what it does |
|---|---|
| `itel-debug info` | protocol, build (hosted / weaveros-only), uptime, screen size |
| `itel-debug stats` | every counter once (`name value` lines) |
| `itel-debug watch [-i 1] [-o file]` | counters every second, changed ones marked `*`, plus new log lines |
| `itel-debug log [-f]` | the 16 KB log ring (tick-stamped lines) |
| `itel-debug peek ADDR [LEN] [-w 1/2/4]` | memory / register hex dump |
| `itel-debug poke ADDR VALUE [-w 4]` | write one value |
| `itel-debug screenshot [file.png]` | what the panel shows (hosted own path: the DMA buffer, strip included) |
| `itel-debug key ok up 5 ...` | press keys (stock key codes, as in `key_of`) |
| `itel-debug census` | the stock signal census (hosted) |
| `itel-debug udev` | prints the udev rule so no sudo is needed |

Peek/poke are limited to RAM (0x80000000-0x84000000) and the peripheral
windows 0x20xxxxxx, 0x40xxxxxx, 0x70xxxxxx. A read of a hole inside a window
can still fault: stay on known registers.

## Phone side

Feeding it:

- hosted C (UI task): `wos_log("fmt %u %08x %s", ...)`; Rust `log()` lines
  and panic text arrive automatically (`wos_c_log`, `wos_c_fault`);
- counters: add a `wos_dbg_put(o, end, "name", value)` line to
  `wos_dbg_port_stats` (host.c, or os/phone/usbdbg_link.c).

How it drives the controller (`usbdbg_musb.c`):

- The controller is a Mentor MUSB core at `0x20200000` (the registers
  fpdoom's `ums9117/usbio.c` uses; layout as in Linux `drivers/usb/musb`).
- **Polled, PIO only.** INTRUSBE/INTRTXE/INTRRXE stay 0, so the core never
  raises its IRQ and the stock USB ISR never runs (the lesson of the LCDC
  interrupt freeze). DMAREQENAB is cleared on every endpoint.
- It starts only while the charger bit says a cable is in
  (`0x40608e14` bit 3, docs/30). It then takes the port: interrupts off,
  soft-disconnect for 300 ms, reconnect as **1782:4d57 "WeaverOS USB
  debug"**, one vendor interface, bulk OUT 0x06 / IN 0x85 (fpdoom's endpoints
  and FIFO layout). High speed 512-byte packets, full speed 64.
- Every 500 ms it checks nobody re-enabled interrupts or dropped it off the
  bus (the stock USB service could, on a re-plug); if so it counts a steal
  (`usb.steals`) and takes the port again.
- Hosted: polled from its own 10 ms SCI period timer, so `stats`, `peek` and
  `log` keep answering when the UI task hangs. Keys are queued and handed to
  WeaverOS on the UI task. The link stays up after a hand-back to stock.
- WeaverOS-only: polled on every spin of the main loop, and after a panic or
  CPU exception from the halt loop, so the crash text and memory can still be
  read.

The diag strip shows `U<n>`: 0 no cable seen, 1 taking the port (off the
bus), 2 on the bus waiting for the PC, 3 configured, 4 talking. The
WeaverOS-only `-DWOS_DIAG` overlay shows the same digit bottom-right.

## Protocol

Request `'W' 'D' cmd seq len16 0 0 payload`, answer `'w' 'd' cmd seq len16
status 0 payload`, little endian, one request at a time (the phone NAKs the
next until the answer is out; an answer the PC never reads is dropped after
3 s). Commands and payloads are in `os/usbdbg/usbdbg.h`.

## Tests

`python3 -m unittest src/dumper/test_itel_debug.py` builds the real phone
code (`usbdbg_proto.c`, `usbdbg_musb.c`) against a register-level MUSB model
(`os/usbdbg/tests/musb_sim.c`) and runs the real host tool over it:
enumeration at both speeds, every command, log ring wrap, ZLP, a steal, cable
out and back. The model catches the SET_ADDRESS ordering bug a review found
(INTRTX bit 0 latches on SETUP; the driver now clears it first).

`python3 src/re/usbdbg_emu.py <host.elf>` (needs unicorn) runs the same
checks against the **compiled hosted blob**: the ARM Thumb-2 code clang made
for the phone, polled from its real `wos_usb_poll` entry, with the register
model behind the USB page. It also fails on any unaligned access (SCTLR.A),
any access outside blob/RAM/USB, and any call into stock code except
GET_TICK, and prints the cost of one poll. Result for the 5131ad4f code:
all pass, longest 10 ms poll 21.6k instructions at high speed (~0.1 ms).

## First device result (2026-11-10)

Hosted image `cd98d39e`, cable in: strip `... U0`, the PC found nothing. U0
means the link never left OFF: either the charger bit (`0x40608e14` bit 3,
docs/30, never verified on the phone) does not see the cable under stock, or
the poll timer never ran. Next image (`HOST_CFLAGS=-DWOS_USB_FORCE`) takes the
port regardless of the charger bit and draws a second strip line:
`C<charger register hex> V<cable> P<polls> S<steals> Q<requests>`. P rising
means the timer runs; C with and without the cable gives the real bit.

## Second device result (2026-11-10)

Force image `7516409a`: "the phone disconnects every time I connect the USB
cable". Best reading: a tug of war. On plug-in the stock USB service sets the
controller up again, our 500 ms check saw it as a steal and took the port
back (300 ms off the bus), stock reacted again, and so on. The link no longer fights:

- cable detection comes from the controller (DEVCTL VBUS level, or stock
  already has an address) when the charger bit says no;
- after the cable goes in we wait 4 s, so stock's plug-in handling finishes
  first;
- a steal backs off 2, 4, 8 s; after 4 steals the port is left to stock
  until the cable is re-plugged (`usb.gave_up`, strip `G1`);
- every take, steal (with the reason bits), bus reset and configuration is a
  line in the log ring, so `itel-debug log` shows the story;
- (review, PR #36) giving up or a cable-out hands the port back: stock's
  interrupt enables and connect bits from the last take are restored (only if
  stock has not set them up itself), so stock enumerates again;
- cable-out needs 1 s without VBUS, and is only believed from DEVCTL once
  DEVCTL has shown VBUS at all; if it never does on this core, the link keeps
  the port rather than flap;
- log lines reserve ring space with IRQs masked for a few instructions (not
  ldrex/strex), and long text is split into 200-byte lines (timer stack).

Strip line 2 is now `C<charger> D<DEVCTL> P<polls> S<steals>R<reason>
G<gave up> Q<requests>`. Reason bits: 1 interrupts re-enabled, 2 dropped off
the bus, 4 endpoint re-programmed, 8 DMA re-enabled.

## If the phone itself resets on plug-in (offline reading, 2026-11-10)

"Disconnects" can mean two things, and the next run should say which: the
PC sees the device come and go (the tug of war above, fixed by #35/#36), or
the phone reboots (boot logo again). Ways our takeover could crash stock's
plug-in path, most likely first:

1. **Stock's own DMA left waiting.** Stock's mass-storage service runs bulk
   transfers on the Unisoc USB DMA (0x20201be0 + ch*32). `take()` clears
   DMAREQENAB, so a channel stock started never completes; if stock waits on
   it with a timeout that asserts, the phone resets. The 4 s settle makes it
   unlikely that this happens mid-transfer on plug-in, but a PC that mounts
   the stock drive keeps transferring. Check: `usb.steals`/strip R in a run
   where the PC has no stock driver bound.
2. **Register access while the controller is in reset or unclocked.** On
   plug-in stock powers the PHY and may reset the core; an AHB read in that
   window can stall the bus until the watchdog fires. The cable check reads
   DEVCTL/FADDR/POWER every 10 ms. Not seen without a cable (the force image
   ran for minutes), so only the plug-in window is suspect.
3. **Stock's USB state machine asserting.** Reading INTRUSB/INTRTX/INTRRX
   clears events stock was about to handle (reset, connect); a stock driver
   that asserts on an impossible state would reset. Taking the port only
   after 4 s and backing off on steals keeps us out of that window.

What to send back if it resets: does it reach the WeaverOS screen again,
the strip line 2 values just before the plug-in (`D`, `S`, `R`, `G`), and
whether the PC had mounted the stock drive. If (1) or (2) turn out real,
the fix is to stay passive (never touch the core) until the PC has stopped
talking to stock for a few seconds, which `usb.steals` reason bits can tell.

## Unknowns (need the phone)

- Whether `POWER.SOFTCONN` really disconnects on this chip. If the PC still
  shows 1782:4d01 (stock mass storage) after ~20 s, unplug and replug.
- Whether the controller is clocked in the WeaverOS-only build when the
  cable was plugged in after boot (stock powers USB on plug-in). Plug the
  cable in before power-on there.
- Whether PIO through the endpoint FIFOs works on this Unisoc variant
  (fpdoom only uses PIO on EP0, DMA for bulk). If `usb.state` reaches 3 but
  requests time out, this is the suspect.

## The MUSB clock gate (2026-11-13)

Stock turns the MUSB AHB clock off on unplug: `sub_80f40e82` clears
INTRUSBE (`0x2020000b`) and calls `sub_80f4f082(0)`, which writes `0x10`
to `0x20e02000` (AHB_EB clear, bit 4 = USB). Plug-in calls it with 1
(`0x20e01000`). Any MUSB access while bit 4 is clear aborts, which fits the
2026-11-11 crashes on cable removal. Now:

- `usbdbg_musb.c` checks AHB_EB bit 4 before every poll and releases the
  link without touching the core when it is clear.
- The debug port's peek/poke refuses `0x20200000..` (USB) and
  `0x20800000..` (LCDC) while their AHB_EB bits (0x10, 0x800) are clear.
- `lcd_own.c` re-enables LCDC (AHB 0x800) and SPI1 (APB 0x200) before
  saving or restoring their registers, and treats a gated LCDC as "not
  intact" (`fail_why = 5`) instead of reading it.

Checked: `test_itel_debug` (new `test_ahb_clock_gated_unplug`) and
`src/re/usbdbg_emu.py` on the built host.elf, at both speeds. Not yet on the
phone. Stock's bring-up after that: reset pulse `0x70` on `0x20e01004`/
`0x20e02004`, then `0x402e10b0 = 0x800`; a Linux gadget driver needs the
same.
