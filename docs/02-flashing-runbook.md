# Flashing runbook — itel IT9220 (Unisoc UMS9117)

## Verified procedure (2026-11-06) — read this first

Tested end to end on this phone from Linux. BOOT0/BOOT1/KernelImg read back,
BOOT0 identical to the stock .pac.

```sh
./scripts/setup-flasher.sh        # once: builds tools/bin/spd_dump
SPD_NOSUDO=1 ./scripts/phone-hello.sh   # then plug in holding *
```

What really happens (found by decompiling the stock kernel and BOOT1):

1. Holding `*` while plugging in gives `1782:4d00`, **bcdDevice 0x0001**. This
   is **not the boot ROM**. It is the stock OS's boot-mode listener
   (`KERNEL_IMG` `run_mode.c`, `sub_20004682`). It ignores the BSL 0x7E
   check-baud, sends ten `7E` bytes after 2–15 s and boots on. Every earlier
   "ver expected" failure was this.
2. Send it the diag "run mode" frame `7E 00 00 00 00 08 00 FE 82 7E`
   (type 0xFE, mode 0x82). It sets reset mode 0x17 in ADI register
   `0x40608E24` bits [8:4] and reboots.
3. BOOT1 reads mode 0x17, prints `boot1 enter auto download` and comes back as
   `1782:4d00`, **bcdDevice 0x0202**. That one answers `SPRD3` and stays on the
   bus. spd_dump with the stock FDL1 (0x6200) and FDL2 (0x80100000) works.

`src/tools/t117_probe.py --autodl --enter` does step 2. The phone's installed
build (kernel dated Aug 15 2024) is older than `firmware/stock.pac`
(Sep 19 2024). Keep the dump in `dump/hello-*` as the real backup.

---


## How this device is flashed

**There is no fastboot on this device.** No `fastboot flashing unlock`, no
`fastboot flash`, no partition unlock. Those are Android/Qualcomm/MediaTek concepts.

Unisoc feature phones use the **BSL (Boot Serial Loader)** protocol over plain USB:

```
1. Phone is in BROM/download mode  →  USB enumerates 1782:4d00
2. Host → phone: "connect" handshake
3. Host uploads FDL1 into RAM
4. FDL1 runs: initialises DDR (LPDDR training, board-specific timings)
5. Host uploads FDL2 into RAM
6. FDL2 talks to the NAND controller and writes each partition,
   addressed by the type-code in UMS9117.xml (0x6200 FDL1, 0x80000003 KERNEL_IMG, ...)
7. NV (IMEI + RF calibration) is read out before, and written back after
```

So "flashing" = *re-uploading the loaders, then streaming partition images to NAND*.
Recovery works even with a completely dead OS, because the loaders live in NAND
partitions and are reached from the immutable SoC boot ROM.

## Entering download mode

1. Power the phone **off** (not reboot). If the battery is removable, take it
   out and wait a few seconds so the SoC is fully powered down.
2. Hold the **boot key** while connecting USB (or hold it and re-insert the
   battery).
3. The phone enumerates as **USB VID `0x1782`**.

Which key is the boot key varies per device. On this phone there are no
volume buttons. **The best documented candidate for this exact chip platform
is ASTERISK `*`**, not the green Call key.

The evidence is `ilyakurdyukov/spreadtrum_flash` issue #44, for the Nokia
2660 Flip TA-1480 (UMS9117 / T107, the same family as the it9220):

> Boot Key: Remove the battery, hold **HANG UP + ASTERISK `*`** OR
> **ASTERISK `*`** while connecting the USB to your computer.

The same report notes that **HANG UP (the red End key) makes the USB
interface stop appearing altogether**, while **ASTERISK `*` prolongs it**.
That matches what we observed here: holding the red End key produced no
enumeration whatsoever, while the green Call key produced a short `4d00`
window.

`fpdoom`'s tested-model table also lists `*` as the boot key for many
UMS9117 devices (Nokia 110/106/3210 4G, Inoi 140 4G, IPRO K6, and others).

### Recommended sequence

