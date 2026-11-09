# Could Linux run on the IT9220? (feasibility, 2026-11-07)

Desk research only: nothing was run on the phone. Facts from this repo are
marked (repo), outside claims carry a link, and the rest are guesses.

## Verdict

- **A Linux boot from RAM looks possible** but is a large reverse-engineering
  project, not a port. No existing Linux port of the UMS9117/T117 turned up.
- **Linux cannot replace MOCOR as the phone's OS.** Calls, SMS and LTE need
  the stock modem stack (repo: AGENTS.md, docs/11). The modem firmware and
  its shared-memory interface are undocumented for this chip (guess), so
  Linux would be a RAM-only experiment or an apps host, with no radio.

## What we already have (repo)

- Cortex-A7, 64 MB RAM, ST7789 SPI panel, keypad matrix (docs/01, docs/04).
  The core count and the interrupt controller (GIC or a Unisoc-specific one)
  are not recorded anywhere yet.
- fpdoom already loads and runs our own code from RAM through BOOT1 download
  mode, with its own MMU setup, a 1 ms timer, SPI LCD, SDIO and USB code
  (`os/vendor/fpdoom`). The 3 MB image limit is the linker script's
  (`ums9117_fdl2.ld`), not the hardware's. The standalone build keeps to the
  first 28 MB, where the stock kernel lived (`entry.c`).
- No flashing is needed for any experiment: unplugging restores stock.

## Outside references

- barebox on an SC6531E feature phone (an ARM926 chip, so an older and
  different class), with only timer and USB debug output working; it points
  at `spi-sprd.c` and `sprd_keypad.c` as drivers to adapt:
  https://lists.infradead.org/pipermail/barebox/2023-July/043541.html
- Mainline Unisoc support covers smartphone SoCs (SC9863A, UMS512), not the
  feature-phone chips: https://tuxphones.com/unisoc-spreadtrum-tanggula-tiger-soc-mainline-linux-kernel-support/
- Unofficial mainline port for the Jolla C2 (UMS9230):
  https://fosdem.org/2026/schedule/event/jolla-c2
- Upstream Unisoc UART driver (`serial: sprd`); whether the T117 UART matches
  it is unverified: https://lkml.iu.edu/hypermail/linux/kernel/2501.1/06259.html

## A realistic path

1. **Host only (days):** a minimal ARMv7 kernel + DTB + initramfs (about
   6 MB, guess) booted in QEMU at the planned load address. Separately,
   find the interrupt controller and system timer in the kernel dump and
   record them in docs/04.
2. **RAM boot (weeks, guess):** an fpdoom-derived loader copies kernel, DTB
   and initramfs above the stock kernel's 28 MB, turns the MMU off and jumps.
   Paint LCD breadcrumbs before and after each step, since a silent hang is
   the usual failure. First console: LCD text, then USB.
3. **Drivers (months, guess):** irqchip and timer, ST7789 over the Unisoc
   SPI block (fbtft/DRM), keypad, SDIO, clocks/GPIO shims.
4. Audio and USB gadget later. The modem is out of scope.

## Open questions

T117 core count, interrupt controller, timer and SPI register layouts; any
downstream device tree for T117; where the modem's shared memory starts.
