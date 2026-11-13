# SD card, RTC and battery in the WeaverOS-only build (2026-11-09)

The standalone build (docs/28) runs with the stock kernel stopped, so the SD
card, the clock and the battery are driven bare-metal. Nothing here was
tested on the phone yet; every wait is bounded and failures show as "--" or
as an on-screen reason.

## SD card: "card does not contain a supported filesystem"

That text is FatFs `FR_NO_FILESYSTEM`: the card answered and sectors were
read, but no FAT/exFAT volume was found. Changes:

- `FF_LBA64 = 1` (os/vendor/fatfs/ffconf.h): GPT-partitioned cards (what
  Linux disk tools often make) are now read. Before, the protective MBR
  (type 0xEE) made every GPT card fail with exactly this error.
- SDIO DMA (os/vendor/fpdoom/ums9117/sdio.c): the buffer's cache lines are
  dropped again after the transfer (the A7 can refill them speculatively),
  and the bounce buffer is 512-aligned (no shared cache line, never across
  the 4 KiB SDMA boundary).
- If the card answers but will not mount, os/phone/storage.c sets it up
  again at 12 MHz without high speed, then on the 1-bit bus.
- The Files error now carries what the reader saw, e.g.
  `OCR c0ff8000 4-bit HS, fast; sector 0 55aa, part type 0c at 8192, oem '...'; vbr 55aa 'MSDOS5.0'`.
  `part type ee` = GPT; `no sig` = data read is not a disk; `stage N` = the
  SD command N failed.
- Opening /sdcard re-probes an unmounted card (at most every 3 s).
- Host test (os/phone/tests/test-storage.sh) now also runs FAT16, FAT32
  and exFAT behind a GPT.

## RTC (os/phone/pmic.c)

From the stock KernelImg (RTC_GetTime at 0x80f4ee02) and Linux
rtc-sc27xx.c; ADI address = 0x40608000 + Linux offset.

| Register | Address | Use |
|---|---|---|
| SEC, MIN, HOUR, DAY | 0x40608200/04/08/0c | counters (masks 0x3f, 0x3f, 0x1f, 0xffff) |
| *_UPD | 0x40608210/14/18/1c | new value |
| INT_RAW / INT_CLR | 0x40608234 / 0x40608238 | bits 8..11 = update done |

Reads are taken twice and must match. The day counter's epoch is not
proven: the stock date check works from 1980, Linux from 1970. WeaverOS
tries 1980, 1970, 2000 and takes the one that gives a year in 2024..2033,
then keeps writing in that epoch. If none fits, the build time is used.
The window is 10 years because the candidates are at least 10 years apart:
the earlier 2024..2040 window read a 1970 counter as 1980 and gave a date
10 years ahead (Codex review, 2026-11-13). The Linux driver
(ums9117-pmic.c) uses the same window.
Setting the time in Settings writes the RTC.

## Battery (os/phone/pmic.c)

- ADC: CTL 0x40608404, CH_CFG 0x40608408 (channel 5 = VBAT, scale 3 in
  bits 10:9), DATA 0x40608450, INT_CLR 0x40608458, INT_RAW 0x40608460.
  Stock read routine 0x81042ae6.
- Calibration: PMIC efuse block 0x12 (stock 0x81042a0e): raw at 4200 mV =
  (b0+728)*4, at 3600 mV = (b1+605)*4.
- Charger present: 0x40608e14 bit 3 (stock 0x80ea0070, "ANA_CHGR_STATUS").
- Median of three conversions, sampled every 10 s, smoothed; a generic
  Li-ion curve gives the percentage. Readings outside 2800..4600 mV are
  treated as unreadable.

Open questions for the device: the ADC scale (stock sets it by a table
we did not trace; Linux uses 3 for channel 5) and the CTL mode bits (stock
left the ADC initialised, we only set enable). If the percentage is wrong,
these are the first suspects.

## Other changes

- The bottom-left counters overlay in the standalone build is now only in
  a `-DWOS_DIAG` build; without it the panel refreshes only on changes.

## Still missing (hardware audit)

Audio (tones, ringtone, media), vibration motor, keypad backlight, FM and
headset detect have no bare-metal driver yet. Audio is the largest job
(PMIC codec + VBC + DMA). Calls/SMS need the hosted build (docs/29).