1. Remove the battery (if removable) and wait **3–10 seconds** so the SoC is
   fully powered down.
2. Put the battery back in.
3. **Hold ASTERISK `*` while plugging in USB.** Do not hold the red End key.
4. If `*` alone does not keep the phone present, hold **HANG UP + `*`**
   together while plugging in / reinserting the battery.
5. Keep the key held for several seconds after the cable goes in.

**Only `1782:4d00` (no product string) is download mode.** `4d01`
("Generic Disk1.0", picked up by `usb-storage`) and `000c` ("Unisoc Phone")
are the phone's *normal OS* USB modes — seeing them means the phone booted
instead of entering the boot ROM. Verified from this machine's kernel log on
2026-11-05: `4d01` appeared six times (all usb-storage), `4d00` once, for 5 s.

The important part is that the correct key keeps the
phone present for longer than the brief charge-mode timeout.

### If you do not want to guess the boot key

The same `spreadtrum_flash` README gives a cable alternative: **an OTG
adapter with pins 4 (ID) and 5 (GND) shorted**, plus an AM-to-AM USB cable.
That is a boot cable which avoids needing the boot key at all on the
Unisoc feature-phone platforms.


> **Do not hold the red End key.** On the itel IT9220 the End key *is* the
> power key. Holding it while plugging in USB boots the phone into its normal
> operating system and its normal USB mode (charge-only / the Transsion PC
> suite protocol) instead of the preloader. The phone then never enumerates
> as `1782:4d00` at all — not even briefly. The boot key has to be a
> **non-power** key.

> **Reset the stored USB mode first.** If the phone has been connected to a PC
> with "Connect to PC" selected, it remembers that choice, and the preloader
> may then stay silent on the next power-up. In the phone's settings set the
> USB connection to **Charge only** (not file transfer / Connect to PC) before
> powering it down.

> **Cold boot it.** If the phone has been powered down but still refuses to
> enumerate, the SoC is not cold-booting into USB. Either hold the End key
> for 10 seconds to force a power-off, or — if the battery is removable —
> take it out and wait 20–30 seconds so the PMIC discharges, then plug in
> USB.

**This is not fatal if you get it wrong.** For SC6531E / UMS9117, plugging the
cable in with the phone off makes it appear as `1782:4d00` for a second or
two before it drops back to charge mode. Holding the right key keeps it in
download mode much longer. So:

* `scripts/watch-unisoc.sh` polls every 100 ms and logs to `/tmp/itel-unisoc.log`,
  so it will catch the brief window even without knowing the key.
* Just retry with a different key held while the cable goes in.

Observed PIDs:

| PID | Product string | Meaning |
|---|---|---|
| `1782:4d00` | *(none)* | **boot ROM download mode — the one we want** |
| `1782:4d01` | `Generic Disk1.0` | normal OS, USB mass storage (wrong key / booted) |
| `1782:000c` | `Unisoc Phone` | normal OS, PC-suite mode |
| `1782:5d00` | — | FDL2 running |
| `1782:1d00` | — | boot ROM (BROM) |

Check it from Linux:

```sh
lsusb | grep -i 1782              # expect "1782:4d00"
# or
for d in /sys/bus/usb/devices/*/; do
    [ -f "$d/idVendor" ] && echo "$(cat $d/idVendor):$(cat $d/idProduct) $(cat $d/product 2>/dev/null)"
done
```

Give the phone a moment — it takes several seconds to enumerate after the
cable goes in.

## udev rule (Linux, no sudo needed)

```sh
sudo tee /etc/udev/rules.d/80-spd-mtk.rules >/dev/null <<'EOF'
SUBSYSTEMS=="usb", ATTR{idVendor}=="1782", MODE="0666"
EOF
sudo udevadm control --reload && sudo udevadm trigger
```

## Tools

### Windows (official, already in `firmware/`)

`firmware/SPD_Upgrade_Tool_R27.24.2301.zip` is Unisoc's own **SPD Upgrade Tool**
(`ResearchDownload` / `UpgradeDownload`).

