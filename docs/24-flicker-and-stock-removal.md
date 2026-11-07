# Stock UI flicker and removing the stock MMI (2026-11-07)

Desk analysis from the repository only. No firmware binaries were available
in this session, so nothing here was disassembled or device-tested.

## Owner report

After flashing the hosted image to the phone, WeaverOS runs and draws, but the
stock itel UI keeps showing through and the screen flickers between the two.

## Likely causes, most likely first

1. **The flush gate only covers four call sites, and only on P_APP.**
   `lcd_gate` patches the four `BL 0x882baa14` GUILCD sites
   (`0x882BAE1C/30/86/9C`, `src/re/userimg_patch_plan.py`). Any other route to
   `LCD_InvalidateRect` (`0x80EAA149`) or the layer blend `0x80fb83cd` is not
   gated. Inside the gate, `host()` returns NULL unless the current ThreadX
   thread is P_APP, so a GUILCD flush from any other task or a timer falls
   through to `STOCK_LCD` and reaches the panel.
2. **Stock still draws into the same main buffer.** `STOCK_UPDATE` runs first on
   every pass and writes into `LCD_GetMainBuffer()`. `present()` only overwrites
   it when WeaverOS's frame changed, on a forced wake, or every second. Any
   ungated flush in between shows stock pixels.
3. **The wake path.** `WAKE()` (`0x88b2f3e9`) performs a stock redraw. If that
   redraw uses an ungated path, every idle-timer sleep/wake shows stock.
4. Tearing between an asynchronous DMA and the next `STOCK_UPDATE` (lower
   likelihood; the symptom is stock showing, not bands).

## Candidate fixes (need the firmware first)

- A. Re-present WeaverOS's frame after every pass on which stock drew.
- B. Give stock a private dummy buffer behind `LCD_GetMainBuffer`; only safe if
  no stock code caches the buffer pointer.
- C. Gate `LCD_InvalidateRect` callers beyond the four sites (UserImg callers
  only; KernelImg is never patched).
- D. Make the gate thread-independent (needs a writable "live" word reachable
  from every thread; the blob has no `.data`/`.bss`).
- Not viable: skipping `STOCK_UPDATE` (proven black screen, docs/22).

Facts to read from the backup: all xrefs to `0x882baa14`, `0x80fb83cd` and
`0x80EAA149`; which threads call them; whether `LCD_InvalidateRect` waits for
its DMA; whether status bar/softkey layers flush outside `0x882baa14`.
On the phone: count gate pass-throughs where `host()` is NULL, with caller
`lr` and thread id.

## Removing the stock MMI, keeping only the kernel

"Removing" means **not calling** stock UI code, not deleting or relinking it:
the kernel holds ~322 veneers into UserImg plus the T_P_APP entry, stock RW/ZI
lives in kernel RAM, and pages never called are never faulted in, so shrinking
stock gains nothing. KernelImg is never modified.

Stock pieces WeaverOS still depends on: the P_APP task loop, `STOCK_UPDATE`
(display path setup), signal dispatch (modem/CC/SMS/PDP state), the idle and
backlight MMI functions (`WAKE`, `KEEP_AWAKE`, `LCD_ON`), the call MMI APIs
and stock audio. Pure UI that can stop being called: stock drawing, applets,
idle screen and the stock key handler (keys are already swallowed).

Order, lowest risk first:
1. Battery and RTC through kernel APIs (`CHGMNG_GetModuleInfo` `0x80ea8073`,
   `TM_GetSysTime` `0x8127e5cf`).
2. WeaverOS owns idle/backlight; find and stop stock's idle timer
   (started at `0x88b2fd1a`).
3. Call `STOCK_UPDATE` only as much as the display path needs.
4. Calls and SMS through kernel `CC_*` / `MNSMS_*` with a WeaverOS PS-signal
   layer; until then, keep forwarding every `APP_MN_*` signal to stock.
5. Audio, then NV storage (no kernel NV API is recorded yet).

Every stage keeps the `*`+`#` and panic hand-back to stock.
