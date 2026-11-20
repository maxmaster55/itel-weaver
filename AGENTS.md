# Notes for agents continuing this project

This repo builds **WeaverOS**, the owner's own OS for an itel IT9220 feature
phone (Unisoc UMS9117, Cortex-A7, 64 MB RAM, 240x320 LCD, stock MOCOR OS).
Read this first, then `docs/README.md` (the doc map) and `docs/handoff.md`
(the latest state).

## Rules the owner set

- **The name is WeaverOS.** Never use "loom" in file names, symbols, the ABI
  or the UI. Code reused from the owner's kiaos tree is renamed (wasm import
  module `weaver`, exports `weaver_*`).
- **Update weaver-genui after every step.** Keep a live `weaver-genui` window
  open during multi-step work and patch it (`genui_patch_window`) after each
  completed step so the owner can see real-time research and task progress.
- **Commit and push after each completed change.** Update the handoff alongside
  each commit. Owner requested pushes on 2026-11-07; `origin` is the private
  `maxmaster55/itel-weaver` repository.
- **Never write BOOT0, BOOT1 or KernelImg to the phone.** Test from RAM
  (below); flashing anything needs the owner's explicit go-ahead.
- **Calls, SMS, 4G and internet** need the stock system running, so RAM
  mode can never provide them. The owner chose (2026-11-06): plan a
  WeaverOS **UserImg** that keeps the stock kernel and radio, prove the
  recovery path first, and **write nothing until the owner approves the
  exact flash step**. Never package a KernelImg replacement
  (`scripts/build-weaveros-pac.sh` refuses on purpose).
  - Recovery is analysed in `docs/boot-flash-recovery.md`.
  - `scripts/userimg-readback.sh` (read-only) re-reads UserImg and compares
    it with the backup.
  - `scripts/userimg-write.sh IMAGE` writes **only** UserImg and needs the
    image's sha256 typed in. It restores the stock UserImg with the backup
    file. **Only the owner runs it; agents never do.**
  - Images are built from the phone's own backup with
    `src/re/userimg_image.py` (the UserImg in `stock.pac` is a different
    build).
- **Do not trust older agent work** that has not been re-verified:
  `src/tools/bsl.py` and the other untracked `src/tools/*.py` files, plus
  claims in old notes. Check against the device or the stock firmware.
- **Test number** for calls/SMS: +201029914996 (Egypt). Use it only for
  tests the owner expects.
- The phone should look great in motion, be well optimised, and have a
  battery saver. Prefer honest "not in this build" messages over fake data
  on the phone.

## Machine rules (NixOS)

- Use the pinned `nix develop .#kernel` shell (arm-none-eabi-gcc, python with
  pyusb, libusb). Do not pull ad-hoc `nix shell nixpkgs#...`; add tools to
  `flake.nix`, or use `nix build --inputs-from . nixpkgs#<pkg>` (pinned).
- Large scratch goes in `/mnt/data/agent-scratch`, not `/tmp` (the root disk
  is small).
- Rust comes from the **host rustup** (`~/.local/bin/cargo`), not Nix. Its
  bundled `ld.lld` wrapper is broken, so:
  - host builds: `RUSTFLAGS="-Clinker-features=-lld" cargo ...`
  - cross builds: `os/phone/build.sh` sets a host linker wrapper
    (`os/phone/tools/host-cc`) for build scripts.

## Layout

```
AGENTS.md          this file
docs/              device facts (01-05), missing features (06)
scripts/           setup, phone access, RAM runs (see below)
src/re/, src/tools reverse-engineering and .pac tooling (Python)
src/dumper/        itel-dump: one-file read-only user.bin dumper (Win/Linux)
os/                WeaverOS
  living/          framebuffer, cells, Glowgrid palette/themes, type, scenes
  shell/           the whole UI: screens, settings, motion (no_std + alloc)
  sim/             desktop simulator: runs the shell, writes PNGs and a GIF
  phone/           the shell for the real phone (RAM mode): Rust staticlib
                   + glue.c on fpdoom's UMS9117 system layer
  ramtest/         the first C animation test; also builds host tools
  vendor/          fpdoom (public domain), weave-core (owner's spring engine)
  linux/           Linux 6.12 for the phone: drivers, device tree, loader,
                   busybox userland (docs/linux.md, scripts/build-linux.sh)
firmware/ dump/ work/ tools/   gitignored: stock firmware, phone dumps,
                   extracted images and IDA databases, third-party tools
```