1. Install the Unisoc USB driver (Windows only — in `firmware/.../Driver/`).
2. Power off the phone, hold the boot key, plug in USB.
3. Open the tool → **Load Packet** → pick
   `UMS9117_LS2404_it9220_240X320BAR_64MB_EnFrArFa_EG.pac`.
4. **Start Downloading**. The tool reads the partition map from the PAC's embedded
   `UMS9117.xml` and writes each partition by type-code.
5. It backs up and restores NV automatically.

The official tool is the reference implementation — good for a first, known-good flash
and for anything that touches NV/IMEI.

### Linux (open source)

| Tool | Repo (cloned into `tools/`) | Notes |
|---|---|---|
| uniflash | `luxferre/uniflash` (GitHub mirror `aravindanve/uniflash`) | Python + PyUSB. Has `ums9117_generic` FDL blobs matching this device. Also `stone-unpack` for STONE images and LZMA-SPD (LZMA-B3). |
| spreadtrum_flash | `emtee40/spreadtrum_flash` | C. `read_flash`/`write_flash`/`erase`. Has `custom_fdl/` for building an FDL1 for the target. |
| uflash | `ersascape/uflash` | C++17, libusb. PAC flashing + `--dump-firmware` readback. |
| spd-tool-bun | `enigma550/spd-tool-bun` | TypeScript/Bun. `extract`, `flash`, `read-partition`, `write-imei`. |

Upstream `uniflash` notes that the `ums9117_generic` target's *handshake* was not
finished as of 2022, so expect to patch `unicmd.py`. `uflash` and `spd-tool-bun` both
explicitly list `UMS9117` among supported feature-phone platforms and are the more
likely-to-just-work options.

## Safety

- **Flash the exact `.pac` for your exact variant.** `240X320BAR_64MB` + the right
  language/region set (`EnFrArFa_EG`). A mismatched `Size`/`Type` pair can brick.
- **Never interrupt a write.** NAND writes are not transactional.
- **Expect a factory reset.** User data is wiped.
- **Protect the IMEI.** Back up NV first (see below) or you will need the
  `WriteIMEI Tool` from the firmware package to get network service back.
- **Keep the original `.pac`.** It is the only guaranteed recovery image.

## Backing up NV / IMEI before you touch anything

This is the single most important step. Read the NV partition out first.

With the official tool: the NV backup/restore is automatic, but confirm it in its log.

With `uniflash` (read the NV partition by its type-code):

```sh
python uniflash.py -l 0x90000001 read_flash 0x90000001 0 nv_backup.bin
```

With `spd-tool-bun`:

```sh
bun run spd-tool read-partition firmware.pac NV nv_backup.bin
```

Sanity-check the result before you rely on it: the backup should contain your IMEI
as readable text.

```sh
strings -n 10 nv_backup.bin | head -40
```

Also photograph/write down both IMEIs (dial `*#06#`) and the serial number.

## Full readback (recommended before any modification)

Dump the whole flash so you can diff your modified image against the original and
always get back to a known-good state:

```sh
spd-tool --dump-firmware ./backup        # spd-tool-bun
# or
uflash firmware.pac --dump-firmware ./backup
```

Keep that dump in `dump/` (gitignored — it is large and device-identifying).

## Recovering from a soft brick

Download mode does not depend on the OS, so the device still enumerates as
`1782:4d00` and you can simply re-flash the original `.pac`. If it will not enter
download mode at all, the boot ROM itself is the problem, which means the FDL/NAND
partition is damaged — that is the one failure mode the open-source tools handle
worst, because they need a working FDL1 to talk to the NAND at all.

## Flashing a modified image

The supported path is: modify a partition image → rebuild the `.pac` → flash the
`.pac`. Rebuilding the `.pac` means re-serialising the header, the file table and
the payload in the same layout the official tool expects — see
`src/tools/pac_extract.py` for the format, which is the inverse of what a builder
needs to do.

Do **not** try to flash a bare partition image with `fastboot` (does not exist) or
by dd-ing to a USB endpoint (not how BSL works).
