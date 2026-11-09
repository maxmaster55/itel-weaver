# Booting straight into WeaverOS, without the stock OS (plan, 2026-11-09)

Owner's goal: remove the old OS completely, keep only the kernel and what is
needed to talk to the hardware, and boot straight into WeaverOS.

This is a plan. Nothing here was run on the phone and nothing gets flashed
without the owner approving the exact image (AGENTS.md rules still apply).
It updates docs/24 ("skip, don't delete"): the goal is now that **no stock UI
code ever runs**, not just that it stays hidden.

## The short answer

- WeaverOS stays a **UserImg-only** change. BOOT0, BOOT1 and KernelImg are
  never written. The kernel is where the radio, drivers and the hold-`*`
  recovery listener live, so keeping it keeps calls/SMS and keeps the phone
  recoverable.
- Inside UserImg, WeaverOS takes over the **`T_P_APP` task at its very start**
  instead of hooking the stock main loop later. The stock idle screen, menus,
  applets, widgets, key handler and screen drawing are never initialised and
  never called. Only the small set of UserImg service routines the kernel and
  modem need are still called (listed below).
- The stock UI **bytes stay in the image** but are dead. They cannot be cut
  out: the kernel and UserImg are one linked program, the kernel holds
  thousands of absolute pointers into UserImg (322 veneers plus initial RAM,
  docs/14 Q3), and UserImg is demand-paged, so code that is never called is
  never even read from flash. Deleting it would free no RAM and break the
  links.
- A truly stock-free phone (our own kernel, like RAM mode, flashed
  permanently) is possible but has **no calls, SMS or 4G** and would mean
  writing KernelImg, which also replaces the hold-`*` recovery path. Not
  recommended; see "Option B" at the end.

## What stays, what goes

| Stays (runs) | Where | Why |
| --- | --- | --- |
| BOOT0, BOOT1 | flash, untouched | Boot chain; BOOT1 auto-download is a recovery path |
| KernelImg: ThreadX, MMU/pager, timers, watchdog | flash, untouched | The RTOS WeaverOS runs on |
| KernelImg drivers: LCD (ST7789/SPI), keypad server, ADI/PMIC, charger and fuel gauge, RTC, audio codec, NAND/FS, USB, SIM | flash, untouched | The hardware layer |
| KernelImg modem/PS stack (CC, SMS, PDP, network) | flash, untouched | Calls, SMS, data |
| Hold-`*` download listener (`run_mode.c`) | KernelImg | Main recovery path (docs/14) |
| UserImg service glue the kernel calls through its veneers (FS, PS adapter callbacks) | UserImg, unchanged bytes | Kernel jumps into them; must stay valid |
| UserImg init pieces WeaverOS needs: user NV registration, `APP_RegisterPsService`, the service manager parts that own SIM/PS/audio, the watchdog registration | UserImg, called by WeaverOS | Without them the modem has nobody to talk to and the watchdog fires |

| Goes (never runs) | Notes |
| --- | --- |
| Stock idle screen, main menu, all stock apps (settings, messages UI, call UI, camera UI, games, browser…) | Never initialised |
| Stock widget/layer drawing (`UILAYER`, `GUILCD`, `ui_layer.c` blits, string scrolling, list boxes) | Removes the flicker at the root: nothing stock draws at all |
| Stock key handler | WeaverOS reads keys itself |
| Stock idle/backlight timers and screen-saver | WeaverOS owns idle, backlight and battery saver |
| Stock boot animation after the kernel logo | WeaverOS boot animation instead (docs/20) |
| The `*`+`#` and incoming-call **hand-back to stock** | Kept until the last phase, then replaced (see Phase 5) |

## How WeaverOS takes over boot

Today (hosted image): the kernel starts `T_P_APP` at `0x88A5FDEF`
(`APP_Task`), stock runs its whole init (steps 1–4 in docs/21), then its main
loop, and seven patched `BL`s hand WeaverOS a slice of each pass. Stock keeps
drawing, so it shows through.

Target: one patch at the top of `APP_Task` jumps into a WeaverOS entry that

