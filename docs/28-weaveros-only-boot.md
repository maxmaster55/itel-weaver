# WeaverOS-only boot: the launcher UserImg, version 2 (2026-11-09)

## Why

The owner wants the phone to boot only WeaverOS. The hosted builds (docs/22,
docs/24, docs/27) keep the whole stock MOCOR OS running underneath and paint
over it. That was fragile: every hosted image after the census build
(`68d21f19`, `dbfbe489`, `e505947d`) showed the itel logo and then a blank
screen with the backlight on. The owner then reported that the known-good
`edc9189b` also failed when written with itel-flash (2026-11-09 12:23).

What was checked on 2026-11-09, by three read-only agent reviews:

- itel-flash vs spd_dump. The write is byte-identical on the wire: same
  framing, checksums, START/MIDST/END payloads, 4 KiB blocks, and no reset
  at the end. The only sequence difference is the backup read before the
  write in the same FDL2 session.
- The image code since `9a486aa`. There are no persistent writes (no NV, no
  files), so nothing a later image did can survive reflashing `edc9189b`.
- The flasher leaves the phone running FDL2 after it finishes, and itel-dump
  already tells the owner to pull the battery afterwards. A powered-on FDL2
  looks exactly like "blank, backlight on". itel-flash now says the same.

So the failure of `edc9189b` is still unexplained. A phone-state cause, such
as the power-on reason after download mode, is the leading guess. It is not
proven.

