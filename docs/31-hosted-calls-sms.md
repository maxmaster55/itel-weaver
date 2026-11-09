# Hosted WeaverOS with calls and SMS (2026-11-09)

The owner chose the hosted route (docs/29): the stock kernel and its radio
stack stay alive and WeaverOS is the only app, running inside the stock MMI
task `T_P_APP` (os/userimg/src/host.c). This round makes that build usable
on a flashed phone and wires in the radio. Nothing here is device-tested
yet; first image `user-calls-sms-362446bd.bin` (project files,
weaveros-builds/README-calls-sms.md has the owner's test list).

Build: `scripts/build-weaveros-host-cloud.sh` (rustup nightly + clang +
ld.lld, no Nix) or `scripts/build-weaveros-host.sh` (flake toolchain).
Checks: `src/re/fw_map_check.py --userimg user.bin` and
`src/re/userimg_align_check.py --own-lcd [--no-mem-hook]`.

## Own panel path (lcd_own.c)

Every hosted image after the census build went black on the phone while
the WeaverOS-only image (fpdoom's LCD code after the stock kernel) works.
`lcd_own.c` is that fpdoom code cut down to this panel (ST7789 on SPI1,
`--spi_mode 1`, 48 MHz) with all state in the heap (the blob has no
.data/.bss) and every wait bounded:

- At go-live host.c closes the stock gates, allocates a 32-byte aligned DMA
  buffer from the app pool and checks it is identity mapped (ATS1CPR). Then
  panel reset (always, as in the WeaverOS-only fix), SPI1 init, the ST7789
  init sequence and the LCDC set-up. If the buffer is not identity mapped
  the build falls back to the stock flush.
- A present copies the frame into the DMA buffer, re-sends RAMWR, cleans the
  D-cache range and starts the LCDC; the next present waits for it (60 ms
  bound). The LCDC interrupt bit stays off so a stock ISR never sees our
  frames; after 3 late frames in a row it switches to fpdoom's way (bit on).
- While live, both stock paths are dropped: the GUILCD flush and the
  ui_layer blit (the drop that made earlier builds black is now right,
  because the stock path no longer carries our frames).
- Stock's idle timer is held off with KEEP_AWAKE every 5 s. If stock still
  thinks the panel is asleep, host.c calls stock WAKE and then re-runs our
  init, since stock's driver leaves the panel in its own settings.
- WeaverOS's own sleep now switches the backlight off (it was forced on
  every second) and idles at one frame a second.
- Counters on Settings > Signal census: `lcd own: init N frames N to A/B`.

## Radio (stock getters, signals)

| What | Address | Notes |
| --- | --- | --- |
| Signal bars | `0x882ED71B(sim)` | 0..5, what the stock status bar shows |
| plmn_status | `0x883850CD(sim)` | 1, 2, 3 = in service; 4..7 emergency only |
| SIM status | `0x88385729(sim)` | 0 ready, 7 no SIM, 8 not read yet |
| Radio on | `0x88389861(sim)` | s_ps_ready |
| Operator name | `0x883004FD(sim, {u16 *buf; u16 len}*, 0)` | UCS2, len in chars |

The first three are what the stock status-bar builder `0x882EC5E4` calls.
Read once a second (the name every 5 s) in `MocorPhone::refresh_radio`.
Calls still go through the stock call app (`MMIAPICC_MakeCall`,
`MMICC_AnswerCall`, `MMIAPICC_HangUpCall`), which keeps the earpiece, mic
and ringtone; its windows exist but are never drawn.

## SMS

Send: the path stock ATC `+CMGS` uses, without ATC. `sms_submit_pdus`
(sms_codec.rs, unit-tested) builds SMS-SUBMIT TPDUs: GSM 7-bit or UCS2,
concatenated with an 8-bit reference when long (153 septets / 67 units per
part, at most 9). `wos_sms_send_pdu` (glue.c) re-encodes the SIM's cached
SMSC (`0x880D9AA4`) as `{u16 len; toa; bcd}` and calls `0x8838A9F4(sim,
smsc, tpdu256, 0)`. The network result comes back as `0xA1C5` (u32 result
at +0x10), shown as "Message sent." / "Message not sent.".

Receive: on `0xA1C8` WeaverOS reads the sender (`0x88B2D440` BCD to ASCII
from +0xD4/+0xDC/+0xE4) and decodes the user data with stock's decoder
`0x88080D14` (unpacked bytes at out+0x8E, length at out+0x8D; alphabet at
sig+0x1A0: 0 GSM, 1 8-bit, 2 UCS2). The signal is still forwarded: stock
stores the message and plays its tone. No ack is needed (ATC's `+CNMA` is
the only ack path and is never used). WeaverOS keeps this boot's messages
in RAM; reading stock's stored messages back is a later step.

## Power, battery, clock

- Power off / restart (hold the red key, or Settings > Power): radio off for
  both SIMs (`0x88389AB7`), the stock 2 s wait, save the power-off time
  (`0x88362CA9`), stock's pre-shutdown pair (`0x88B2FF99`, `0x88B2F119(0)`),
  then kernel `POWER_PowerOff` (veneer `0x880D9DC8`) or reset
  (`0x8838BAC4`). Stock's power-off window and animation are skipped.
- Battery: kernel charge manager (veneer `0x8838BB44`): percent at +0x10,
  state at +0 (1..5 charging), mV at +0xC.
- Clock: `TM_GetSysDate/Time` (veneers `0x880DA1C0`, `0x880DA1B8`; date
  `{u8 mday; u8 mon; u16 year; u8 wday}`, time `{u8 sec; u8 min; u8 hour}`),
  set through `TM_SetSysDate/Time` (`0x88604CB8`, `0x88604CC0`, by value).

## SIM PIN / PUK

On `0xA10D` (SIM asks for a code; PIN number at +0x10, PUK flag at +0x14,
SIM at +0x18) WeaverOS opens its own PIN screen (4-8 digits, or an 8-digit
PUK then a new PIN). The answer goes through stock's PIN response veneer
`0x88604C08(sim, op, pin_num, MN_BLOCK *pin, MN_BLOCK *new_pin)`, with
`MN_BLOCK = {u16 len; u8 digits[100]}`; op 0 verify (assumed from the MN
enum), 4 unblock. A wrong code brings a new `0xA10D`; `0xA10E` (SIM ready)
closes the screen. "Later" leaves the screen; the phone then works for
emergency calls only. Not device-tested; if it misbehaves, remove the SIM
PIN with another phone.

## Device result 362446bd and the ESD fix (2026-11-09)

Owner: WeaverOS appeared over the stock screen, the picture glitched and the
phone stopped responding. Finding: stock's mainapp.c runs an LCD "ESD" check
from its own task (`esd_TASK`, created at `0x8805FA60`). A 2 s period timer
(`ESD_TIMER`, handle at `0x81C24334`, callback `0x8805F9F8`) posts to it; the
task calls the kernel check (veneer `0x880D9510`) and, on failure, a full MMK
repaint (`0x88B32AA6`). That path reaches the panel outside every gate
(GUILCD, ui_layer, P_APP), and with our SPI/LCDC set-up its read fails, so
its recovery puts stock's panel set-up and picture back.

Fix (image after 35d48afa):
- `esd_hold`: while our panel path is live, the ESD timer is stopped
  (`SCI_IsTimerActive`/`SCI_DeactiveTimer`, every pass because stock's wake
  may restart it); hand-back restarts it.
- Self-repair: our LCDC set-up carries a marker in `bg_color`; if the marker
  or the LCDC→SPI routing is gone, the next frame re-inits the panel path.
- Hand-back restores stock's saved SPI1/LCDC registers (and SPI clock).
- A Rust panic on our panel path paints "WEAVEROS PANIC <file:line>" and
  holds it; any key after 3 s hands back to stock.
- Diag strip at the top-left of every frame:
  `F` frames, `T` timeouts/frame timeouts, `I` inits, `R` repairs, `W` stock
  wakes, `E` ESD timer stops, `K` keys. If K rises when keys are pressed the
  phone is alive; R or W rising means stock still re-programs the panel.

`userimg_align_check.py --own-lcd` now checks that the ESD timer is stopped
and that a re-programmed LCDC is repaired.

## Known gaps

- Stock's start-up UI shows for ~13 s before WeaverOS takes over.
- The SIM PIN op value for verify (0) is not device-confirmed.
- The inbox is this boot's messages only; no call log yet.
- Holding * and # hands back to stock, whose screen may look wrong after our
  panel set-up until a restart.
