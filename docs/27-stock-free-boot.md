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

Target (revised after Phase 1, see "Phase 1 findings": the takeover point
moves from the top of `APP_Task` to its main loop). The original idea was one
patch at the top of `APP_Task` jumping into a WeaverOS entry that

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

**Phase 4. Boot straight into WeaverOS (second flash).** Replace the
`APP_Task` main loop with WeaverOS's own loop and signal filter (see
"Phase 1 findings"). Stock UI never gets a key or a frame on the panel. Test list: cold boot, charger-off boot, alarm,
incoming/outgoing call, emergency call, SMS in/out, low battery, a night idle
(watchdog), USB plug.

**Phase 5. Remove the stock hand-back.** Only after Phase 4 passes the whole
test list. The `*`+`#` escape becomes a WeaverOS safe mode (minimal dialler
and reboot) instead of stock, since stock is no longer initialised. Recovery
from anything worse is re-flashing the stock UserImg through hold-`*`.

## Phase 1 findings (2026-11-09, from the phone's `user.bin`)

Static reading of `user.bin` (sha256 `efb33902…e8cf`) with the new read-only
tool `src/re/userimg_map.py` (`callers`, `strings`, `kids`, `apptable`,
`apptask`). The kernel image was not available, so anything that needs
kernel RAM (which handler sits in each app struct) is still open. Names come
from assert file names and trace strings next to the code; "inferred" marks
guesses.

### APP_Task (`0x88A5FDEE`, mmimain.c)

Common init, in order, before the power-on switch:
`0x88A5F858(0x1000)`, `0x882B4020`, `0x88A600B4` (module init: about 50
module register calls), `0x88391ABC` (user NV registration),
`0x88A61A54` (mmk_modinfo.c), `0x88AF83C2` + `0x88AF937E`
(mmi_resource.c), `0x88A5FBE6` (MMK queue and early services),
`0x88A9A898`. Then `restart = 0x880D9FB8()` (kernel power-on reason) picks
one of five paths through a `tbb` at `0x88A5FE80`:

| Reason | Case | Calls `APP_RegisterPsService` (radio)? | Meaning (inferred) |
| --- | --- | --- | --- |
| 1, 4 | `0x88A5FE8A` | yes | Normal power-on (power key / software restart) |
| 2 | `0x88A5FEBE` | no; calls `0x88A9A90E(2)` | Alarm power-on (radio off) |
| 3 | `0x88A5FEDC` | no; calls `0x88A9FCA0` | Charger plugged in while off (charging screen, radio off) |
| 5 | `0x88A5FF00` | yes; may call `0x883896F0(1,1)` (leads to `MMIAPIPHONE_PowerOnPs`) | Restart after a reset, powers the radio silently |
| 0, ≥6 | `0x88A5FF7A` | no; `0x88B2FF98` (mmi_default.c) then `0x880D9DC8` | Unknown/abnormal; looks like power-off |

All paths then run `0x88B2FD1A(1)` (backlight timer), `0x880F26D6`, the
watchdog registration `0x88B49924(…, 0x2BF20)`, `0x8845E3E8`, and the main
loop. The charger and alarm paths are real separate boots WeaverOS must
handle (Phase 3).

### How the main loop routes signals (`0x88B0A778`)

It switches on the **sending task** at `sig+0x0C`:

| Sender | Goes to | What it is |
| --- | --- | --- |
| 2 (T_KPDSVR) | `0x8854BF04` `MMK_DispatchMSGKbd` (mmk_kbd.c) | Keys → stock windows. WeaverOS already swallows these. |
| 0x0B | dropped | — |
| 0x15 (P_APP itself), ids `0xE10C`, `0xE10D`, `0xE1xx` | `0x8838E290`, `0x880468D0`, `0x88B2FFF2` (mmi_default.c) | MMK timers and internal events |
| anything else | `0x88B0A668` | **Radio/system signals → stock "apps"** |

`0x88B0A668` walks a 228-entry table at `0x886E1D78` of
`{u16 first_id, u16 last_id, app*}` and calls `app->handler(app, id, sig)`
until one returns 1. The app structs are in RAM (filled in at init), so the
table says **which signals go to which app**, not yet the handler address.
The main ones:

| App struct | Signal ranges | Who (from ranges and nearby code) |
| --- | --- | --- |
| `0x81CEE328` | `0xA101–0xA148` (SIM, network), `0x901–0x905` (battery/charger), `0xA401–0xA40D`, `0xA501–0xA5FF`, `0xAF02–0xAF1A` and more (32 ranges) | Phone app: SIM, network registration, PS power-on, charger |
| `0x81E3AE68` | `0xA15D–0xA1A2`, `0xA136`, `0xA252` | Call control (41311 `0xA15F` … 41317 `0xA165` are in here) |
| `0x820046B8` | `0xA1BE–0xA1DE`, `0xA10F`, `0x10F`, `0x113`, `0x115` | SMS (41416 `0xA1C8` is in here) |
| `0x81E422A8` | `0x604–0x607`, `0x50A–0x514`, `0xA13C–0xA13E`, `0xA151–0xA153`, `0xAA11–0xAA13` | Phonebook (`HandlePBPsMsg`, mmipb_app.c) |
| `0x81E44764` | 39 ids in `0xA1EF–0xA222` | Not identified yet |
| `0x81E44E0C` | 89 ids in `0x97xx` | Bluetooth |
| `0x81E425C8` | `0xA1E4–0xA1F6`, `0xA260` | Network time / settings (`HandleReasonDescInd`, SNTP) |
| `0x8200F94C` | `0xB201–0xB204` | Audio service (`AP_DispatchSignalToAPSrv`) |