`os/shell` is the product. It only talks to hardware through the
`Platform` trait (`os/shell/src/platform.rs`). The simulator (`SimPhone`)
and the phone (`RamPhone` in `os/phone/src/lib.rs`) implement it, and a
future MOCOR build will too.

## From a fresh clone

1. Stock firmware: put `Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip`
   (or the `stock.pac` inside it) in `firmware/`.
2. `scripts/setup-flasher.sh` builds `spd_dump`, `unpac` and
   `fphelper_t117` from a pinned upstream commit into `tools/bin/`.
3. One phone readback for the keypad/LCD maps: `scripts/phone-hello.sh`
   (plug in holding `*`). It writes `dump/hello-*/`.
4. `scripts/prepare-device-files.sh` puts the stock loaders in
   `work/loaders/` and the maps in `os/ramtest/work/`.
5. `nix develop .#kernel -c os/ramtest/build.sh` builds `pack_reloc` and
   `libc_server` into `tools/bin/` (and the C test animation).
6. `rustup` installs the `armv7-linux-androideabi` target on first use
   (`os/phone/rust-toolchain.toml`).

## Build, test, look

```sh
cd os
RUSTFLAGS="-Clinker-features=-lld" cargo test -p wp-living -p wp-shell
RUSTFLAGS="-Clinker-features=-lld" cargo build -p wp-sim --release
./target/release/wp-sim                      # default tour -> target/sim/*.png + session.gif
./target/release/wp-sim "wait:3600 ok wait:600 snap:apps" out/   # your own script
```

Simulator script steps: key names (`ok up down left right l r call end star
hash 0-9`), `wait:MS`, `snap:NAME`, `hold:KEY:MS` (long press / repeat),
`charge:on|off`, `battery:N`. Look at the PNGs before claiming a UI change
works. Boot takes ~2.9 s, so scripts start with `wait:3600`.

## Run on the phone (RAM only, nothing flashed)

```sh
nix develop .#kernel -c os/phone/build.sh    # -> os/phone/weaveros.bin
APP=weaveros SPDARGS="--verbose 1" SPD_NOSUDO=1 scripts/phone-living.sh
```

Start the script, then ask the owner to plug the phone in **holding `*`**
and release it once loading starts. Loading takes about a minute.
`libc_server` stays attached and prints the phone's log: key codes, fps,
panics. Unplugging returns the stock phone.
The owner's hand-test list for a RAM run is in `docs/history.md` (Phone test checklist).

- Without `--verbose 1`, loading the image failed twice with
  `LIBUSB_ERROR_IO`; with it, it worked. The cause is not known yet.
- `SPD_NOSUDO=1` needs the udev rule printed by `setup-flasher.sh`; it is
  lost on reboot.
- Never leave a stray `spd_dump` waiting in the background: it will grab
  the phone when it is plugged in.

How the phone build fits together:

- The Rust staticlib targets `armv7-linux-androideabi` (Thumb-2, softfp, so
  ABI-compatible with fpdoom's soft-float C). The link goes in through
  `LD_EXTRA`, not `OBJS`.
- `glue.c` turns on the VFP. It hands the shell's framebuffer to the LCD,
  maps key codes, polls the power button (the red key), and refreshes only
  changed frames.
- In RAM mode and the WeaverOS-only build there is no modem, audio or FM.
  The SD card, PMIC RTC and battery ADC are driven bare-metal
  (os/phone/storage.c, os/phone/pmic.c, docs/device.md); the clock falls back to
  the build time if the RTC is unreadable.

## Device facts that cost time

- Holding `*` while plugging in gives `1782:4d00` bcd 0x0001. That is the
  stock OS listener, not the boot ROM. `src/tools/t117_probe.py --autodl`
  sends the run-mode packet that reboots into BOOT1 download mode (bcd
  0x0202). The scripts do this for you.
- Stock FDL1 goes at 0x6200; our image (or FDL2) at 0x80100000, max 3 MB
  including BSS.
- LCD: ST7789, id 0x898966 on SPI1. It needs `--spi_mode 1` and our SPI entry
  in `os/vendor/fpdoom/ums9117/lcd_config.h`, at 48 MHz (~30 fps).
- Keys (raw keymap): Call/green 0x01, Up 04, Down 05, Left 06, Right 07,
  soft L 08, soft R 09, OK 0x0d, digits 0x30-0x39, `*` 0x2a, `#` 0x23. Red is
  the power button, not in the matrix.
- MOCOR: KernelImg code at 0x80E66000; UserImg file offset 0 at 0x88000000.
  UserImg calls the kernel through ~2000 ARM veneers. See
  `docs/device.md`. IDA databases are in
  `/mnt/data/agent-scratch/itel-ida`.
- Full read-only backup: `dump/backup-20261106-093440`
  (`scripts/phone-backup.sh`). This is what to restore from.

## Firmware addresses

Never hard-code a stock address in `host.c` or `glue.c`: add it to the
firmware map (`os/userimg/src/fw/*.h`, selected by `fw.h`) and check it with
`src/re/fw_map_check.py`. See `docs/device.md`.

## Working on the shell

- **New screen:** implement `Screen` (`os/shell/src/lib.rs`): `key`, `draw`
  (return true while animating), `softkeys`. Optionally `long`,
  `uses_call`, `tick` (gets the platform), `fullscreen`, `keeps_awake`.
  Return a `Nav`. Register apps in `os/shell/src/screens/mod.rs` (the
  launcher shows 12).
- **New app for users:** write it in Weave (`apps/itel-hub/weave_spec.md`,
  `docs/ui-and-apps.md`), not Rust; check it with
  `python3 apps/itel-hub/weave.py app.wapp`. Built-ins are listed in
  `screens/apps.rs`. A language change goes into both
  `os/shell/src/script/` and `apps/itel-hub/weave.py`, with a line in
  `apps/weave/tests/`.
- **New setting:** add the field to `Prefs` (`prefs.rs`) with its default
  and its `to_text`/`from_text` line. Then add one `item(...)` line on a page
  in `screens/settings.rs`. Call `sys.changed()` after editing prefs and the
  shell saves and applies them.
- **New hardware call:** add it to `Platform`. Make it return
  `None`/`false` where a build cannot do it. Implement it in `os/sim` and
  `os/phone`.
- **Motion:** use `motion::Anim` springs. Respect `cx.policy`: `Saver` means
  calmer motion and no ambient particles. Return `true` from `draw` only
  while something moves, because idle frames are skipped on the LCD.
- **Look:** the UI follows the Glowgrid design system
  (github.com/maxmaster55/pixal_design_system); see
  `docs/ui-and-apps.md`. Dark world, hard pixels, hard black
  shadows, stepped corners, one glowing thing per screen.
- **Text:** fonts are proportional. Measure with `text::width()` and
  `text::line()`; cut long strings with `text::fit()`; `text::adv()` is only
  an average for estimating columns. Body text is IBM Plex Sans (the size is
  a setting); `text::label` (Silkscreen) for small caps labels,
  `ui::title` (Pixelify) for screen titles, `Face::Code` (VT323) for numbers.
- **Colours** carry meaning (`living/src/palette.rs`): the lights come from
  the theme (`P::accent()`, `P::accent_hot()`, ...), the dark world is shared
  consts (`P::BG`, `P::SURFACE`, `P::INK`, `P::DIM`). `P::agent()` is only the
  agent, `P::decide()` means a person must decide, `P::ok()` success,
  `P::DANGER` loss. Never hard-code a light colour.

## Where to pick up

Linux on the phone (separate track, 2026-11-13): `docs/linux.md`.
Internet under Linux (2026-11-13): USB cable sharing in `docs/linux.md`
("Internet over the USB cable", `scripts/usb-share-internet.sh`); Wi-Fi
hardware, driver stage 1 and the mobile data analysis in
`docs/connectivity.md`.
Calls under Linux by the custom route (GSM DSP driver, stage 3 plan):
`docs/gsm-dsp.md`.
Calls (2026-11-13): `docs/calls-and-sms.md` (routes, the hosted call path, the
PC checks `src/re/calls_emu.py` and `src/re/userimg_calls_emu.py`, the
owner's test list).

**Start with `docs/handoff.md`** (map of all docs: `docs/README.md`): the latest state (what is on the phone,
the flash commands, the open blocker, and which agents were running).

The RAM-mode/hosted feature list (`docs/history.md`, "WeaverOS: missing
features") is history now; its last open items were:

1. Notification sounds and ringtones (futuristic, game-like).
2. Compare against the stock settings menu (strings in the UserImg backup)
   and add what is missing.
3. Music player, video player, FM radio and file viewers (simulator first).
4. The MOCOR integration, which unlocks calls, SMS, SIM contacts, the SIM
   Toolkit, battery, clock, storage and audio.