RAM mode is different. There, WeaverOS (`os/phone` on fpdoom's UMS9117 layer)
is the whole phone, and it has always worked (docs/21 "Why the first never
reboots"). The owner asked for the flashed image to do the same.

## What the launcher does

The image is built by `scripts/build-weaveros-launcher.sh`:

1. Stock BOOT0, BOOT1 and KernelImg run unchanged. The kernel sets up DRAM,
   clocks, power and the panel, then starts `T_P_APP`.
2. The first stock UI update (`MMITHEME_UpdateRect` call, patched to blob
   entry 1) runs `wos_entry_mmi_update` in `os/userimg/src/launch.c`. The
   other hooks pass straight through to stock.
3. It waits until the app pool has room for the image plus 256 KiB. It then
   marks the attempt in `T_P_APP`'s entry-parameter word (one try per boot)
   and allocates two blocks: one for the image, one for the hand-off code.
4. It copies the embedded standalone image into the first block. Reading the
   blob demand-pages from NAND, which needs the live kernel. It copies the
   hand-off routine (`wos_handoff_code`, ARM, position independent, no stack)
   into the second block.
5. It checks with the CPU's own translation (`ATS1CPR`) that both blocks are
   identity mapped (VA == PA). If they are not, or any check fails, it returns
   to the stock update and the stock phone boots as normal.
6. The hand-off runs:
   - masks IRQ/FIQ/aborts;
   - cleans and invalidates all data caches by set/way;
   - turns off the MMU, the caches, branch prediction, TRE and AFE;
   - cleans the caches again;
   - invalidates the I-cache, branch predictor and TLB, and sets TTBCR = 0;
   - copies the image to `0x81000000`;
   - jumps to `0x81000200` in ARM state, the same entry FDL uses in RAM mode.
7. The image (`os/phone`, `STANDALONE=1`, linked at `0x81000000` by
   `os/phone/standalone.ld`) runs on its own:
   - it stops the watchdog;
   - it builds its own MMU table at `0x80F00000`;
   - it uses `0x80F00000..0x81B00000` for its MMU table, stack, image and
     heap (~11 MB of heap);
   - it sets up pins, the LCD and the keypad, then runs the shell.

### Where in RAM, and why

- The stock AP kernel's code is at `0x80E66000..~0x81A92000`, and its page
  pool starts at `0x81B00000`. Once the hand-off starts, nothing stock runs
  again, so that code area is free.
- The modem (CP) keeps running. It is believed to use DRAM below the AP
  kernel. RAM mode's `0x80100000` is in that area, which is why the first
  launcher (`392cdcf`) froze: it copied there with the stock MMU still on.
  That first launcher also busy-waited on the kernel tick inside the first
  UI update, and it predates the strict-alignment rule.
- fpdoom's `start.s` now moves the stack with the image. Its `__stack_bottom`
  literal is absolute and was never relocated, which mattered only because
  nothing had ever been loaded away from its link address.

## What it gives up

There is no stock OS after the hand-off: no calls, SMS, radio, FM, charging
UI or alarms, the same as RAM mode. That is the owner's "only WeaverOS".
Hosted mode remains the way to keep calls (docs/27).

## Checks before flashing

`src/re/userimg_launch_emu.py launcher.bin weaveros-ram.bin <entry_main>`
runs in Unicorn, with the MMU off so everything is identity mapped. All four
checks pass:

1. The hook reaches `0x81000200` in SVC mode with IRQ/FIQ masked, MMU and
   caches off, and the image byte-exact at `0x81000000`.
2. A second call, with the mark set, goes straight to the stock update.
3. A pool that is too small allocates nothing, leaves the mark unset and
   returns to stock.
4. The image's own start code reaches `entry_main(0x81000000, size, bss)`
   with `sp = 0x81000000`.

What the emulator cannot check:

- the real stock MMU layout (step 5 decides that on the phone);
- the caches;
- the modem's reaction to the AP going away;
- whether the stock kernel's clock setup suits fpdoom's LCD SPI timing.

## Device fixes after v2 (2026-11-09)

The owner confirmed that `f1c9ee80` works. It took three fixes on top of the
launcher, all in the STANDALONE parts of fpdoom
(`os/vendor/fpdoom/ums9117/syscode.c`, `lcd_spi.h`).

1. **Stretched picture.** fpdoom resets the panel only when the backlight is
   off. After the stock kernel the backlight is on, so the panel kept the
   stock interface setup and the picture came out 2x. Fix: always call
   `lcm_reset(20, 0)`.
2. **Bus hangs.**
   - ADI reads retry up to 5 times, with a 5 ms timeout and the address echo
     check (bits 30:16 == (addr>>2)&0x7fff).
   - ADI writes time out after 10 ms.
   - The SPI and LCDC waits time out after 100 ms.
   - These are counted in `sys_adi_timeouts` and `sys_lcd_timeouts`.
3. **Freeze at ~14 s after power-on.** The stock kernel also starts the AP
   watchdog, which fpdoom did not know about:
   - it is at APB `0x40310000`;
   - registers: LOAD at 0/4, CTRL at 8, busy is bit 4 of 0x10, lock at
     0x20 (0xE551 unlocks, 0x1AAE locks);
   - it raises IRQ 0x7c at 3 s and resets the chip at 12 s;
   - only the stock idle path feeds it.

   `sys_wdg_stop` now stops it as well as the PMIC watchdog
   (ADI `0x40608040`). In a hosted build, where the kernel stays alive, do
   not stop it. Let the idle thread run instead.

The diag overlay shows five numbers along the bottom: frames, ms, LCD
timeouts, ADI timeouts and the WeaverOS start time.

## Reading the device result

The RAM build blinks the backlight at each start step (`sys_diag_blink`):

| Blinks | Meaning |
|---|---|
| 1 | RAM WeaverOS is running and the watchdog is stopped |
| 2 | its own MMU is on |
| 3 | pins are set |
| 4 | the LCD is set up |
| 5 | the LCD controller is set up |

After the blinks, the WeaverOS boot animation should appear.

| What the owner sees | Meaning |
|---|---|
| Stock boots normally | A launcher check refused (most likely the identity check), so nothing was risked |
| Logo, then frozen with no blinks | The hand-off itself failed |
| Blinks stop at N | That start step failed |
| Reboot loop | The modem or a watchdog reset the chip |

The keypad and LCD maps are taken from the stock .pac KernelImg (`fphelper_t117
unpack`), because the phone's own `dump/hello-*` is not in the cloud checkout.
Same hardware, kernel three weeks newer.