1. runs **only the init calls classified "keep"** (Phase 1 builds that list
   from the phone's `user.bin`),
2. starts WeaverOS's own loop on the `T_P_APP` thread: block in
   `SCI_GetSignal(21)`, handle keys, timers and `APP_MN_*` modem signals
   itself, render, flush the LCD directly,
3. never returns into stock code.

Because the kernel still creates `T_P_APP` with the same entry, stack, queue
and priority, nothing in KernelImg notices the difference. Other UserImg tasks
that stock would have created (e.g. `T_P_APP_FILE_TASK`) are only started if
Phase 1 shows the kernel or modem depends on them.

Two power-on paths need their own handling, because stock decides them inside
`APP_Task` (`restart = 0x880d9fb8()`): **charger plugged in while off** and
**alarm power-on**. WeaverOS must show a charging screen and power back off
correctly, otherwise the phone would boot fully every time a charger is
plugged in.

## Phases

Each phase ends with one image the owner flashes and tests; the next phase
starts only after it works. Every image is built from the phone's own
`user.bin` (sha256 `efb33902…e8cf`, now in the project files and matching the
2026-11-06 backup) with `src/re/userimg_image.py`.

**Phase 0. Recovery baseline (no flashing).** Re-check the restore path with
the read-only tools: `scripts/userimg-readback.sh` matches the backup, the
`userimg-write.sh` restore command is ready with the stock sha, and the owner
has the backup file on the laptop. The itel-dump tool (PR #4) already proves
the hold-`*` route works on this phone.

**Phase 1. Map `APP_Task` (desk work, cloud).** From `user.bin`, disassemble
`APP_Task` init and the service init `0x88a5fc1c`, and classify every call as
keep (hardware, modem, NV, watchdog, kernel callbacks) or drop (UI). Record
which UserImg functions the kernel's 322 veneers reach and which tasks stock
starts. Output: a table in this doc plus the new addresses in the firmware map
(`os/userimg/src/fw/`, docs/25). Biggest unknown: how tangled the service
manager is with UI code.

**Phase 2. WeaverOS owns the screen and keys (first flash).** Stop calling
`STOCK_UPDATE` and every stock drawing path; WeaverOS initialises the LCD
path it needs and flushes directly. Keys come straight from the keypad
signals. Stock still inits underneath, so calls keep working through the
existing hand-back. This also ends the flicker for good. (Shares code with
the flicker fix; see "Coordination".)

**Phase 3. WeaverOS owns the services.** Battery and RTC through kernel APIs
(`CHGMNG_GetModuleInfo`, `TM_GetSysTime`), idle/backlight/battery saver,
calls and SMS through `CC_*` / `MNSMS_*` with a WeaverOS signal layer
(docs/17, docs/23), audio and ringtones, NV storage for settings, charger-off
and alarm power-on. Each piece is tested while stock is still there as a
fallback.

**Phase 4. Boot straight into WeaverOS (second flash).** Patch the top of
`APP_Task`, run only the "keep" init list, run WeaverOS's own loop. Stock UI
is never initialised. Test list: cold boot, charger-off boot, alarm,
incoming/outgoing call, emergency call, SMS in/out, low battery, a night idle
(watchdog), USB plug.

**Phase 5. Remove the stock hand-back.** Only after Phase 4 passes the whole
test list. The `*`+`#` escape becomes a WeaverOS safe mode (minimal dialler
and reboot) instead of stock, since stock is no longer initialised. Recovery
from anything worse is re-flashing the stock UserImg through hold-`*`.

## Risks and recovery

| Risk | How likely | What protects us |
| --- | --- | --- |
| Hard brick | Very low | Only UserImg is written. The hold-`*` listener runs in KernelImg before UserImg is even mapped (docs/14 Q1), and BOOT1 never reads UserImg. Restore = `scripts/userimg-write.sh` with the backup. Boot-ROM recovery exists too but is untested on this phone. |
| Boot loop (silent watchdog reset, repeating logo) | Likely during Phases 2 and 4 | Same restore path. Every image goes through the FP/alignment verifiers (docs/22) and is tested from RAM where possible first. |
| Calls or emergency calls stop working | Medium in Phase 4 | Stock hand-back stays until Phase 5; emergency call is on the Phase 4 test list. |
| Phone powers on fully whenever a charger is plugged in, or alarm boot breaks | Medium | Handled explicitly in Phase 3. |
| NV/settings damage | Low | WeaverOS never writes the calibration, IMEI or modem NV partitions; only UserImg is ever flashed. Settings writes go through the stock NV API only. |
| `user.bin` mismatch | Low | Every image is built from the phone's own dump; the stock PAC is a different build (docs/24, docs/25). |

Recovery in one line: hold `*`, plug in, run the restore with the backup
`user.bin` (sha `efb33902…e8cf`). The phone is back to stock in about a
minute.

## Option B, for the record: no stock kernel at all

Flash a standalone WeaverOS (the RAM-mode build, `os/phone`) as KernelImg.
It would boot fast and be fully ours, but: no calls, SMS, 4G or FM (the modem
stack is in the stock kernel, docs/11, docs/26); it removes the hold-`*`
listener, leaving only BOOT1 auto-download and the untested boot ROM for
recovery; and it breaks the AGENTS.md rule against writing KernelImg. Worth
revisiting only if the phone is ever meant to be a non-phone device.

## Coordination

The flicker fix (another thread) is gating the `ui_layer.c` blit path in the
hosted image. That fix ships first and stays useful until Phase 2 replaces
it. This plan only adds this doc for now; Phase 1 and 2 code will build on
the flicker branch once it lands, so the two do not edit `host.c` or
`userimg_patch_plan.py` at the same time.