### What this changes in the plan

- **Radio start-up lives in the stock phone app, not the kernel.** The
  PS power-on (`MMIAPIPHONE_BootPowerOnPs`, `MMIAPIPHONE_PowerOnPsOnSimCnf`)
  runs from the phone app's handlers when the SIM signals arrive. So
  "keep only the kernel" cannot mean dropping every stock app: the phone,
  call, SMS, phonebook and audio apps have to keep receiving their signals,
  because they hold the radio state machines.
- **But those apps also open stock windows** (the incoming-call screen, SMS
  pop-ups, SIM PIN prompt). That is the real work of Phase 3: for calls,
  SMS and PIN, WeaverOS answers the signal itself (kernel `CC_*` /
  `MNSMS_*`, docs/17) and does not forward it, and forwards only the pure
  service signals (SIM ready, network, battery, phonebook, time).
- **The takeover point is the loop, not the top of APP_Task.** The init
  calls are shared by UI and services in ways a static read can't untangle
  safely (one module-init function registers ~50 modules). The lower-risk
  design for Phase 4 is: keep stock init as is, then replace the main loop
  with WeaverOS's own loop that
  - never calls `MMITHEME_UpdateRect` (`0x882CE7FA`, mmitheme_update.c, the
    stock screen flush) once WeaverOS owns the panel,
  - never forwards keypad signals (sender 2),
  - forwards radio signals to `0x88B0A668` through a WeaverOS filter
    (forward / handle / drop per range, from the table above),
  - still runs the MMK queue and timers, because the service apps use them.
  Stock windows that the startup opens then exist but never get a key, never
  get flushed, and can be closed once WeaverOS is up. Taking over the top of
  APP_Task stays a later option once the device census below shows which
  init calls are UI-only.
- **Why WeaverOS's flush only works after `MMITHEME_UpdateRect`** (docs/22)
  is still open. That function takes `MMI_UPDATE_MUTEX` (`0x882CE39C`),
  checks panel state (`0x88B2EE90`) and blends the layers
  (`0x882CE6E2`). Phase 2 has to find which part the panel path needs.

### Next: a signal census on the phone

Static reading cannot say which MMK messages and timers the service apps
need, or which stock windows exist after boot. The next image is a
diagnostic build (on top of the flicker fix, PR #6) that counts, per signal
id and sender, what reaches `0x88B0A778` and `0x88B0A668` and which app
claimed it, and shows the counts on a WeaverOS debug screen. It changes no
behaviour. That gives the forward/handle/drop table for Phase 3 from real
traffic: boot, SIM, network, an incoming call, an SMS.

### Census build (2026-11-09)

Implemented: `host.c` keeps a 96-entry `(code, sender) -> count` table in the
`Host` block (`census_note` on every signal reaching `wos_entry_ext_signal`
once the host exists, marked `W` when WeaverOS swallowed it). The shell shows
it under Settings -> Signal census through `Platform::signal_census`
(`wos_census_text`; `glue.c` has a weak empty version for builds without a
host). Routing is unchanged. Limit: counting starts when the host is claimed
(~12 s after boot), so the earliest SIM/network signals are not seen.

Image `68d21f19b260cdd3d58b9e7bb01c604840c23c134c6335956f07d6e48c1f43e2`,
built with `scripts/build-weaveros-host.sh` and the pinned flake toolchain
(cloud: rust-overlay overridden to a local git checkout of the locked rev,
because the tarball fetch is blocked). FP check: 75,699 instructions, 0
violations. Alignment verifier: 0 unaligned accesses, layer gate OK, stack
peak 2,056 bytes. **Not device-tested.**

The verifier still ends with `to_stock=1`: the shell "panics" in
`Framebuffer::add` (`fb.rs:152`) with a range that is in bounds. Traced in
Unicorn: at the loop's `cmp r1, r2` (`0x88ce2cfc` in this build) CPSR is
`0x20003df3`, i.e. the IT-state bits are set outside any IT block (stale from
the loop's `it cs`), so the compare is skipped as a failed condition and the
bounds branch is taken with valid values (start `0xfc35`, end `0xfc3c`, len
`0x12c00`). That is a Unicorn IT-state bug, not a code bug; `fb.rs` is
unchanged since the device-proven image `edc9189b`.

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
