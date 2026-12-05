# Linux 6.12 on a 64 MB itel feature phone

WeaverOS is a keypad-first phone interface for the **itel IT9220** (Unisoc
UMS9117 Cortex-A7, 64 MB RAM, 240×320 LCD). The same shell runs in three
places: a desktop simulator, a native host on the stock MOCOR kernel, and
as a Linux process on `/dev/fb0`.

This repository is the build, the two phone-specific Linux drivers (LCD +
keypad), and the notes from getting it onto the device.

<p align="center">
  <img src="docs/images/hero.jpg" width="280" alt="Linux 6.12 booting with Tux on an itel IT9220">
</p>

<p align="center">
  <img src="docs/images/ui/home.gif" width="160" alt="WeaverOS home (Rune)">
  <img src="docs/images/ui/drawer.gif" width="160" alt="WeaverOS app drawer">
  <img src="docs/images/ui/list.gif" width="160" alt="WeaverOS app list">
  <img src="docs/images/ui/search.gif" width="160" alt="WeaverOS T9 search">
</p>
<p align="center">
  <img src="docs/images/ui/options.gif" width="160" alt="WeaverOS options">
  <img src="docs/images/ui/theme.gif" width="160" alt="WeaverOS dark and light">
</p>

[Rune tour (gif)](docs/images/ui/tour.gif) · [48 s phone demo (mp4)](docs/images/demo.mp4) · [Linux build](#linux-on-the-phone) · [What works](#what-works) · [Hosted shell](#hosted-weaveros-stock-radio) · [Layout](#layout) · [Device writes](#device-writes)

## Linux on the phone

Linux 6.12 boots on the real IT9220. Keys work. The WeaverOS UI works. A
busybox shell with T9 typing works. Confirmed on device, 2026-11-13
([docs/41](docs/41-linux-missing.md)).

```mermaid
flowchart TD
  stock["stock BOOT0 / BOOT1 / KernelImg<br/>untouched"] --> launcher["UserImg launcher"]
  launcher --> loader["os/linux/loader<br/>watchdogs off, panel, DTB"]
  loader --> zimage["zImage 6.12 at 0x81008000"]
  zimage --> drivers["GICv2 · sprd timer<br/>ums9117-lcd · ums9117-keypad"]
  drivers --> busybox["busybox /init"]
  busybox --> ui["/bin/weaveros on /dev/fb0"]
  ui --> term["Power → Terminal<br/>t9keys + shell on tty1"]
```

There was no mainline port of this chip. The AP is a single Cortex-A7 with
an MMU (normal ARMv7 Linux, not uClinux). The interrupt controller is a
plain ARM GICv2. The system timer is the Unisoc block mainline already
drives (`timer-sprd.c`). LCD and keypad are small drivers ported from
WeaverOS. Hardware facts and the boot chain: [docs/40-linux.md](docs/40-linux.md).

Build:

```sh
scripts/build-linux.sh
```

## What works

| | Linux 6.12 | Hosted on stock MOCOR |
| --- | --- | --- |
| Boot, LCD, keypad | yes | yes |
| WeaverOS UI | yes (`/bin/weaveros`) | yes |
| Shell / T9 | yes | n/a |
| Calls, SMS, mobile data | **no** — Linux replaces the modem stack | still being wired |
| Sound, Wi-Fi, RTC, SD | not yet | stock |
| RAM left for userspace | ~22 MB | stock |

Missing Linux work, with where to start: [docs/41-linux-missing.md](docs/41-linux-missing.md).
`gui=0` on the kernel command line skips the UI and drops to the console.

## Hosted WeaverOS (stock radio)

The hosted shell also boots, draws and navigates on the real phone
(screen-wake/key-ownership build `edc9189b`). It keeps the stock kernel and
radio. Calls, SMS and other stock services are still being integrated.
Passing emulator tests do not mean the modem, audio or storage work.
Handoff: [docs/18](docs/18-handoff.md), [docs/23](docs/23-phase2-continuation.md).

Earlier boot loops were strict-alignment bugs: our code and Rust's standard
library must be built with strict alignment
([docs/22](docs/22-hosted-reboot-findings.md)).

```sh
scripts/build-weaveros-host.sh
```

Offline build. Pinned flake Rust + `-Zbuild-std=core,alloc`. Do not
substitute prebuilt ARM standard libraries. Needs the phone's own backed-up
UserImg (path in the handoff). Stock firmware, dumps and generated images
stay local and are **not** in this repository.

## Development

Read [AGENTS.md](AGENTS.md) for setup, repository rules and RAM testing.
Use the pinned `nix develop .#kernel` toolchain.

Shared UI tests (host rustup):

```sh
cd os
RUSTFLAGS="-Clinker-features=-lld" cargo test -p wp-living -p wp-shell
```

## Layout

| Path | Purpose |
| --- | --- |
| `os/linux` | Linux 6.12, LCD/keypad drivers, loader, busybox rootfs, `/bin/weaveros` |
| `os/living`, `os/shell` | Framebuffer, text, motion and shared phone UI |
| `os/userimg` | Native MOCOR host and the UserImg launcher |
| `os/phone`, `os/ramtest` | Separate RAM-mode experiments |
| `os/sim` | Desktop UI and media test harness |
| `os/vendor` | Vendored libraries and their provenance |
| `src/re`, `scripts` | Firmware analysis, image building and device tools |
| `docs` | Device facts, evidence, recovery and handoffs |

## Device writes

> [!WARNING]
> Never write BOOT0, BOOT1 or KernelImg. The supported firmware experiment
> is UserImg-only, from the phone's own backup. `scripts/userimg-write.sh IMAGE`
> runs only after the owner approves the exact image/hash; it verifies the
> write by readback. Recovery: [docs/14](docs/14-userimg-recovery.md).

Holding `*` while reconnecting enters the stock download listener. RAM-mode
experiments cannot supply the stock modem services.

Older reverse-engineering notes and `src/kernel` are historical research,
not instructions to replace the stock kernel.
