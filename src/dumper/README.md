# itel-dump: copy user.bin off the phone

`itel-dump` is one program that copies the phone's **UserImg** partition
(`user.bin`) to your computer. WeaverOS patch addresses (the stock UI flicker
fix in `ui_layer.c`) must come from this file, because the public stock
firmware is a different build.

**It only reads.** The program has no write, erase or repartition code. It
loads the stock loaders (FDL1, FDL2) into the phone's RAM, reads the
partition and stops. The phone's flash is left as it was.

## Get it

- **Windows:** `itel-dump-windows.exe`
- **Linux:** `itel-dump-linux`

Both come from the **itel-dump** GitHub Actions workflow: open the latest run,
then download the artifact under *Artifacts*. The stock loaders are built in,
so no other files are needed. If they are missing, the program finds
`fdl1.bin`/`fdl2.bin`, `stock.pac` or the stock `.zip` next to it, in
`work/loaders/` or `firmware/` of an itel-weaver checkout, or downloads the
stock zip (21 MB) once and checks its sha256.

## Windows: one-time driver setup

Windows needs a driver for the phone's download port (USB ID `1782:4D00`).
Use **one** of these:

1. **WinUSB with Zadig (recommended).** Download Zadig from
   <https://zadig.akeo.ie>. You don't need the phone plugged in:
   - *Device → Create New Device*.
   - Name it `Unisoc download`, set USB ID to `1782` and `4D00`, and leave
     the third box empty.
   - Pick **WinUSB** as the driver, then click *Install Driver*.
2. **The Unisoc/Spreadtrum driver** (the one the SPD Upgrade Tool uses). The
   phone then shows up as a COM port, which `itel-dump` also supports.

## Linux

Run it with `sudo`, or add this udev rule once so you don't need `sudo`
(on NixOS use `services.udev.extraRules`):

```
SUBSYSTEMS=="usb", ATTRS{idVendor}=="1782", ATTRS{idProduct}=="4d00", MODE="0666", TAG+="uaccess"
```

```sh
chmod +x itel-dump-linux
sudo ./itel-dump-linux
```

## Steps

1. Turn the phone **off** and unplug it.
2. Start `itel-dump`. On Windows you can double-click the `.exe`.
3. When it says so, **hold the `*` key and plug in the USB cable**. Keep
   holding `*` until it prints `download mode`.
4. It reboots the phone into download mode, loads the loaders into RAM and
   reads about 17.5 MB. This takes about a minute.
5. When it prints `DONE`, unplug the phone. If the screen stays dark, hold
   the red key or take the battery out for a few seconds.

The output folder `itel-dump-<date>/` has:

- `user.bin`: the UserImg partition
- `user.bin.sha256`: its checksum
- `itel-dump.log`: a log of the session, useful if something fails

If `user.bin` is the same as the 2026-11-06 backup, the program says so
(sha256 `efb33902…`).

## Options

```
itel-dump [-o FOLDER] [--pac stock.pac|stock.zip] [--fdl1 F --fdl2 F]
          [--transport auto|usb|serial] [--wait SECONDS] [-v]
```

`-v` (or `-vv`, `-vvv`) logs every frame. Run with `--help` for all options.

## Troubleshooting

| Message | What to do |
|---|---|
| `timed out waiting for the phone` | Hold `*` before plugging in. Try another cable or port. |
| `could not open the phone over USB` | Windows: install a driver (above). Linux: use `sudo` or the udev rule. |
| `boot ROM did not answer` | Unplug, take the battery out for 10 s, and try again. |
| `FDL1 did not start` | Same as above. Send `itel-dump.log` along if it repeats. |

## How it works

1. Holding `*` while plugging in opens the stock OS's boot-mode listener
   (`bcdDevice 0x0001`). The run-mode frame `7E 00 00 00 00 08 00 FE 82 7E`
   reboots it into BOOT1 download mode (`bcdDevice 0x0202`).
   See `scripts/phone-hello.sh`.
2. The Unisoc BSL protocol, ported from
   [spd_dump](https://github.com/ilyakurdyukov/spreadtrum_flash): check-baud,
   CONNECT, FDL1 to `0x6200`, FDL2 to `0x80100000`, KEEP_CHARGE.
3. `READ_FLASH 0x80000004` in 4 KiB blocks, until FDL2 answers `0x8a` at the
   end of the partition.

This is the same sequence as `scripts/userimg-readback.sh`, in a single
program with no Nix, `spd_dump` build or Python setup needed.

## Build and test

```sh
pip install -r src/dumper/requirements.txt pyinstaller==6.11.1
python3 src/dumper/test_itel_dump.py     # simulated phone, no hardware needed
python3 src/dumper/build.py              # -> src/dumper/dist/itel-dump-<os>
```

`build.py --zip stock.zip` (or `--pac`) builds the loaders into the
executable. Without either option it downloads the stock zip.

## itel-flash: write a UserImg (WRITES THE PHONE)

`itel_flash.py` (`itel-flash-linux` / `itel-flash-windows.exe`) writes one
image to the **UserImg partition only** (id `0x80000004`, fixed in the code;
it cannot write BOOT0, BOOT1, KernelImg or NV and never sends erase or
repartition commands). Same drivers and the same hold-`*` plug-in as
itel-dump.

    itel-flash user-census-68d21f19.bin        # flash a WeaverOS image
    itel-flash --restore user.bin               # put your stock backup back

What it does:

1. Refuses anything that is not a stock-shaped DHTB UserImg of exactly
   0x1180000 bytes (the `src/re/userimg_image.py check` rules).
2. Shows the sha256 and asks you to type its first 8 characters
   (`--yes-sha256 <full sha>` skips the prompt).
3. Download mode, stock FDL1/FDL2 into RAM.
4. Reads the UserImg that is on the phone now into `backup-user.bin`
   (`--no-backup` skips it).
5. Writes the image (4 KiB blocks over libusb, like `scripts/userimg-write.sh`;
   the erase inside the first step can take up to 30 s).
6. Reads it back and compares the sha256. `VERIFIED` means the phone holds
   exactly the image.

`--restore` only accepts the stock UserImg (sha256 `efb33902…e8cf`). A bad
image cannot block recovery: the hold-`*` listener is in KernelImg and runs
before UserImg (docs/boot-flash-recovery.md), so you can always plug in holding `*` and restore.

Tested against the simulated phone (`python3 src/dumper/test_itel_flash.py`):
write + read-back over the USB and COM-port framings, the backup, refusals
for bad images, wrong confirmations and non-stock `--restore`. Over a COM
port (Windows Unisoc driver) write blocks are trimmed off 512-byte multiples
like the loader upload; that path has not been tried on the phone, so on
Windows prefer the WinUSB (Zadig) driver.
