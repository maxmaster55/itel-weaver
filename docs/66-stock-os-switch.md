# 66. Switching between WeaverOS (Linux) and the stock OS

Owner's request (2026-11-18): while Linux is not yet stable, keep the stock
OS on the phone; Settings in Linux switches to stock, and a setting in stock
switches back.

## Design: no install, one image, one choice file

The UserImg that the OTA writes is already **both systems**. It is the stock
UserImg, unchanged, plus the launcher blob that hands the phone to Linux
(docs/43 route B, `os/userimg/src/launch.c`). The launcher runs in stock's
`T_P_APP` on its UI updates and decides once per boot. Switching therefore
never writes flash: it is a file on the SD card and a restart.

| Step | What decides |
|---|---|
| first 8 s of boot (`WOS_STOCK_KEY_WINDOW_MS`) | key **0** held: stock this boot; key **1** held: Linux, choice file ignored |
| after 8 s | `E:\.weaveros\boot-stock` (Linux: `/sdcard/.weaveros/boot-stock`) present: stock |
| card not mounted yet | the launcher asks again on later updates, up to 20 s (`CARD_WAIT_MS`) |
| no card, or no file | Linux |

- **Linux to stock:** Settings > Operating system > Switch (OK twice). wtui
  (`apps/ossel.rs`) writes the choice file, syncs and runs `reboot`.
- **Stock to Linux:** dial `*#932837#` ("WEAVER") anywhere in stock. The
  launcher's key hook (`wos_entry_ext_signal`, which sees every key-down
  stock's UI task gets) follows the code. On the last `#` it deletes the
  choice file with stock's `SFS_DeleteFile` and calls `FW_POWER_RESET`, so the
  `#` never reaches stock's own code handling.
- **Escape hatches**, if stock misbehaves: take out the SD card (no file:
  Linux), or hold 1 while the phone starts.

State lives in `T_P_APP`'s entry-parameter word, because the blob has no
writable data: `TRIED_MARK` (hand-off attempted), `FORCE_MARK` ('WOSL', key 1),
or `STAY_BASE | n` ('STK' + progress through the code).

## Why not install a separate stock image

Writing the pure stock UserImg (`dump/backup-20261106-093440/user.bin`, sha
`efb33902…`) with `wota` works from Linux, but the way back would need stock
to rewrite the partition it is running from: stock demand-pages its UserImg
from that partition, so it cannot overwrite it safely. The combined image
avoids the problem and also keeps the switch instant.

## Size

The launcher is now built with `-Os` (it was 68 bytes over the blob limit at
`-O2`). Room left in the UserImg after this change: about 1.4 KB. The next
real growth of the image needs space taken out first; the biggest item is
the 2.1 MB xz copy of wtui kept as the no-card fallback.

## Status (2026-11-18)

- Image `1a18b31b` written by OTA (`wota verify` MATCH). Without a choice file
  the phone boots Linux as before (checked: wtui up, data up).
- Settings > Operating system shows on the phone (screenshot checked).
- **Not yet run on the phone:** the switch to stock, the stock boot from this
  combined image, the `*#932837#` code and stock's `SFS_*` calls (used by the
  old hosted build, never device-tested). Testing needs the owner, because
  stock has no USB shell: once in stock, only the code, the 1 key or the card
  bring Linux back.
- Open risk: stock may cache the deletion of the choice file and lose it at
  `FW_POWER_RESET`. If the phone comes back in stock after the code, dial it
  again or use the 1 key.
