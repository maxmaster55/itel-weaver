# History: RAM mode and hosted WeaverOS

Superseded by Linux. Kept for the evidence and the reasoning behind today's design.

## Contents

- [Modification plan — replacing the OS on the itel IT9220](#03-modification-plan)
- [WeaverOS: missing features](#06-weaveros-missing-features)
- [Reuse plan for native WeaverOS libraries](#12-library-plan)
- [WeaverOS Stage 1 Standalone: Architecture & Verification](#16-weaveros-standalone)
- [Native microSD storage in the WeaverOS RAM image](#09-native-storage)
- [Phone test checklist (RAM mode)](#13-phone-test-checklist)
- [WeaverOS inside the stock UserImg](#15-userimg-integration)
- [UserImg boot-loop review and correction — 2026-11-06](#19-userimg-bootloop)
- [Exact kernel heap and floating-point evidence](#19-heap-evidence)
- [Separate native UserImg boot-animation diagnostic](#20-boot-animation)
- [Hosted WeaverOS: why it reboots, what is proven, what to do next](#22-hosted-reboot-findings)
- [Stock UI flicker and removing the stock MMI (2026-11-07)](#24-flicker-and-stock-removal)
- [Stock Cloud Phone, stock menu shortcuts and the itel hub (2026-11-10)](#33-stock-cloud-phone-and-hub)
- [SD card and flashlight in the hosted build](#37-hosted-sd-card-and-flashlight)
- [Sound and microphone in the hosted build](#39-hosted-sound-and-microphone)
- [Handoff log (2026-11-06 to 2026-11-14)](#handoff-log)
- [RAM-mode architecture overview (old PROJECT.md)](#project-overview)

<a id="03-modification-plan"></a>

## Modification plan — replacing the OS on the itel IT9220

### TL;DR

**The kernel image is not signed. We can replace the OS wholesale.**

BOOT1 loads `KERNEL_IMG` from NAND and checks exactly two things — the `DHTB`
container magic and its version field. There is no RSA, no hash, no CRC, and no
secure-boot chain in the path between NAND and the kernel entry point. A
purpose-built kernel of our own, wrapped in the right container, is loaded and
executed exactly like the stock one.

That is the difference between "I want to make my own OS" being a fantasy and
being a project.

### The evidence

Reverse engineering `BOOT1` (`work/BOOT1.elf`, IDA 9.5, Hex-Rays) gives the
kernel loader, `sub_80001D7E`:

```c
int sub_80001D7E()                     // 0x80001D7E
{
  if ( sub_8000365C(0, 3, &v2, 0) == 0        // open NAND partition type 3 = KERNEL_IMG
    && sub_80003742(v2, v3) == 0 )            // read the DHTB header
  {
    v0 = sub_800037AE(v2, 0, 1, 0x80145D70);  // read first block -> RAM 0x80145D70
    if ( v0 == 0 || v0 == 4 )
    {
      if ( MEMORY[0x80145D70] == 0x42544844    // magic == "DHTB"
        && MEMORY[0x80145D74] == 1 )           // version == 1
      {
        sub_80001FE4("kernel img size : %d\n", MEMORY[0x80145DA0]);   // payload_len
        if ( sub_80001D38(v2, 0x80E65E00, 0,
                          (MEMORY[0x80145DA0] + 511) / v4 + 1, v4) != 0 )
        {
          sub_80003960(v2);                    // close partition
          return 1;                            // -> "load kernel suc"
        }
        sub_80001FE4("copy_img failed\r\n");
      }
      else
      {
        sub_80001FE4("invalid kernel img magic\r\n");
      }
    }
  }
  return 0;
}
```

And the caller, `sub_80001B70`:

```c
v10 = sub_80001D7E();                 // load the kernel
sub_80003606(0);
if ( v10 == 1 )
{
  sub_80001FE4("load kernel suc\n");
  sub_80001FE4("run kernel:%x\n", sub_80002AFC(...));
  sub_80000070(0x80E66000);           // jump to the kernel
}
```

#### What the loader does NOT do

A scan of the whole of BOOT1 for cryptographic constants came back empty:

| Primitive | Constants searched | Found |
|---|---|---|
| MD5 | `0x67452301`, `0xefcdab89`, `0x98badcfe`, `0x10325476` | none |
| SHA-1 | + `0xc3d2e1f0` | none |
| SHA-256 | `0x428a2f98`, `0x71374491`, `0xb5c0fbcf`, `0xe9b5dba5` | none |
| AES | `0x63636363`, `0x7c7c7c7c`, `0x77777777` (Te0/rcon) | none |
| CRC32 | `0xedb88320`, `0x04c11db7` | none |
| RSA | `65537` | none |

The image copy (`sub_80001D38`) is a plain block copy with no checksum:

```c
BOOL sub_80001D38(int part, int dst, int blk, int nblk, int blksize)
{
  if ( sub_800037AE(part, blk, 1, 0x80145D70) == 0 || ... == 4 )
  {
    memcpy(dst, 0x80145D70, blksize);
    if ( nblk == 1 ) return true;
    return sub_800037AE(part, blk + 1, nblk - 1, dst + blksize) == 0 || ... == 4;
  }
  return false;
}
```

#### Addresses

| Symbol | Value | Meaning |
|---|---|---|
| DHTB header in RAM | `0x80145D70` | where BOOT1 stages the container header |
| Kernel load address | `0x80E65E00` | where the partition image is copied to |
| Kernel entry point | `0x80E66000` | load base + `0x200`, i.e. right after the DHTB header |
| Stack pointer at entry | `0x800A0000` | set by BOOT1 (`MOV SP, R2`, R2 = 0x800A0000) |
| UART handle | `0x8014120C` | function pointer, called first thing in BOOT1 |
| Boot1 UART base | `0x8014120C` → `+0x20` → device struct → reg block | DATA at +0x00, STATUS at +0x0C (bit 0xFF00 = TX busy) |

### The DHTB container (confirmed against the loader)

```
offset  size  field
0x000   4     magic      "DHTB"   (0x42544844)   <- the only thing that is checked
0x004   4     version    must be 1                <- the only other thing checked
0x008   0x28  reserved (zero)
0x030   4     payload_len
0x034   0xCC  reserved (zero)
0x100   0x100 reserved (zero)
0x200   N     payload    the actual code
```

Verified on all six code images in the firmware:
`payload_len == filesize - 0x200`, and the bytes at `0x100..0x200` are all zero.

Loader arithmetic: `nblocks = (payload_len + 511) / blksize + 1` — one extra block
for the 0x200-byte header, rounded up to the flash block size.

### Boot chain context

```
SoC boot ROM (in silicon, immutable)
  └─ FDL1   (NAND type 0x6200)          first-stage loader, trains DDR
       └─ FDL2 (NAND type 0x80100000)    second-stage loader, owns the NAND
            └─ BOOT0 (0x80000001) / BOOT1 (0x80000002)
                 └─ TF_LOAD  (0x90000024)   TrustZone
                 └─ KERNEL_IMG (0x80000003)  <-- we replace this
                      └─ USER_IMG (0x80000004)  the phone UI application
```

BOOT1 also does the clock setup, FTL/SCI load and NAND geometry parsing before
handing over, so by the time our kernel runs, DDR is already trained and the
flash translation layer is loaded.

### What we need to build

#### Milestone 1 — a kernel that proves it runs

Bare-metal ARM (C or Rust) that:

1. Is entered at `0x80E66000` with SP = `0x800A0000`.
2. Writes a banner to the UART.
3. Reads the DHTB header it was launched from (to print its own size).
4. Spins.

Package it as DHTB, rebuild the `.pac`, flash, confirm the banner on the UART
(or on screen if we get the LCD up). **Keep the stock `KERNEL_IMG` safe so we can
always fall back.**

#### Milestone 2 — peripherals

- UART: find the base address (BOOT0/FDL1 do raw MMIO; BOOT1 goes through a HAL)
- Timer (for a scheduler)
- GPIO (for the keypad matrix and LCD backlight)
- NAND (read the USER_IMG ourselves, or reuse the FTL the loader already set up)
- LCD (240×320 TFT — the controller type is still unknown; there may be a frame
  buffer at a fixed address)

#### Milestone 3 — replace the phone application

Two options, in increasing order of ambition:

1. **Patch the existing USER_IMG/MMIRes.** The UI resources are a `sres0001`
   container; strings, images and themes can be edited directly. This gives a
   visibly "custom" phone quickly and safely.
2. **Write our own UI.** Once the kernel is ours, the phone application is just
   another thing we load and run.

### Where the register map comes from

The stock kernel (`KERNEL_IMG`, 12.2 MB) contains the full Unisoc driver set for
this SoC — LCD, keypad, audio, NAND, USB, the lot. Decompiling it is the fastest
route to a trustworthy register map, and it is also the "regenerate its code"
step: we get C-like pseudocode for the whole OS.

Practical order:

1. `BOOT0` / `FDL1` — small, raw MMIO, easiest to read → UART + clock + DDR base.
2. `KERNEL_IMG` — the big one. Load in IDA, let it auto-analyse, then work
   through the driver modules. This is where the LCD controller and the keypad
   matrix layout live.

### Rules for not bricking the phone

- Always keep the stock `.pac`. It is the only guaranteed recovery.
- Back up NV (IMEI + calibration) before the first flash. Losing IMEI means no
  network. `docs/boot-flash-recovery.md` has the commands.
- Develop the kernel as a **separate partition** if possible, so a bad kernel
  does not brick the phone. The XML has spare partition types
  (`HYP` 0x90000022, `TOS` 0x90000023, `APN` 0x9000001b) that the stock
  firmware does not use — but note BOOT1 hard-codes type 3, so testing a
  different partition means patching BOOT1 too.
- Never interrupt a flash.
- Expect a factory reset every time.

<a id="06-weaveros-missing-features"></a>

## WeaverOS: missing features

As of 2026-11-06. Sound design and simulator audio are now implemented;
see `docs/ui-and-apps.md`.

Latest device status (2026-11-07): hosted image `90c850d6` boots, draws and
navigates on the phone after rebuilding Rust and its standard library with
strict alignment. The owner also confirms the subsequent `edc9189b` screen ownership/panel-wake
build works. Calls and SMS still need integration and device validation. See `docs/handoff.md` and `docs/history.md`.
The tables below are historical RAM-mode status; they do not establish working
hosted calls, SMS, data or audio.

The WeaverOS shell runs on the itel IT9220 from RAM at about 29 fps, but
only as a UI. It has no modem, sound, storage or battery gauge yet.
Nothing is flashed: unplugging brings back the stock phone.

Most missing items wait on one piece of work, the **MOCOR integration**:
running the shell on top of the stock kernel (KernelImg), which already
drives the modem, audio, FM, SD card, SIM and charger. See
`docs/device.md`.

### Where it stands

| Area | On the phone (RAM mode) | In the simulator |
| --- | --- | --- |
| Boot animation, home clock, launcher, screen transitions | Works | Works |
| Settings (every option), lock screen, PIN, sleep | Works; settings lost on unplug | Works |
| Keys: arrows, softkeys, digits, green, long press, repeat | Works; red key untested | Works |
| Text size (small, medium, large) | Works | Works |
| Contacts, dialer, call history, messages | Screens only | Fake data |
| SIM services (STK) | Says there is no SIM link | Fake carrier menu |
| Reader, files | Built-in text files; other decoders unavailable | Text/HTML/calendar, images, PDF/document text, vCards, archive listings and media playback; see `ui-and-apps.md` |
| Agent | Screen only | Screen only |
| Ringtone/message preview, keypad tones, alarm sound | Explains audio is unavailable | Shared synthesis; session and individual WAV exports |

### Phone basics

All of these need the MOCOR integration (the stock `MN*` modem APIs).

| Feature | Missing part | Notes |
| --- | --- | --- |
| Calls | Dial, answer, hang up, in-call screen, mute, speaker, hold, DTMF | The dialer already calls `Platform::dial` |
| Incoming call screen | Ringing UI, any-key answer, call waiting | Settings already exist |
| SMS | Send, receive, inbox and threads, delivery reports, notifications | Only a compose screen exists |
| SIM contacts | Read and write the SIM phonebook (ADN), show them in Contacts marked "SIM" | Asked for by the user |
| Phone contacts | Store on the phone, import/export `.vcf` | Only kept in RAM today |
| Call history | Real log from the modem | The UI is done |
| SIM Toolkit | Connect the STK screen to the SIM's real proactive commands | The UI is done (`screens/stk.rs`) |
| Signal, operator, dual SIM | Real bars, operator name, SIM 1/2 choice | Settings already exist |
| Emergency calls | Dialing 112/122 from the lock screen | Not started |
| USSD | `*#...#` codes, for example balance checks | Not started |

### Connectivity

| Feature | Missing part | Notes |
| --- | --- | --- |
| Mobile internet | Data connection (APN) through the modem | Needs MOCOR |
| Wi-Fi | Scan, connect, saved networks | The chip is driven by stock WCN firmware |
| Bluetooth | Pairing, audio, file transfer | Same chip as Wi-Fi |
| Hotspot | Share mobile data | Setting exists only |
| Agent link | HTTPS to the WeaverOS relay on the tailnet via Tailscale Funnel | Agent screen shows a placeholder answer |
| Full Tailscale node | WireGuard on the phone | Deferred: too heavy for now |

### Media

| Feature | Missing part | Notes |
| --- | --- | --- |
| Sounds | Phone audio output and real incoming-call/message triggers | Five ringtones and five notification tones, preview picker, keypad and alarm audio done in simulator |
| Music player | Library by folder, artist and album; playlists; shuffle and repeat; equaliser; resume; sleep timer; lock-screen controls | Asked for by the user |
| Video player | Play common feature-phone formats (MJPEG/AVI, 3GP); seek, resume, brightness and volume while playing | Asked for by the user |
| FM radio | Scan, save stations, favourites, record, speaker or headphones (the headphone cable is the antenna) | Asked for by the user; needs the FM chip via MOCOR |
| Camera | Photo and video capture, gallery | Later, by the user's choice |
| Opening file types | Phone storage/decoders; full document layout, archive extraction, encrypted formats | Common formats and info/hex fallback implemented in simulator; see `ui-and-apps.md` |
| Voice recorder | Record and play memos | Not asked for; common on stock phones |

### System

| Feature | Missing part | Notes |
| --- | --- | --- |
| Battery | Fuel gauge percentage, charge detection, low-battery warning | The charging animation is ready |
| Real clock | Read the RTC and network time (NITZ) | In RAM mode the clock starts at build time |
| Storage and SD card | Read and write files, free space | RAM mode only has built-in files |
| Saved settings | Keep settings across restarts | `Prefs` text format is ready; needs storage |
| Sound hardware | Speaker, earpiece, headphones, vibration motor, volume keys | Needed by everything in Media |
| USB modes | File transfer (mass storage), keyboard and mouse (HID) | Selector UI and the HID confirmation are done |
| Self-update | Download and install a new WeaverOS build, or have an agent fix a bug and reinstall | The user said this can wait |
| Apps runtime | wasmi with the renamed `weaver` ABI, to run wasm apps | Not started |
| Boot | Start WeaverOS from flash instead of RAM | Last step; never write BOOT0, BOOT1 or KernelImg |
| Screen off | Real low-power sleep instead of backlight off | Matters for battery life |

### Polish and checks

- **Glow on the real screen.** The additive glow around embers and icons shows in the simulator but is too faint on the phone's LCD. It needs tuning on the device.
- **Stock settings comparison.** Pull the menu text from the stock UserImg backup and add any setting WeaverOS still lacks.
- **Red key.** Now polled through `keypad_read_pb()`; still needs checking on the phone.
- **Loading the image.** Loading it into RAM failed twice with `LIBUSB_ERROR_IO` and worked with `SPDARGS="--verbose 1"`. The cause is still unknown.
- **Contacts list at Large text.** The selection bar looked misplaced in one simulator snapshot, probably caught mid-transition. Check it on the phone.

### Order of work

1. Sounds: simulator done; phone output waits on MOCOR audio.
2. Stock settings comparison.
3. Music player, video player, FM radio and file viewers: UI and decoders in the simulator.
4. MOCOR integration: name the kernel veneers, find the UI entry point, then build calls, SMS, SIM contacts, STK, battery, clock, storage and audio on top of it.
5. Connect the media apps to real audio and FM.
6. Agent relay over the tailnet.
7. USB file transfer and HID.
8. Apps runtime, self-update, booting from flash.

<a id="12-library-plan"></a>

## Reuse plan for native WeaverOS libraries

Primary upstreams checked on 2026-11-06. These are candidates for the real
Cortex-A7 RAM image; no simulator-only backend can establish device support.
Memory figures below are upstream claims or explicit estimates, not measured
phone budgets. Keep the existing soft-float C/Rust ABI; initially disable
SIMD, then benchmark hardware floating point/NEON separately.

| Need | Candidate and license | Memory/build fit and decision |
| --- | --- | --- |
| JPEG photographs | [TJpgDec R0.03](https://elm-chan.org/fsw/tjpgd/00index.html), permissive ChaN notice (retain copyright) | First choice: C99, approximately 3.5 KiB working area, block output and 1/2/4/8 scaling. RGB565 can go directly into a bounded picture buffer. Baseline JPEG only; progressive/lossless need an honest unsupported error. [Application notes](https://elm-chan.org/fsw/tjpgd/en/appnote.html). |
| WAV playback | [dr_wav](https://github.com/mackron/dr_libs/blob/35b5c392cc15456736c440a68dbe073178bbffe0/dr_wav.h), MIT-0 or public domain | Single C header; custom read/seek/tell and allocation callbacks; disable stdio. Stream short PCM blocks rather than loading a whole track. Start with PCM WAV; decoded-buffer size is an embedding choice, not a fixed upstream RAM guarantee. |
| MP3 playback | [dr_mp3](https://github.com/mackron/dr_libs/blob/35b5c392cc15456736c440a68dbe073178bbffe0/dr_mp3.h), MIT-0 or public domain | Convenient ready-made streaming/seek API, based on minimp3. `DR_MP3_NO_STDIO` and `DR_MP3_NO_SIMD` suit the first native build. Use custom allocation and bounded PCM queues; measure decoder state, allocation peak and underruns on device. Preferred complete streaming interface. |
| Smaller MP3 alternative | [minimp3](https://github.com/lieff/minimp3/tree/ea99364f61c14656440e8d77e9c233ccf3124633), CC0/public-domain dedication | Frame API avoids a custom codec. Upstream recommends about 16 KiB compressed input for reliable synchronization; maximum signed-16 PCM frame is 4,608 bytes, plus decoder state/stack. Floating-point internals require benchmarking. `MINIMP3_ONLY_MP3`/`MINIMP3_NO_SIMD` reduce scope. Choose this **instead of**, not alongside, dr_mp3. |
| PNG and progressive JPEG | [stb_image](https://github.com/nothings/stb/blob/d14d46f6b44456eb88beac58cba833a4135d4c89/stb_image.h), MIT or public domain | Useful later with `STBI_NO_STDIO`, JPEG/PNG-only selection, capped custom allocators and dimension checks. It allocates source-sized decoded images: scaling afterward does not cap memory. A 4,000×3,000 RGBA image alone is about 46 MiB, unsuitable for this phone. TJpgDec is a better first JPEG path. |
| Wasm apps | [Wasmi v2.0.0](https://github.com/wasmi-labs/wasmi/tree/2970aa871cc1001b57b267ccecdcd1e42306199e), MIT OR Apache-2.0 | Rust `no_std` interpreter with allocation, validation and fuel metering; no JIT or executable memory requirement. Rust ≥1.86. Start with defaults off, `stable`, `validate`, `portable-dispatch`; add only explicit `weaver` imports. Exclude WASI/std/wat/memory64 initially. [Feature definitions](https://github.com/wasmi-labs/wasmi/blob/2970aa871cc1001b57b267ccecdcd1e42306199e/crates/wasmi/Cargo.toml). |

Wasmi memory includes translated bytecode, runtime stacks and guest memory;
there is no verified fixed footprint for our workload. Set fuel per invocation,
module-byte limits, guest-memory limits and instance/table limits before
accepting app files. A provisional 1 MiB guest cap is an embedding decision,
not a promise that total runtime RAM is 1 MiB. Cross-build and measure against
the RAM image's 3 MiB code+BSS region and actual heap. The upstream
[usage guide](https://github.com/wasmi-labs/wasmi/blob/2970aa871cc1001b57b267ccecdcd1e42306199e/docs/usage.md)
contains an older 0.32 dependency example; use the pinned manifest/API instead
of copying its version literally.

### Reproducible source choices

The four Git hashes above were verified against the primary GitHub API;
Wasmi's hash is the published `v2.0.0` tag. Pin those exact revisions rather
than moving branches; they remain candidates until native cross-build/tests.
TJpgDec's author distributes archives rather than a canonical Git repository:
[`tjpgd3.zip`](https://elm-chan.org/fsw/tjpgd/arc/tjpgd3.zip) fetched for inspection
has SHA-256 `052fe3efbc9a8be29f31597ad009c5b51a4f6905878eb28569e0ab3d46d0c013`.
Record/apply the author's [May 2023 patch](https://elm-chan.org/fsw/tjpgd/patches.html)
if selecting the affected fast grayscale configuration. Retain source notices
and record configuration alongside every vendored library.

### Hardware work libraries do not replace

Image decoding can use the existing display and microSD path immediately.
Audio decoding produces PCM; sound still requires a verified UMS9117
speaker/codec/I²S/DMA path or working MOCOR audio calls, power/routing/volume
control and a bounded queue. A portable playback library cannot infer those
registers. MIDI/FM, calls, SMS and SIM services similarly still need real
hardware or stock-kernel APIs. Prefer existing verified vendor drivers and
MOCOR interfaces before implementing peripheral drivers from guesses.

Suggested sequence: baseline JPEG → PCM WAV output after audio hardware works
→ streaming MP3 → bounded PNG/progressive JPEG → metered Wasmi apps. Reuse
container/decoder code and keep device adapters small; benchmark each addition
on the RAM image before expanding formats.

<a id="16-weaveros-standalone"></a>

## WeaverOS Stage 1 Standalone: Architecture & Verification

Date: 2026-11-06  
Status: Both full WeaverOS candidates boot-looped despite offline checks. A separate C-only animation is the next diagnostic; see `history.md` and `history.md`.
Partition: `UserImg` only (`user-weaveros.bin`)  
Base: `dump/backup-20261106-093440/user.bin` (sha256 `efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf`)  
Failed output SHA-256: `26361d10d8866152c2afc41406d4d82c95ef3939a12292684a1fcd657751e727` (do not flash again).

The architecture and emulator transcript below describe the earlier build;
they do not establish successful device boot or working telephony. In
particular, panic/OOM fallback is not implemented: the panic handler spins.

---

### 1. Overview & Objective

Stage 1 runs **WeaverOS directly on the real itel IT9220 phone** on its own battery and power, without USB cable or RAM loader:
- Boots straight into WeaverOS shell (Living Pixels, Home screen, Launcher, Clock, Settings).
- Intercepts and swallows all keypad inputs so the stock MMI does not react.
- Presents frames directly to the LCD controller (`LCD_GetMainBuffer` at `0x81010609`, `LCD_InvalidateRect` at `0x80eaa149`).
- Keeps the entire underlying MOCOR RTOS kernel, radio, baseband, and drivers active and healthy.
- Safety net 1: Any incoming call (`41317` `APP_MN_SETUP_IND` or `41311` `APP_MN_CALL_START_IND`) immediately drops WeaverOS active control and switches to stock MMI so calls are answered normally.
- Safety net 2: Holding `*` and `#` simultaneously for 3 seconds escapes WeaverOS and returns to the stock MMI.

---

### 2. Solving the State Slot Blocker

#### The Constraint
UserImg flash memory (`0x88000000..0x89200000`) is mapped via small demand-paged read-only pages (`APX:AP = 111` in Cortex-A7 MMU). Any attempt to write to static variables in flash triggers a Data Abort. The WeaverOS blob must contain **0 bytes of `.data`** and **0 bytes of `.bss`**.

#### The Solution: ThreadX Thread Control Block
1. ThreadX stores the currently running thread pointer `_tx_thread_current_ptr` at `0x81C21F78`.
2. When the MMI task (`T_P_APP`, thread ID 21) runs, `*(uint32_t*)0x81C21F78` points to its `TX_THREAD` struct.
3. Offset `+100` (`0x64`, word 25) in `TX_THREAD` is `tx_thread_entry_parameter`.
4. In ThreadX, `tx_thread_entry_parameter` is read exactly once when the thread is spawned (`sub_80F376EC`) and is **never accessed or modified by ThreadX or MOCOR again**.
5. On boot, `init_state()` allocates `WeaverState` on the heap using MOCOR's `SCI_ALLOC_APP(sizeof(WeaverState), 0x44444444, "weaveros", 1)` (`0x8151E879`) and stores its pointer at `cur_thread[25]`.
6. Subsequent calls look up `WeaverState*` via `cur_thread[25]` and check `magic == 0x57454156 ('WEAV')`.

---

### 3. Vector Table & Patch Sites

The WeaverOS blob sits at `0x88cdb000` (within unallocated NAND space past the stock payload).
The entry vector table (`os/userimg/src/entry.s`) is strictly aligned:

| Offset | Address | Function | Purpose |
|---|---|---|---|
| `+0x00` | `0x88cdb000` | `wos_entry_ext_signal` | External signal filter & keypad router |
| `+0x10` | `0x88cdb010` | `wos_entry_mmi_update` | Frame render and presentation trigger |
| `+0x20` | `0x88cdb020` | `wos_entry_lcd_gate` | Gates stock redraws while WeaverOS is active |

#### Patch Sites in Stock UserImg
Applied via `src/re/userimg_image.py build`:
1. `0x88a6004e`: `BL 0x88b0a778` -> `BL 0x88cdb000` (`APP_Task` external signal dispatch)
2. `0x88a5fffe`: `BL 0x882ce7fa` -> `BL 0x88cdb010` (`APP_Task` internal update)
3. `0x88a60064`: `BL 0x882ce7fa` -> `BL 0x88cdb010` (`APP_Task` post-signal update)
4. `0x882bae1c`, `0x882bae30`, `0x882bae86`, `0x882bae9c`: `BL 0x882baa14` -> `BL 0x88cdb020` (`GUILCD` redraw gate)

---

### 4. Verification in Unicorn Emulation

Ran `src/re/userimg_stage1_emu.py` against the full flashable `user-weaveros.bin`:

```
--- Test 1: First ext_signal hook call (key event 0x201 DOWN, Down arrow 0x05) ---
WeaverState pointer stored in tx_thread[25]: 0x82000000
WeaverState magic: 0x57454156 (expected 0x57454156), active: 1
ext_signal return value: 0x0 (expected 0 for swallowed key)
Test 1 PASS: WeaverOS initialized, key swallowed.

--- Test 2: mmi_update frame presentation ---
LCD invalidations recorded (first frame): 1
LCD invalidations recorded (total): 2
Last LCD invalidation: (0, 0, 0, 239)
LCD buffer non-zero bytes: 93227 / 153600
Test 2 PASS: Frame rendered and presented to LCD buffer.

--- Test 3: lcd_gate drops stock redraws while active ---
lcd_gate return: 0 (expected 0, dropped)
Test 3 PASS: Stock LCD flush gated.

--- Test 4: Incoming call (signal 41317) fallback to stock ---
After incoming call: active=0, PC reached=0x88b0a778
Test 4 PASS: Incoming call cleanly switched to stock MMI.

--- Test 5: Key combo escape (* and # held for 3s) ---
After 3s hold: active=0, PC reached=0x88b0a778
Test 5 PASS: 3-second *+# hold escaped to stock MMI.

========================================================
ALL 5 UNICORN EMULATION CHECKS PASSED WITH 100% SUCCESS!
========================================================
```

---

### 5. Build & Flash Instructions

#### Build Command
```sh
./scripts/build-weaveros-userimg.sh
```

#### Old Flash Command (withdrawn)
Do not use the prior image or a stale hash from these notes. Use only the
exact reviewed candidate hash and the owner's approval for a device test;
see the current handoff and boot-loop review. Agents never run the writer.

#### Safety Restoral (To restore stock at any time)
```sh
WEAVEROS_WRITE_SHA256=efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf \
  SPD_NOSUDO=1 scripts/userimg-write.sh dump/backup-20261106-093440/user.bin
```

<a id="09-native-storage"></a>

## Native microSD storage in the WeaverOS RAM image

Implemented and built on 2026-11-06. This is the real phone's C filesystem
adapter, not a simulator backend. `os/phone/storage.c` calls the UMS9117
SDIO0 driver directly. It exposes one removable microSD volume only; it
contains no internal-flash block device, flashing, formatting or partitioning
entry points. Deploy the image using the existing RAM loader only.

### Filesystem and build

The old reader accepted FAT32 only. The replacement uses FatFs R0.16,
upstream patch 2 with Zephyr fixes, vendored from
[`zephyrproject-rtos/fatfs`](https://github.com/zephyrproject-rtos/fatfs/tree/4f60a12c58c3de4246857ad87c40239ecd93349b),
commit `4f60a12c58c3de4246857ad87c40239ecd93349b`. Upstream source and its
permissive license notices are retained. `os/vendor/fatfs/VENDORED.txt`
records provenance; `ffconf.h` is the local configuration.

The build enables FAT12/16/32 and exFAT, UTF-8 long names (255 UTF-16 code
units, up to 765 UTF-8 bytes in directory listings), 512-byte sectors,
32-bit sector addresses, a shared sector cache and 16 object locks.
An aligned 512-byte bounce buffer protects the SDIO buffer alignment
requirements. Filesystem timestamps come from `wos_fat_time`, supplied by
the Rust phone adapter; the RAM clock starts at build time.

```
nix develop .#kernel -c os/phone/build.sh
```

This command passed with the native filesystem linked into
`os/phone/weaveros.bin` (200,664 bytes at the initial verification). Existing
fpdoom linker warnings about enum sizes, GNU-stack and RWX segments remain.

### Exact native-adapter verification

```
nix develop .#kernel -c os/phone/tests/test-storage.sh
```

The harness compiles the production `storage.c`, `fatfs.c` and `unicode.c`
with AddressSanitizer and UndefinedBehaviorSanitizer. Only the SDIO hardware
functions are replaced: every sector read/write goes to a generated disk
image with bounds checks. The test exercises the production mount, path,
read, write, list, copy, rename and recursive-delete code.

Images are generated with the pinned kernel shell's `dosfstools` and
`exfatprogs`, using 128 MiB volumes. A second copy of each volume is tested
behind an MBR partition starting at sector 2048. Independent read-only
`fsck.fat`/`fsck.exfat` checks inspect both layouts after operations.

| Format | Raw volume | MBR partition | Independent filesystem check |
| --- | --- | --- | --- |
| FAT16 | Pass | Pass | Clean |
| FAT32 | Pass | Pass | Clean |
| exFAT | Pass | Pass | Clean |

Checks include 19,000-byte multi-buffer file copies, offset reads and EOF,
empty files, overwrite refusal, explicit overwrite, 324-byte UTF-8 names,
eight-level recursive copy/delete, rename across folders, and persistence
after remount. FAT16/32 tests inspect the moved directory's actual on-disk
`..` cluster entry. Case, Unicode and FAT short-name aliases cannot bypass
the check against moving/copying a directory into its descendants. Missing
cards and injected read/write failures return errors. Drive prefixes, dot
components, trailing-dot/space aliases and attempts to remove the card root
are refused.

Scratch images and the test executable go under
`/mnt/data/agent-scratch/itel-storage`; successful image runs remove their
large images. No phone, USB device or internal flash is accessed by tests.

### Limits and live phone status

Live verification of this replacement on the phone is pending at the time
of writing. The previous running RAM image detected the SD card but its old
reader reported no supported FAT32 partition. Host image tests establish
filesystem compatibility and adapter behavior, but cannot establish SDIO
reliability on the physical card. The native replacement builds successfully
and is ready for a RAM load.

Operations are synchronous, so large copies can pause UI input. Copy/delete
are limited to depth 8 below the selected object and 20,000 processed
entries. The path buffer is 1,024 bytes. Directory listings stop at 4,096
entries; the current UI uses the same limit. Files larger than 2 GiB cannot
be opened through the current signed-size phone API, although FatFs itself
supports larger exFAT files. FAT12 is enabled but has not been independently
tested. GPT and sectors other than 512 bytes are not enabled.

Rename/move uses FatFs's real directory update and refuses overwriting an
existing destination. Recursive operations are not atomic: an error or
unplug can leave a partial copy or deletion, and failed low-level writes may
require checking the card on a computer. The adapter reports errors and
attempts to remove a failed partial destination file; it does not promise
rollback of an entire tree. Do not claim live card support until a new RAM
image has mounted and exercised the owner's actual card successfully.

<a id="13-phone-test-checklist"></a>

## Phone test checklist (RAM mode)

A checklist for testing the current WeaverOS build on the real phone, by
hand. Tick each box as you go.

**What RAM mode is.** The script loads WeaverOS into the phone's RAM and
starts it there. Nothing is written to the phone's flash. The stock
firmware is untouched.

**How to get the stock phone back.** Unplug the USB cable (or pull the
battery). The next power-on starts the stock phone as usual.

**What it does write.** It can write to the **microSD card**. Every
settings change saves `/.weaveros/prefs.txt` on the card, and the file tests
in section 8 create, copy and delete files. Use a spare card or back it up
first.

Every line below was checked against the code on 2026-11-06. File names in
*italics* show where.

---

### Before you start

- [ ] Tools are built (`AGENTS.md`, "From a fresh clone"). The script stops
      with `missing ...` if `tools/bin/spd_dump`, `tools/bin/libc_server`,
      `work/loaders/fdl1.bin` or `os/ramtest/work/pinmap.bin` is missing.
- [ ] No stray `spd_dump` is running (`pgrep spd_dump` prints nothing). A
      leftover one grabs the phone when you plug it in.
- [ ] For `SPD_NOSUDO=1`: the udev rule from `scripts/setup-flasher.sh` is
      installed. It is lost on reboot.
- [ ] The phone battery has some charge.
- [ ] A microSD card is in the phone. The phone reads FAT12, FAT16, FAT32
      and exFAT (*storage.c*, *docs/history.md*). NTFS and other
      file systems do not work.
- [ ] On the card, a folder `/test` (any name works; the code has no fixed
      paths) with:

  | File | What it tests | Limits in the code |
  | --- | --- | --- |
  | `photo.jpg`, small (under 1 MB) | JPEG viewer | Baseline JPEG only. Up to 4 MiB file, 16 megapixels (*image.c*) |
  | `big.jpg`, a 2-4 MB camera photo | Large JPEG, run it last | Same limits |
  | `progressive.jpg` (optional) | Error message | Progressive JPEG is refused |
  | `picture.bmp` | BMP viewer | Uncompressed 24- or 32-bit, up to 1024 x 1024 (*file.rs* `decode_bmp`) |
  | `picture.png` (optional) | Error message | PNG/GIF/WebP have no decoder on the phone |
  | `note.txt` | Text reader | First 512 KiB are shown |
  | `song.mp3` (optional) | Player error message | No audio in RAM mode |

- [ ] For a clean start, delete `/.weaveros/prefs.txt` from the card (if an
      earlier run made it). If you keep it, the phone starts with those
      settings, including any phone-lock PIN.

### Build and start

```sh
cd /mnt/data/proj/itel
nix develop .#kernel -c os/phone/build.sh      # ends with: ls -la weaveros.bin
APP=weaveros SPDARGS="--verbose 1" SPD_NOSUDO=1 scripts/phone-living.sh
```

1. Start the script first. It prints `==> step 1: plug in now, holding *`.
2. Hold `*` on the phone and plug in the USB cable.
3. Release `*` once loading starts (`==> step 2: FDL1 (stock) + weaveros.bin
   into RAM at 0x80100000`).
4. Loading takes about a minute. Then `==> step 3: libc_server ...`
   appears, and the phone's log follows in the terminal.

Notes:

- The phone clock starts at the **build time** (Cairo time). It runs from
  there. If you built an hour ago, the phone is an hour behind.
- If loading fails with `LIBUSB_ERROR_IO`, unplug and try again. Keep
  `--verbose 1`; without it loading failed twice.
- Ctrl-C stops `libc_server`. The phone keeps running until you unplug it.
- Press the red key briefly. Long holds of the power button were not
  tested in RAM mode.

Log lines worth knowing (*glue.c*, *os/phone/src/lib.rs*):

| Log line | Meaning |
| --- | --- |
| `key 0x00NN` | A keypad key went down (code table in section 2) |
| `key 0x8000 (power)` | The red key (power button) went down |
| `frames N, lcd N, draw N ms avg` | Every 5 s: frames drawn, LCD refreshes, draw time |
| `unmapped key 0xNNNN` | A key the shell does not know. Note it down. |
| `PANIC: ...` | The shell crashed. Copy the whole line. The phone freezes; unplug. |

---

### 1. Boot and display

- [ ] **Startup log.** In this order (*storage.c*, *glue.c*):
  - `WeaverOS: probing microSD`
  - With a card: `WeaverOS: SD sector0 sig=55aa partition=NN OEM=...`, then
    `WeaverOS: mount result=0 fs=N cluster=N sectors`. `result=0` means
    mounted. `fs` is 1 FAT12, 2 FAT16, 3 FAT32, 4 exFAT.
  - Without a card: `WeaverOS: card unavailable`
  - `WeaverOS: display 240x320`
  - `WeaverOS: shell ready`

  (`WeaverOS: expected a 240x320 panel` means the LCD setup is wrong. The
  shell stops there.)
- [ ] **Boot animation.** Cells fly in and form `WEAVER`. A light sweeps
      across it. `O P E R A T I N G   S Y S T E M` fades in below. After
      about 3 s it dissolves into Home.
- [ ] **Skip.** Any key during the animation ends it about 0.3 s later. That
      key does nothing else.
- [ ] **Home.** Big cell clock `HH:MM` (24-hour), the colon blinks each
      second. Date below, like `FRI  6 NOV 2026`. Under it, dim:
      `no network in this build`. Orange embers rise from a strata ground.
      Softkeys: `Apps` left, `Agent` right.
- [ ] **Status bar.** Time at left. At right: `--` for signal and a battery
      outline with `?` in it. No percent (there is no fuel gauge).
- [ ] **Frame rate.** Watch a few `frames N, lcd N, draw N ms avg` lines on
      Home. Embers move all the time, so `frames` should be near 150 per
      5 s (30 fps) and `lcd` close to `frames`. Note the `draw` value.
- [ ] **No tearing or wrong colours.** Colours look like the simulator
      (dark background, cyan clock, orange embers).

### 2. Keys

Each key-down prints one line. Codes (*os/phone/src/lib.rs* `key_of`):

| Key | Log |
| --- | --- |
| Green (call) | `key 0x0001` |
| Up / Down / Left / Right | `key 0x0004` / `0x0005` / `0x0006` / `0x0007` |
| Left soft / Right soft | `key 0x0008` / `key 0x0009` |
| OK (centre) | `key 0x000d` |
| `0` to `9` | `key 0x0030` to `key 0x0039` |
| `*` / `#` | `key 0x002a` / `key 0x0023` |
| Red (power) | `key 0x8000 (power)` |

- [ ] **Digits, `*`, `#`.** On Home press `1`. The dialer opens with `1`.
      Press `2`-`9`, then `0`, `*`, `#`. Each appears in the number. The
      log shows the matching code.
  - Do **not** press green, OK or Left soft here: they try to call. (It
    cannot work in RAM mode, but there is no need.)
- [ ] **Arrows.** Still in the dialer, press Up, Down, Left, Right. The
      screen does not change. The log shows `0x0004`-`0x0007`.
- [ ] **Delete.** Right soft (`Delete`) removes one character.
- [ ] **Long press.** Hold Right soft for about 1 s. The whole number
      clears (dialer long-press). Right soft again (`Back`) returns Home.
- [ ] **Long 0 gives `+`.** On Home press `1`, then hold `0` for 1 s. The
      `0` turns into `+`. Clear and go back.
- [ ] **OK and Left soft.** On Home press OK: the app grid opens (`key
      0x000d`). Right soft goes back (`key 0x0009`). Left soft opens the grid
      too (`key 0x0008`).
- [ ] **Green.** On Home press green (`key 0x0001`). The Calls screen opens
      and says `no calls yet`. Right soft goes back.
- [ ] **Key repeat.** Open the app grid. Hold Right. After about half a
      second the focus frame keeps stepping from tile to tile (every
      ~90 ms) until you let go. One `key 0x0007` line only: repeats are not
      logged.
- [ ] **No unmapped keys.** Every key you pressed gave a known code, no
      `unmapped key` line.

### 3. Navigation

Home shortcuts (*screens/home.rs*):

- [ ] Up opens **Contacts**. It lists `Youssef` (the built-in test
      contact). Back.
- [ ] Down opens **Messages** (a new message: `To` field and a body).
      Back (Right soft deletes text first; on an empty field it goes back).
- [ ] Right opens **Clock**: the time, a row of 60 second-cells filling
      up, `Alarms` and `none - Add sets one`. Back.
- [ ] Left opens **Files** at `/`. Back.
- [ ] Right soft opens **Agent** (`Ask the agent`). Back.
- [ ] Each change of screen plays the cell dissolve: cells switch over in a
      wave with a glowing front.

App grid (*screens/launcher.rs*, *screens/mod.rs*):

- [ ] OK on Home. 12 tiles, 3 per row: Phone, Calls, Contacts / Messages,
      Agent, Files / Reader, Clock, Battery / Settings, Radio, SIM.
- [ ] Arrows move the focus frame on a spring. The focused icon grows and
      glows. Moving past an edge wraps around.
- [ ] Digits `1`-`9` open apps 1-9 directly (`9` = Battery).
- [ ] **Battery** app: a tall cell battery, big `?`, `no fuel gauge in this
      build`, `saver: off`. Back.

Red key (*lib.rs* `dispatch`):

- [ ] Open the grid, then Settings, then Display (three screens deep).
      Press red. You go straight to Home.
- [ ] On Home press red. The screen turns off. Log: `key 0x8000 (power)`;
      the next stats lines show `lcd 0` and about 10 frames per 5 s.
- [ ] Press any key. The screen comes back on the **lock screen** (auto
      keylock is on by default). That first key does nothing else.
- [ ] Unlock: Left soft (`Unlock`), then `*` within 1.8 s. The hint changes
      to `Now press *` after Left soft. The shackle lifts and you are Home.
- [ ] Wrong order: press `*` alone. The hint nudges, nothing unlocks.
- [ ] On the lock screen, red does **not** turn the screen off. This is by
      design in the code (lock screens keep red and green for themselves).

Green key:

- [ ] From Clock, Files or Settings, green opens Calls. In the dialer it
      does not (it would dial).

Screen timeout:

- [ ] On Home, touch nothing for 30 s (default). The screen turns off.
      A key brings back the lock screen.

### 4. Settings

Open: OK on Home, then Down 3 times to Settings, OK. Inside a page: Up/Down
select, Left/Right change, OK toggles or opens, a digit jumps to that row,
Right soft goes back (*screens/settings.rs*).

- [ ] Settings lists: Display, Sound, Date & time, Network, Calls,
      Security, Battery, USB, SIM services, About phone, Reset settings.
- [ ] **Brightness** (Display, row 1). Right/Left change it in 5 % steps
      (5 % to 100 %). The backlight changes at once. A thin bar under the
      list shows the level. Hold Right: it repeats.
- [ ] **Screen timeout** (row 2). Left/Right cycle `15 s`, `30 s`, `1 min`,
      `2 min`, `5 min`, `never`. Set `15 s`, go Home, wait: it sleeps after
      ~15 s. Set it back to `30 s`.
- [ ] **Reduce motion** (row 5). On: Home embers stop, the clock stops
      breathing, transitions end sooner. Stats drop to about 20 frames per
      5 s on Home. Turn it off again.
- [ ] **Battery saver** (Settings > Battery, row 2). On: `ECO` appears in the
      status bar, Home embers stop, brightness is capped at 40 %, animations
      run at 15 fps. Turn it off.
- [ ] **Battery app saver key.** In the Battery app, Left soft (`Saver`)
      toggles it. Toast: `Battery saver on: calmer motion, 15 fps, dimmer
      screen.` / `Battery saver off.`
- [ ] **Date & time.** `Set date` and `Set time` are dim. Selecting one shows
      `Turn off automatic time to set it by hand.` Turn off `Automatic
      time`. Open `Set time`. Up/Down change the field, Left/Right switch
      field. Left soft (`Save`). Toast `Time set.` The status bar and Home
      clock show the new time.
- [ ] **24-hour clock** off: Home shows e.g. `9:47` and `AM`/`PM` on the
      date line. Turn it back on.
- [ ] **USB.** `Charge only` gives toast `Charge only`. `File transfer`
      gives `That USB mode is not available in this build yet.`
      `Keyboard (HID)` asks to confirm; `Turn on` gives `HID is not
      available in this build yet.`
- [ ] **About phone.** `WEAVER`, `WeaverOS 0.1 (it9220)`, Model `itel
      IT9220`, Base `RAM mode (no modem)`, SIM 1 `no SIM`, RAM `64 MB`.
      There is no Storage line (see "Known not to work").
- [ ] **Reset settings.** Confirm with `Reset`. Toast `Settings reset.`
      Brightness goes back to 70 %.
- [ ] **Saved to the card** (optional, needs a card and another
      1-minute load). Change brightness, unplug, run the script again. The
      brightness is kept. The card now has `/.weaveros/prefs.txt`.

### 5. Text size

- [ ] Settings > Display > Text size (row 3). Left/Right cycle `Small`,
      `Medium`, `Large`.
- [ ] With `Large`: list titles, the Settings rows, toasts and Reader text
      are bigger. The status bar and the softkey labels stay small.
- [ ] Open Reader from the grid (`7`), open `the-cell-keeper.txt`. Text
      wraps to the screen, no letters cut off at the right edge. Down
      scrolls a line, OK or Right a page, Left a page back.
- [ ] Set it back to `Small`.

### 6. Lock and PIN

Use `2580` as the test PIN below. (Since commit 750392b a PIN may also
start with `112` or `911`: digits never dial on the lock screen.)

- [ ] Settings > Security > Phone lock (`off`). OK. `New PIN`. Type `2580`,
      OK. `Repeat the PIN`, type `2580`, OK. Toast: `PIN set. The phone
      locks when it sleeps.` Phone lock shows `on`.
- [ ] Too short: a 3-digit PIN gives `Use 4 to 8 digits.`
- [ ] Mismatch: a different repeat gives `The PINs did not match. Try
      again.` and starts over at `New PIN`.
- [ ] Red, red (Home, then screen off). Any key. Lock screen. Left soft,
      `*`. The padlock moves up and turns amber. `Enter PIN`, empty dots.
- [ ] Wrong PIN, OK: the dots shake, toast `Wrong PIN.`
- [ ] Right PIN `2580`, OK: Home.
- [ ] Emergency number on lock (safe in RAM mode: `dial()` always returns
      false and nothing is sent). On the lock screen type `1`, `1`, `2`.
      Nothing happens yet; the centre softkey shows `Call`. Press green.
      Toast: `Calling needs the modem build (MOCOR). This build has no
      modem.` Log: `WeaverOS: dial unavailable (RAM mode has no modem)`.
      No call screen.
- [ ] Type `5`, `9`, `1`, `1`, green: toast `Only emergency numbers can be
      called while locked.` Right soft clears.
- [ ] Turn it off: Security > Phone lock, OK, `Current PIN`, `2580`, OK.
      Toast `Phone lock off.`

### 7. Clock and alarm (optional)

- [ ] Clock (Right on Home). Left soft (`Add`): `New alarm`, `07:00`. Set it
      to 2 minutes after the phone's clock. Up/Down change, Left/Right
      switch hours and minutes. Left soft. Toast `Alarm set for HH:MM.`
      Home shows `alarm HH:MM` under the date.
- [ ] Go Home, press red so the screen is off.
- [ ] At that minute the screen wakes by itself: the amber `ALARM` screen,
      softkeys `Snooze` / `Stop`. Toast: `Alarm audio is not available in
      this build.` No sound.
- [ ] Any key except Left soft stops it. Left soft snoozes (`Snoozed 5
      minutes.`, adds an alarm 5 minutes later).
- [ ] With the PIN from section 6 on: after stopping the alarm you see the
      lock screen, not Home (fixed in 750392b).
- [ ] Delete the alarms: in Clock select one, press `*`. Toast `Alarm
      deleted.`

### 8. Files on the microSD

Files: Left on Home (*screens/files.rs*). OK or Right opens; Left or Right
soft goes up; `*` shows details; `#` marks; Left soft opens Options.

- [ ] `/` lists `books`, `notes` (built into the image) and `sdcard`.
- [ ] Open `sdcard`. Your card's folders and files are listed, folders
      first, A-Z. Sizes on the right (`B`, `K`, `M`). Log: `WeaverOS: SD
      list /: N entries, result=0`. (`.weaveros` is hidden: dot files are
      off by default.)
- [ ] Open `test`. Log: `WeaverOS: SD list /test: N entries, result=0`.
- [ ] `note.txt`: OK opens the reader with its text.
- [ ] `*` on a file: `File information` with type and size. OK (`Hex`)
      shows a hex dump. Left soft (`Text`) shows it as text.
- [ ] **New text file.** Left soft (Options), Down to `New text file`, OK.
      Name `New.txt`. Left soft (`Save`). Toast `Done.` `New.txt` (0B) is
      listed.
- [ ] **Copy.** Select `note.txt`, Options > `Copy`. Toast: `Choose a
      destination folder, then Options > Paste here.` Go up to `sdcard`,
      Options > `Paste here`. Toast `1 items completed.` `note.txt` is now
      in the card root too.
- [ ] **Paste over an existing name.** Paste again in the same folder.
      Toast: `0 completed. That name already exists. Choose another name.`
- [ ] **Delete.** In `/sdcard`, select the copied `note.txt`, Options >
      `Delete`. Amber `Delete permanently?` screen. Left soft (`Delete`).
      Toast `1 items deleted.` Delete `test/New.txt` the same way.
- [ ] **Built-in files are read-only.** In `/books`, Options > `New
      folder`, type a name, Save. Toast: `Built-in files are read only. Use
      /sdcard.`
- [ ] **No card** (optional, needs a restart without a card). `sdcard`
      shows amber `No SD card is mounted.` (also as a toast). Settings
      still work but are lost on unplug.

### 9. Image viewer

Open images from Files (*screens/viewer.rs*, *image.c*, *file.rs*). The
image fits the area between the title and the softkeys. The bottom line
reads `WxH  1x  2/8 zoom, arrows pan`.

- [ ] `photo.jpg`: the photo appears with the right colours and not
      mirrored or upside down. `W x H` is at most 480 on the long side (the
      decoder scales large photos down).
- [ ] Left soft or `2` zooms in (1x, 2x, 4x, 8x). `8` zooms out. Arrows pan
      in steps. OK (`Fit`) resets.
- [ ] `picture.bmp`: shows correctly, not upside down.
- [ ] `picture.png` (optional): the `File information` screen with `Unsupported
      or damaged image. This decoder reads uncompressed 24/32-bit BMP (the
      phone also reads baseline JPEG).`
- [ ] `progressive.jpg` (optional): `Progressive or unusual JPEG is not
      supported in this build.`
- [ ] `big.jpg` **last**: note how long it takes to open. Watch the log for
      `PANIC`. A whole file up to 4 MiB is read into RAM first. (The heap
      is the rest of the 64 MB RAM, so this should be fine.)
- [ ] Right soft returns to the folder. The next stats line looks normal.

### 10. Flashlight (drives hardware; do it last)

Hold `0` on **Home** or the **lock screen** only (*lib.rs* `check_hold`,
*torch.c*, *docs/device.md*). This sets one PMIC register bit, the same
one the stock firmware uses. Do not leave it on for long.

- [ ] On Home hold `0` for about 1 s. Log: `key 0x0030`, then
      `WeaverOS: flashlight ON`. Toast `Flashlight on`. **The LED at the
      back lights up** (this is the first real test of the light).
- [ ] Hold `0` again. Log `WeaverOS: flashlight OFF`, toast `Flashlight
      off`. The LED goes out.
- [ ] A short tap of `0` on Home does **not** toggle the light. It opens the
      dialer with `0` when you let go.
- [ ] On the lock screen (red, red, any key), hold `0`: it toggles too.
      Turn it off again.
- [ ] If you see `WeaverOS: flashlight readback failed` and the toast
      `Flashlight control failed.`, stop and note it.
- [ ] Turn the light off before you unplug.

---

### Known not to work in RAM mode

RAM mode runs without the stock MOCOR kernel, so there is no modem, audio,
FM, RTC or fuel gauge (*os/phone/src/lib.rs* `RamPhone`). The screens say so.

| Feature | What the phone shows | Log |
| --- | --- | --- |
| Calls (dialer, Contacts, Calls list, green) | Toast `Calling needs the modem build (MOCOR). This build has no modem.` Calls list: `no calls yet` | `WeaverOS: dial unavailable (RAM mode has no modem)` |
| Emergency numbers on the lock screen | Same toast, only after the green key | same |
| Answer, hang up, DTMF | Not reachable: no call can start | `WeaverOS: answer_call unavailable (MOCOR modem drivers are required in this build)` (and `hangup_call`, `send_dtmf`) |
| SMS | Messages > Send: `SMS needs the modem build (MOCOR). This build has no modem.` | none |
| Sound (key clicks, ringtones, alarm) | Silent. Ringtone `Listen`: `Audio is not available in this build.` Alarm: `Alarm audio is not available in this build.` | none |
| Music and video files | Player shows `Media playback needs the MOCOR audio/storage build.` | none |
| FM radio | `FM radio needs the MOCOR build and headphones (the antenna).` No signal bars. Red goes Home. | `WeaverOS: FM unavailable (RAM mode has no FM driver)` once on open and once per tuning key, not per frame |
| Battery percent | `?` in the status bar; Battery app: `?` and `no fuel gauge in this build`. Auto saver never triggers. | none |
| Signal and operator | `--` in the status bar; Home: `no network in this build` | none |
| SIM Toolkit (SIM app, Settings > SIM services) | `This SIM has no services menu,` / `or there is no modem in this build.` | none |
| SIM contacts | Only the built-in `Youssef` contact. New contacts show `Saved.` but live in RAM and are gone after unplugging. | none |
| Network settings (airplane, data, Wi-Fi, BT, hotspot) | Toggles change and are saved, but do nothing. Airplane shows `AIR` and `airplane mode` on Home. | none |
| USB modes | `That USB mode is not available in this build yet.` / `HID is not available in this build yet.` | none |
| Real clock | Starts at build time; `Set time` works until you unplug | none |
| Storage free space | About phone shows no Storage line | none |
| PDF and documents | File information: `PDF decoding is not available in this RAM build.` / `Document decoding is not available in this RAM build.` | none |
| PNG, GIF, WebP | `Unsupported or damaged image. This decoder reads uncompressed 24/32-bit BMP (the phone also reads baseline JPEG).` | none |
| Agent | `No agent link in this build yet. It will go through the WeaverOS relay on your tailnet.` | none |
| Settings without a card | Kept in RAM only, lost on unplug | none |

### Calls and SMS (not RAM mode)

RAM mode has no modem. Calls and SMS are tested with the **hosted image**
(stock kernel kept, WeaverOS on top), which has to be written to the phone
by the owner. The step-by-step list, with the log lines to send back, is in
`docs/calls-and-sms.md` ("Owner test: calls from WeaverOS"). The dual-boot Linux
image has its own short list there ("Owner test: the keyed Linux image").

<a id="15-userimg-integration"></a>

## WeaverOS inside the stock UserImg

Static analysis of the phone's own images, 2026-11-06. Nothing was run on the
phone, nothing was flashed. Sources: `dump/hello-20261106-092734/kernel.bin`
(file offset 0 = `0x80e65e00`) and `dump/backup-20261106-093440/user.bin`
(file offset 0 = `0x88000000`, sha256 `efb33902…e8cf`). IDA databases:
`/mnt/data/agent-scratch/itel-mocor/{kernel-exact,user-analysis}.elf.i64`.
"Proved" = read from code/data bytes; "inferred" = from names, order or
decompiler shape; "unknown" = not established.

Scripts: `src/re/userimg_patch_plan.py` writes
`/mnt/data/agent-scratch/weaveros-userimg/patch-plan.json` (format of
`src/re/userimg_image.py`) and a pass-through blob;
`src/re/userimg_emu_check.py` checks a built image in unicorn.

### Recommendation: patch 7 BL instructions, append one blob

Keep BOOT0, BOOT1, KernelImg **and almost all of the stock UserImg**. Change
seven 4-byte Thumb `BL` instructions so that three stock functions are
called through a WeaverOS blob. The blob goes into the empty end of the UserImg
partition. Each hook calls the stock function unless WeaverOS wants to act:

| Hook | Patched calls | Stock callee | What WeaverOS does there |
|---|---|---|---|
| `ext_signal` | 1 (`0x88a6004e`) | `0x88b0a778` APP_Task external-signal dispatch | Peek at every signal P_APP receives (keys, modem `APP_MN_*`, charger, our own tick). Swallow keys while WeaverOS owns the screen; always forward modem events to stock |
| `mmi_update` | 2 (`0x88a5fffe`, `0x88a60064`) | `0x882ce7fa` MMI screen update | Run the WeaverOS frame (`Shell::frame`) and present it; call stock only when stock owns the screen |
| `lcd_gate` | 4 (`0x882bae1c/30/86/9c`) | `0x882baa14` GUILCD invalidate core | Drop stock LCD flushes while WeaverOS owns the screen (return 0) |

**Why this design.**

1. **The kernel calls into UserImg at fixed addresses.** Besides creating
   `T_P_APP` at `0x88a5fdef`, the kernel holds **322 veneers into UserImg**
   (281 ARM `ldr pc,[pc,#-4]` and 41 Thumb `movw/movt ip; bx ip`, at
   `0x813ef0cc`–`0x813efca0`, scanned from the kernel dump). A rebuilt
   UserImg would have to put every one of those functions back at the same
   address with the same behaviour. Patching keeps them all.
2. **The modem, SIM, calls, SMS and PDP depend on the MMI's own state.**
   `APP_RegisterPsService` (`0x88a5f8d0`), the app framework
   (`0x88a5fc1c`: "MMI SRV MANAGER", `MMIAPIPDP_AppInit`, …) and the 228-entry
   signal → app table at `0x886e1d78` route `APP_MN_*` events to stock apps
   that keep the call/SMS/PDP state. The patch keeps all of it running.
   WeaverOS only watches the events and calls the stock services.
3. **Little risk.** 28 bytes of stock code change, plus 2 bytes of the DHTB
   size and the appended blob. With the pass-through blob, the image does
   exactly what stock does (checked in emulation below). That is the first
   image worth flashing, and it tests the whole flash and paging path without
   any behaviour change.

Confidence: **high** for the entry, the main loop, the patch sites, paging
and the display buffer. **Medium** for the display composition (other UI
layers) and the key handling. **Low/unknown** for heap headroom and for the
backlight/keylock interaction (see Unknowns).

### How UserImg runs: demand paging (proved)

UserImg is **not loaded at boot**. The kernel MMU table at `0x81c201e0`
(scatter-initialised RW; three 24-byte rows from `0x810105d6`) contains:

```
virt 0x00000000 size 0x100000  phys 0x00000000 type 7
virt 0x81b00000 size 0x100000  phys 0x81b00000 type 3   (L2 tables + page pool)
virt 0x88000000 size 0x1200000 phys 0x81b00000 type 2   (demand-paged window)
```

- `0x811e41ce` builds the map. Type 2 calls `0x811e3d80`, which fills the L2
  tables with fault entries. The pager `mmu_vm.c` uses the frame pool
  `0x81b09000..0x81c00000`: **about 247 frames of 4 KiB, shared by all
  UserImg code**.
- Partition 4 (= `UserImg`, pac addr `0x80000004`) is opened at
  `0x80f3792e`. The fault handler `0x80f37952` checks
  `0x88000000 <= va < 0x88000000+0x1200000` (`0x81c2322c`/`0x81c23230`, set
  from the table above, **not** from the DHTB size). It takes a frame (LRU
  lists, `0x80f37a34`) and reads `va - 0x88000000` from the partition
  (`0x80f37a8a`; it asserts "@@Read Failed" after 4 retries).
- Page descriptor (`0x811e3c48` type 2): `phys | 0x27e`, i.e. a small page,
  **XN=0 (executable)**, C=B=1, TEX=001 (cacheable), **APX:AP=111 (read-only)**.

Consequences for the blob:
- Any VA in `0x88cda020..0x89180000` (end of partition) is paged in and
  executable, whatever the DHTB size says. The builder still grows the size
  field (FDL2 enforces size ≤ `0x1180000`, docs/boot-flash-recovery.md).
- `0x89180000..0x89200000` lies inside the window but past the partition:
  touching it makes the read fail and assert. The blob must stay below
  `0x89180000`.
- **The blob is read-only and can be evicted at any time.** It can hold
  code and rodata only. All `.data`/`.bss`/heap must be in kernel heap
  memory (see Toolchain).
- Stock UserImg has no RW of its own. Its globals live in the kernel RW/ZI
  (`0x81c20000..0x826b6780`, e.g. MMI main state `0x81c24270`), which the
  kernel scatter loader initialises. That is also why a relink is not
  practical.

| Fact | Value |
|---|---|
| Partition | `0x1180000` (phone readback; FDL2 limit) |
| Stock payload | file `0x200..0xcda020`, VA `0x88000200..0x88cda020`, rest is `0xFF` |
| DHTB fields | magic `DHTB` @0, version 1 @4, payload size @0x30, everything else zero, **no checksum** |
| Blob start | file `0xcdb000`, VA `0x88cdb000` (first whole page after stock) |
| Blob max | `0x4a5000` bytes (4.6 MiB), to file `0x1180000` |
| Free in partition after the pass-through build | `0x4a4fd0` |

### Q1. Entry and init order

**Entry (proved).** `0x80f473f8` (os_cfg.c) creates the static threads with
`SCI_CreateThread` `0x8151a974`: T_CM, T_DIAG, T_KPDSVR (id 2), T_AUDIO,
T_TIMESVR (id 9). Then:

```
SCI_CreateThread(21, "T_P_APP", 0x88a5fdef, 0, 0, stack, 51200, prio 228, 1,
                 "Q_P_APP", queue, 500, 1)
```

The entry is Thumb; the stack is 51200 bytes allocated with tag `0x22222222`.
This is the only kernel-created thread whose entry is in UserImg. The kernel
also calls back into UserImg through the 322 veneers above (callbacks into
FS/MMI/PS-adapter code). Other UserImg tasks (e.g. `T_P_APP_FILE_TASK`) are
created by UserImg itself through `0x88b49ef4`.

**APP_Task `0x88a5fdee` (mmimain.c), in order** (names from trace strings;
"?" means unnamed):

1. trace and setup, `0x880d9d50` (kernel `0x812da485`), `0x88a5f858(4096)`
2. `0x882b4020`?, `0x88a600b4`?, `0x88391abc` user NV registration
   (mmi_modu_main.c), `0x88a61a54` module info (mmk_modinfo.c),
   `0x88af83c2` and `0x88af937e` resources (mmi_resource.c, "nand res"),
   `0x88a5fbe6` MMK message queue, `MMI_UPDATE_MUTEX`,
   `UILAYER_InitSystem`, `0x88a9a898`?
3. `restart = 0x880d9fb8()` (kernel `0x80f3402f`, power-on reason;
   inferred). Switch: 1/4 = normal, 2/3/5 = charge/alarm-like paths (exact
   meaning unknown). The normal path calls `0x88a5fbb0`,
   **`0x88a5f8d0` APP_RegisterPsService**, `0x880d28b4`, `0x88b30aae`,
   `0x88a9a8b4`, **`0x88a5fc1c` app/service init** (SRV manager, PDP
   `MMIAPIPDP_AppInit`, settings, call log…), `0x88a9efd0`/`0x88a9edd2`,
   `0x880552e2(26,1)`.
4. `0x88b2fd1a(1)` MMIDEFAULT_StartLcdBackLightTimer, `0x880f26d6`, the
   watchdog `0x88b49924("…", 0x2bf20)`, `0x8845e3e8`.
5. **Main loop** (Q4).

**What must keep running:** all of 1–4 and the loop, unchanged. The patch
design does not touch init. Which of these could be dropped is not needed
and not established.

### Q2. Display path

- **LCD buffer (proved).** `LCD_GetInfo(lcd_id, info)` = kernel `0x80ea9cbd`
  (user import `0x8838be34`; locked wrapper `0x80f9fb91` / import
  `0x8838a86c`). It sets the masks `0xf800/0x07e0/0x001f` and 16 bpp
  (**RGB565**), the size from the panel driver, and `info+24` = buffer from
  `0x81010609`. That getter allocates **153856 bytes = 240×320×2 + 256**
  once, aligned to 256 (mem_prod.c).
- **GUI main layer = that buffer (proved).** `0x882ba812` (the GUI block 0
  buffer) returns `LCD_GetInfo(0).info[6]` through `0x8838a86c`.
- **Flush (proved shape).** MMI screen update `0x882ce7fa` takes
  `MMI_UPDATE_MUTEX`, then `0x882ce6e2` (MMITHEME_UpdateRect,
  mmitheme_update.c) calls `0x882bae0e` **GUILCD_InvalidateRect(lcd_id,
  rect_lo=l|t<<16, rect_hi=r|b<<16, mode)** for each dirty rectangle.
  `0x882bae4c(lcd_id, mode)` invalidates the full screen. Both end in the
  core `0x882baa14` (guilcd.c "InvalidateLcdRect() layer_num"). The core
  collects the enabled UI layers (`0x882ba856`, up to 5 blocks) and calls
  kernel `0x80fb83cd` (import `0x8838bb94`; layer blend). That reaches
  `LCD_InvalidateRect(lcd, l, t, r, b)` `0x80eaa149` (lcd.c, asserts
  `l<r && t<b`). It has no user import, but its address is fixed.
- **WeaverOS present.** Copy the 240×320 RGB565 frame into the buffer
  `LCD_GetInfo(0).info[6]`, set `presenting=1` (so `lcd_gate` lets the call
  through), call `0x882bae4d(0, 0)` (full screen) or `0x882bae0f` for a
  dirty rectangle, then clear `presenting`. This runs in the P_APP thread, so
  stock painting cannot run at the same time.
- **Layers (unverified).** Other enabled stock UI layers (status bar,
  pop-ups) would be blended over block 0. The first device build must log
  the number of layers (`0x882ba856` return) on the idle screen. Fallbacks:
  disable them with the stock UILAYER API, or call `0x80fb82cb(lcd, layer*,
  rect*)` / `LCD_InvalidateRect` directly with block 0 only.
- The DMA may still be running after the call returns; WeaverOS should not
  write the buffer again within the same frame. Tearing risk: low, unverified.

### Q3. Key input path (proved route, partly inferred meaning)

- T_KPDSVR (thread id 2) sends signals to P_APP. APP_Task dispatch
  `0x88b0a778` switches on sender `sig+12`: **sender 2 → `0x8854bf04`**
  (mmk_kbd.c), sender 21 → internal codes `0xe10c/0xe10d/0xe1xx`, everything
  else → `0x88b0a668` (table dispatch).
- `0x8854bf04`: **code `0x201` = key down, `0x202` = key up**. The raw key
  code is a `u32` at `sig+16`, mapped by `0x88b2ff58`. It posts MMI messages
  `0xfa00` (down), `0xfb00`/`0xfd00` (up/long-up variants, inferred), and
  runs the long-press/repeat timers.
- **Signal header** (proved from charge.c `0x80ea7120` and the dispatch):
  `u16 code @0, u16 size @2, prev @4, next @8, u32 sender @12, payload @16`.
- **Power/red key:** not proved to arrive as a KPDSVR signal. The first
  device build logs every sender-2 signal with its `sig+16` code to find it.
- WeaverOS: in `ext_signal`, if WeaverOS owns the screen and sender == 2
  and code ∈ {0x201, 0x202}, translate and **do not forward** (stock never
  sees the key). The main loop still frees the signal (`0x88064f66` →
  SCI_FREE), so do not free it in the hook.

### Q4. Main loop, tick and modem indications

APP_Task loop (`0x88a5ffd0..0x88a6008e`, proved):

```
loop:
  while (0x88b0a30a(&msg))           // MMK internal queue
      0x88b0a52a(msg); 0x882ce7fa(); /*P2*/ 0x88a5fda8(); 0x88b0a544(msg)
  watchdog off; 0x88064f2e(21, &sig) // blocks: SCI_GetSignal(P_APP)
  watchdog on
  0x88b0a778(&sig)                   // P1: external dispatch
  0x882ce7fa()                       // P3: screen update
  0x88a5fda8(); 0x88064f66(&sig)     // free signal; 0x88b0b424()
```

- **Tick.** The loop blocks in SCI_GetSignal, so WeaverOS needs a wake-up:
  `SCI_CreatePeriodTimer(name, cb, param, ms, auto)` `0x8151cfaf`. The
  callback (timer context: do no drawing there) allocates 16–20 bytes with
  SCI_ALLOC_APP, sets code `0x7e57` (a WeaverOS choice; it must not be
  `0xe1xx`), size, sender 21, and calls `SCI_SendSignal(sig, 21)`
  `0x8151ad71` **only if the previous tick has been consumed** (Q_P_APP holds
  500). `ext_signal` turns this into `Shell::frame`, and `mmi_update`
  presents. For the battery saver, slow the period with `SCI_ChangeTimer`
  `0x8151d123` or stop the timer when idle.
- **Modem/system indications** reach `ext_signal` before stock does.
  Peek, then always forward:

| Event | Code | Source |
|---|---|---|
| APP_MN_CALL_START_IND | 41311 `0xa15f` | proved (ccapp.c `0x880e446a`) |
| APP_MN_ALERTING_IND … SETUP_COMPLETE_IND/CNF | 41312–41314 | enum order, inferred |
| APP_MN_CALL_DISCONNECTED_IND / CALL_ERR_IND | 41315 / 41316 | enum order, handled as a pair in ccapp |
| **APP_MN_SETUP_IND (incoming call)** | 41317 `0xa165` | enum order + ccapp handler, inferred-strong |
| APP_MN_SMS_IND / SEND_SMS_CNF | 41416 / 41413 | docs/modem.md |
| CC range in dispatch table | `0xa15d..0xa1a2` → app `0x81e3ae68` | proved |
| SMS range | `0xa1be..0xa1de` → `0x820046b8` | proved |
| Phone/network/SIM range | `0xa101..0xa148` → `0x81cee328` | proved range; exact `NETWORK_STATUS_IND`, `SIM_READY_IND`, `SCELL_RSSI_IND` codes unknown (names in enum order at user `0xcc04e8`) |
| Charger/battery | `0x901..0x904` → `0x81ceddfc` (charge.c sends `code`,`sig+16`) | range proved, meaning inferred |

The name list at file `0xcc04e8..` is in enum order. One anchor per range
(like 41311 for calls) gives the rest. The first device build should also log
`(sender, code)` for every signal, which settles them.

- **Acting on events:** prefer the stock MMI functions that keep the stock
  state machine consistent, e.g. `CC_ConnectCallReq` `0x880e1678` for
  answering, rather than the raw kernel functions in docs/modem.md. Stock CC still
  opens its own windows and rings. WeaverOS covers them because it owns the
  screen; audio stays stock.

### Q5. Designs ranked

| | (a) Patch stock + blob **(recommended)** | (b) Custom UserImg | (c) Overlay window / other |
|---|---|---|---|
| Stays stock | Kernel, all UserImg code except 7 BLs | Kernel only | Same as (a) |
| Main risk | Hidden stock UI (backlight, keylock, PIN, pop-ups) fighting for the screen; paging pressure | Must re-provide 322 kernel→user callees at fixed addresses, RW layout in kernel ZI, full PS/SIM/CC init. Practically a MOCOR port | Writing a real MMK window/applet into a closed framework; many more patch points |
| Effort | Days for the pass-through + hooks; weeks to polish | Months, high chance of a dead radio | Weeks; better coexistence, more RE |
| Validate without flashing | Build, diff, unicorn per site (done) | Hard | Partly |

(c) is the natural next step after (a) works. Register WeaverOS as a stock
window, so that stock pop-ups such as incoming call or low battery can be
handled through the framework instead of being hidden.

### Q6. Toolchain facts

- **State at entry:** every hook is entered by Thumb `BL` from Thumb code;
  the blob entries must be Thumb (bit 0 set when used as pointers). Kernel
  imports are Thumb addresses (odd); call them with `BLX reg` under plain
  AAPCS (r0–r3, then stack). `BL` from the patch sites to the blob is in
  range: about 2.5–10.1 MB, the limit is ±16 MB.
- **Hook ABI:** `ext_signal(r0 = &sig_ptr)`, `mmi_update()` returning
  int, `lcd_gate(r0..r3 + stack, varargs)`. `lcd_gate` must leave r0–r3, SP
  and LR untouched when it forwards. Tail-jump with `ldr.w pc,[pc,#0]` after
  a flag test that uses only r12, as the pass-through blob does.
- **Writable memory:** none in the blob. Options: (1) build the Rust/C code
  **RWPI** (`-C relocation-model=rwpi`, `-frwpi`). `.data/.bss` are then
  reached through r9. At first use, `SCI_ALLOC_APP` a block, copy `.data`,
  zero `.bss`, and keep its address where each hook stub can load it into r9
  (save and restore r9 around calls; the stock armcc code treats r9 as
  callee-saved: inferred). (2) Map a heap block at a fixed VA with the
  kernel MMU helpers `0x811e401c`/`0x811e3e6a` (unverified, riskier).
- **Heap:** `SCI_ALLOC_APP(size, 0x44444444, file, line)` `0x8151e879`
  (737 stock call sites), `SCI_FREE(ptr, file, line)` `0x8151ebe3`.
  **Free heap size: unknown**; measure on the device first. Budget: 150 KB
  frame + shell heap (the current RAM build is 216 KB of code).
- **Stack:** hooks run on the P_APP stack (51200 B, shared with deep MMI
  call chains). Keep the WeaverOS frame shallow, or create a dedicated thread
  (`SCI_CreateThread` `0x8151a975`) and post work back to P_APP for drawing.
- **Floating point (proved):** reset `0x80e66290` sets CPACR cp10/cp11 =
  full access and FPEXC.EN. ThreadX context switch saves `S0–S31` + FPSCR
  (`0x80e66824`, `0x80e6a5dc`), i.e. **only D0–D15**. Stock UserImg uses VFP
  (thousands of `VLDR/VMUL.F32/F64`) and some NEON. Use VFP with
  **`-mfpu=vfpv3-d16`/`+d16`, no NEON/D16–D31**, and the softfp calling
  convention at the boundary (the current `armv7-linux-androideabi` target
  is softfp, so keep it). Whether stock code passes floats in VFP registers
  is unknown and does not matter for integer-only kernel calls.
- **Tick / time:** `SCI_GetTickCount` `0x8151e24f` returns ms (used for the
  `APP_INT(ms)` timing).

Kernel/user addresses WeaverOS needs: `kernel_imports` and `user_functions`
in `patch-plan.json`. Timer names other than Create/CreatePeriod are inferred
from source-line order in threadx_os.c.

### Exact patch plan

All offsets are file offsets in the phone's `user.bin` (VA = `0x88000000` +
offset). Thumb BL encodings; the script decodes each original and checks it
targets the stock function before encoding the new one.

| File off | Orig | New | Call → |
|---|---|---|---|
| `0xa6004e` | `aaf093fb` | `7af2d7ff` | `0x88b0a778` → `ext_signal` `0x88cdb000` |
| `0xa5fffe` | `6ef4fcf3` | `7bf207f8` | `0x882ce7fa` → `mmi_update` `0x88cdb010` |
| `0xa60064` | `6ef4c9f3` | `7af2d4ff` | `0x882ce7fa` → `mmi_update` `0x88cdb010` |
| `0x2bae1c` | `fff7fafd` | `20f200d9` | `0x882baa14` → `lcd_gate` `0x88cdb020` |
| `0x2bae30` | `fff7f0fd` | `20f2f6d8` | same |
| `0x2bae86` | `fff7c5fd` | `20f2cbd8` | same |
| `0x2bae9c` | `fff7bafd` | `20f2c0d8` | same |
| `0x30` | size `0xcd9e20` | grown by the builder | covers the blob |
| `0xcdb000` | `0xFF…` | blob (≤ `0x4a5000`) | entries at +0x00, +0x10, +0x20 |

The gap `0xcda020..0xcdb000` is zero-filled by the builder. The entry table
layout is fixed (16 bytes each), so later WeaverOS blobs keep the same patch
bytes.

### Implementation steps

1. **Done (no device):** `python3 src/re/userimg_patch_plan.py` →
   `python3 src/re/userimg_image.py build …/patch-plan.json
   …/user-weaveros-passthrough.bin`. The result has sha256 `f67bb5d9…3f69`,
   changed ranges: header size + 7×4 bytes + `0xcda020..0xcdb030`.
   Capstone shows each site as `bl 0x88cdb0x0` and each entry as
   `ldr.w pc,[pc,#0]` → stock. `python3 -I src/re/userimg_emu_check.py
   IMAGE` (unicorn) runs all 7 sites: each reaches its stock target with
   LR = site+4|1 and r0–r3/SP unchanged.
2. **No device:** write the real hook blob (asm stubs + RWPI Rust/C). It is
   linked at `0x88cdb000`, the entry table comes first, the RO-only output is
   checked (no writable sections in the blob) and `max` is checked. Add a
   `MocorPhone` Platform implementation that calls the imports above.
3. **No device:** unicorn harness that maps the image and fakes the kernel
   imports (alloc/send/timer/LCD) with hooks. Run `ext_signal` with
   synthetic signals (key `0x201`, 41317, 41416, tick), `mmi_update` and a
   present. Check the frame bytes land in the fake LCD buffer and that the
   right stock functions are called.
4. **First flash (needs the owner's approval, recovery per docs/boot-flash-recovery.md):** the
   **pass-through image** from step 1, UserImg partition only. Expected:
   phone behaves exactly like stock (calls, SMS, data). This validates the
   writer, the paging of the appended page and the DHTB size change.
5. Observe-only blob: logs `(sender, code, sig+16)` for every signal, layer
   count, heap info and frame timing through the stock trace (`0x81523069`
   printf-style trace, import `0x880da478`), and still forwards everything.
   This settles the unknowns below without changing behaviour.
6. Display takeover behind a key combo (e.g. hold `#`): draw + gate +
   key swallow, with a way back to stock (same combo). Then default-on once
   stable.
7. Wire calls/SMS/data through stock MMI functions, then the battery saver
   timer policy.

### Unknowns (biggest first)

1. Stock behaviour while hidden: backlight timeout and keylock
   (`MMIDEFAULT_*`, driven by stock key handling that we swallow), SIM PIN
   window, stock pop-ups. WeaverOS must call the stock backlight functions
   (not yet located) or forward some keys.
2. Free heap and the paging pressure from WeaverOS code (247 shared frames).
3. Whether other UI layers are composited over block 0 on the idle screen.
4. Power/red key signal code. Exact codes of network/SIM/RSSI/charger events.
5. Restart-condition values (charge-only boot must probably stay stock).
6. Pages are re-read from NAND after eviction. Patched pages behave like any
   other UserImg page; FTL bad-block handling is the stock path (docs/boot-flash-recovery.md).

<a id="19-userimg-bootloop"></a>

## UserImg boot-loop review and correction — 2026-11-06

The owner reported a repeated itel logo after flashing the Stage 2 image
SHA-256 `26361d10d8866152c2afc41406d4d82c95ef3939a12292684a1fcd657751e727`.
The read-back at `/mnt/data/agent-scratch/userimg-verify-20261106-163208.bin`
matches that image exactly. This establishes a correctly transferred image,
not a functioning runtime. **Do not flash that image again.**

The owner restored stock and confirmed normal boot. The 16:36 restore
read-back matches the original stock backup hash
`efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf`.
Agents did not run the writer. BOOT0, BOOT1 and KernelImg must remain stock.

**Follow-up:** the owner also flashed corrected candidate `d5df39cd…98d29`
with matching read-back at `userimg-verify-20261106-164736.bin` and reported
the same repeating itel logo. It is withdrawn too. The first two fixes are
real but do not establish the remaining reset trigger. A separate C-only
stock-UI animation is the next isolation step; see `history.md`.

### Confirmed defects

1. Commit `ebceba9` changed the allocator to pool `0x33333333`. Exact stock
   configuration gives that base heap **102400 bytes**, smaller than even
   one **153600-byte framebuffer**. WeaverOS needs two such buffers.
   The fixed-block fallback pools do not handle blocks that large. This is
   a deterministic allocation failure. Pool `0x44444444` is the stock
   application heap, used by the stock LCD framebuffer allocator itself;
   its configured capacity is `0xb7b590` bytes. See `history.md`
   for initializer order and exact addresses.
2. The failed blob contains instructions using D16-D31, including in
   `wos_init`. Exact stock ThreadX context switches save only S0-S31
   (D0-D15). Live high-register values can be corrupted on task switches.
   Rust now disables `neon` and `d32`; C uses `vfpv3-d16`. The final linked
   code must be checked, including precompiled Rust runtime functions.
   The new final ELF passes the checker: 48513 instructions in 582
   functions, zero FP violations and zero decode gaps. The archived failed
   ELF is rejected with 917 violations. The build now enforces this check.
3. The claimed panic/OOM fallback does not exist. The Rust panic handler
   allocates a String and spins; `panic_tripped` is never set. A null check
   after `wos_init` cannot catch Rust's infallible Vec/Box allocation failure.
   Do not claim recovery to stock on panic. A real recoverable allocation
   design remains necessary for later hardening.
4. Follow-up exact-kernel review found that SCI returns only four-byte
   alignment, while the Rust allocator assumed eight for layouts containing
   u64/f64. The wrapper now retains the original SCI pointer and aligns
   every layout above four bytes. The emulator deliberately returns
   4-mod-8 SCI pointers and checks the Rust Os pointer: d5df fails at
   `0x8244b9e4`, while the corrected image passes. State access also now
   verifies the MOCOR task header/ID and RAM bounds before dereferencing
   the thread parameter. These fixes are not yet device verified.

No new call/audio/FM binding is normally invoked during unattended boot;
their existence alone does not identify this reset's cause. Their ABIs and
device behavior still need testing. Fake battery/network values were also
removed from MocorPhone.

### Stronger offline checks

`src/re/userimg_stage1_emu.py` now models 64 MiB RAM, a 51200-byte P_APP
stack, read-only executable UserImg pages, a nonzero stock thread-entry
parameter, and per-tag heap limits from the exact stock configuration.
Stock imports and scheduling remain mocked. Fresh heap capacity is not
the same as free memory after the real stock services have initialized.

```sh
nix develop .#kernel -c python3 src/re/userimg_stage1_emu.py
nix develop .#kernel -c python3 src/re/userimg_stage1_emu.py --image \
  /mnt/data/agent-scratch/weaveros-userimg/failed-26361d10/user-weaveros.bin
```

The corrected candidate passes all five bounded hook checks: 309590 bytes
of mock allocations and a measured WeaverOS stack peak of 1180 bytes in
those paths. The failed image is rejected with
`Pool 0x33333333 exhausted by 153600 byte allocation`. These results
reproduce the previous oversight; they do not execute a complete boot.

### Candidate and next device test

The withdrawn d5df candidate described below has been superseded offline by
SHA `40ecc84ebef7eb99d9651369965a28308e06c0ec21d9d39b169a884b2ae0cdbf`,
with alignment and thread-scope guards. Its final ELF scan and bounded hook
tests pass (48818 instructions, 309602 mock allocated bytes, 1180-byte stack
peak). It has not been approved for flashing. The separately built C-only
animation is currently the authorized physical diagnostic.

Candidate path: `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin`.
SHA-256: `d5df39cda174db637df3515a536f2f9ed69a48db76b706eb60982d5575198d29`.
Built using the phone's own backup, preserving the seven stock hook sites
and keeping the linker assertions for zero data/BSS. Build log:
`/mnt/data/agent-scratch/weaveros-userimg/boot-fix-build.log`.
The failed image/blob/plan are archived under `failed-26361d10/`.

The linked FP check and bounded hook checks passed, but the device still
reset. Do not flash this candidate again. Continue with the isolated C-only
animation, then allocation/Rust-init/render stages, preserving stock service
dispatch. Record each read-back and physical result. Do not guess new
peripheral addresses or replace KernelImg.

### Device bisect result and fix (evening, 2026-11-06)

The bisect image (`scripts/build-userimg-diag.sh`, sha `93a50348…`, commit
e53b911) ran on the phone without resetting, and its last step showed the
WeaverOS frame over the running stock UI. So the deep code pages, the P_APP
slot read/write, ~1 MB of SCI allocations, `wos_init` and `wos_frame` all
work **once stock has finished booting**. The difference from the
boot-looping images: those started WeaverOS on the first hook call during
the power-on logo, never called the stock MMI update, and dropped every
stock flush from boot.

Fix (glue.c): every hook is pure pass-through for the first 15 s
(`TAKEOVER_MS`), and `mmi_update` always calls the stock update first, then
copies the WeaverOS frame over the shared buffer on every update. Image
`firmware/userimg-weaveros-6666bf89.bin` (sha `6666bf89…562a`). All 5
emulator checks pass (run 20 s after boot). Not yet run on the device.

Device result for `6666bf89`: stock booted, then the phone reset (owner:
"after it booted into the original one it crashed"), i.e. at the 15 s
takeover. New image `firmware/userimg-weaveros-5e6a0f66.bin`: lcd_gate never
drops a stock flush (it copies the WeaverOS frame into the shared buffer and
forwards), and the takeover waits 30 s, closer to the bisect timing that
worked. Not yet run on the device.

Device result for `5e6a0f66`: stock booted, reset at ~30 s, WeaverOS never
appeared. Next image `firmware/userimg-weaveros-dc815343.bin` copies the
bisect image's shape exactly: untouched until 45 s, then one step per MMI
update (slot, wos_init, first frame, live) with a 4-block status band, and
no Rust code on modem signals (41317 only hands the screen back to stock).

Device result for `dc815343`: reset as soon as the status band appeared,
i.e. within the same second as the takeover (all four steps run on
consecutive updates). The only thing every resetting takeover had and the
bisect image did not: work inside the stock LCD flush (lcd_gate). Next image
`firmware/userimg-weaveros-c49babb1.bin`: lcd_gate is a pure pass-through
(as in the bisect image); WeaverOS redraws after each stock MMI update.

### Four-way investigation (2026-11-06) and the paced fix

`c49babb1` was never device-tested; instead four read-only agents audited the
whole takeover (notes in `/mnt/data/agent-scratch/investigation/`). Conclusions:

- **Ruled out:** the thread-slot write at offset 0x64 (it is genuinely the entry
  parameter, read once at thread start, never by timer/thread-dump code); the VFP
  context (saved/restored unconditionally per thread, globally enabled, no ISR
  uses it); the per-task watchdog (APP timeout is 180 s, impossible to trip); the
  NULL return from `ext_signal` (APP_Task ignores it and frees the signal itself);
  and heap exhaustion at init (the bisect already allocated ~768 KB on-device, and
  the reset happens with no keypress, so there is no navigation/transition clone).
- **Mechanism:** a silent reset to the logo is a release-mode SCI assert (or a CPU
  fault, which ends in the same assert); it reboots showing nothing. Debug assert
  mode is gated by NV item 500, which we will not write.
- **Prime suspect:** `LCD_InvalidateRect` (0x80eaa149) is synchronous and blocks on
  a shared LCD-done event flag with an infinite wait, and stock serialises every
  flush under MMI_UPDATE_MUTEX. Our full-screen invalidate ran outside that mutex
  on every update. This reconciles the device history: the bisect mostly
  invalidated 20 rows and only went full-screen at 60 s (settled) and stayed up;
  every full image crammed init + first frame + full-screen present into
  consecutive updates at takeover and reset within ~1 s.

Fix (`firmware/userimg-weaveros-e0de2a29.bin`, sha `e0de2a29…308d`):

1. **Paced takeover by wall-clock time**, mirroring the bisect that stayed up:
   state block @45 s, `wos_init` @49 s, first frame @53 s, go live @57 s. One
   heavy step per ~4 s, never crammed together. `lcd_gate` stays a pure
   pass-through; the live present is a full copy + full invalidate, exactly the
   bisect's stable step.
2. **On-screen fault reporting** instead of silent reboots: a Rust panic now paints
   `WEAVEROS PANIC <file:line>` on the LCD (tiny 3x5 font) and holds it; an
   allocation failure paints `WEAVEROS OUT OF MEMORY`. So if this image still
   resets, the screen tells us panic (our code) vs a silent reset (stock assert /
   LCD path), and the next step is informed rather than another guess.
3. `Framebuffer::dim`/`add` now clamp and guard their rectangles (a latent
   out-of-range slice panic the Rust audit found; no current caller hit it).

All 5 emulator checks pass (Test 0 now ticks the paced schedule). Not yet run on
the device.

<a id="19-heap-evidence"></a>

## Exact kernel heap and floating-point evidence

Read-only boot-loop investigation, 2026-11-06. The phone was not accessed by
this investigator. Kernel source is the exact backup
`dump/hello-20261106-092734/kernel.bin`, SHA-256
`de89d6c9d8bd2f1b80e794d51c4ef1dfe7b5e7ed66be507f58c5501a12cf7207`.
Addresses below are actual runtime addresses, inspected in the exact kernel
IDA database and cross-checked against the dump/scatter decoder.

### Direct allocator failure introduced by ebceba9

`os/userimg/src/glue.c` in commit `ebceba9` changed both the state allocation
and Rust `malloc` from tag `0x44444444` to `0x33333333`.
Exact `SCI_ALLOC_APP` at Thumb pointer `0x8151e879` selects these byte pools:

| Tag | Pool structure | Initial configuration record | Heap name |
| --- | --- | --- | --- |
| `0x22222222` | `0x81c90344` | `0x81c2003c` | First/system dynamic heap |
| `0x33333333` | `0x81c9038c` | `0x81c20058` | Dynamic Base Heap |
| `0x44444444` | `0x81c903d4` | `0x81c20074` | Dynamic App Heap |

The initialized RAM is compressed in the kernel. `src/re/scatter.py` decodes
source `0x81a590ac` into `0x81c20000`, length `0x6e884`.
Each configuration record is seven little-endian words / 28 bytes:

```
record      kind block-config size       start      pool-pointer  name       max-used
81c2003c    0    00000000     001e5800   ffffffff   81c20228     819ec0fc   81c20260
81c20058    0    00000000     00019000   ffffffff   81c2022c     819ec110   81c20264
81c20074    0    00000000     00000000   ffffffff   81c20230     819ec124   81c20268
```

`0x81c20228/2c/30` contain the pool-structure addresses in the table above.
The strings at `0x819ec110` and `0x819ec124` are respectively
`Dynamic Base Heap` and `Dynamic App Heap`.

The zero App Heap size is **only its pre-initialization default**. Product
memory configuration at `0x810105a4` overrides it before heap creation:

```
810105cc  LDR   R1, =0x81c20000
810105ce  LDR   R0, =0x00b7b590
810105d0  ADDS  R1, #0x3c
810105d2  STR   R0, [R1,#0x40]     ; writes 0x81c2007c = App record +8
```

Thus the App Heap is configured as `0xb7b590 = 12,039,568 bytes`, approximately
11.48 MiB. Its currently free/largest contiguous space has not been measured.
The Base Heap remains configured as `0x19000 = 102,400 bytes`.

The product initializer is called at `0x80f335e2` by `0x80f335e0`, itself called
at `0x819481d6`. Pool creation runs through
`0x80f4e6e0 -> 0x8151a9aa -> 0x8151e40e -> 0x8151e334`.
The final initializer iterates the records, obtains backing memory for their
size, and calls `0x810dfcb0(pool, name, backing, size)`. The latter validates
its arguments and enters the ThreadX byte-pool creator at `0x80fbc4a8`.

`SCI_ALLOC_APP` first tries fixed block pools via `0x8151e584`. Those records
start at `0x81c20090`; the largest configured block is `0x640 = 1600` bytes,
and the terminator is at `0x81c201c4`. A 153600-byte framebuffer therefore
cannot use a fixed block pool. Its fallback with tag `0x33333333` is a byte
pool whose **total capacity is smaller than the allocation**. Allocator
metadata makes the mismatch larger, not smaller.

The kernel's own `LCD_GetMainBuffer` at `0x81010608` independently confirms
which heap stock uses for framebuffer-sized allocations:

```
SCI_MallocZeroed(153856, 0x44444444, "mem_prod.c", 181)
```

Its implementation is `0x8151ea6c`, which calls `SCI_ALLOC_APP` and clears
the resulting allocation. It is not a non-asserting allocation alternative.

WeaverOS constructs two 240x320 RGB565 framebuffers during initialization
(the shell last-frame snapshot and the OS framebuffer), each requiring
153600 bytes. The tested blob used 309608 bytes in the emulator's synthetic
heap across the existing test sequence. Choosing the 100 KiB Base Heap makes
the first large allocation impossible. This is a concrete startup defect;
no device exception log was collected to establish it as the only reset cause.

### Failure handling and allocator compatibility

`0x8151e878` uses `0x80e6a07c(pool, out, size, wait)` for byte-pool fallback.
Tag `0x33333333` passes wait=0; tags `0x22222222` and `0x44444444` use the
stock special wait value `0xaaaaaaaa`. On a failed allocation with a nonzero
error, the SCI wrapper calls assertion routine `0x815208c0`, with
`threadx_mem.c`, line 694. Do not assume this API simply returns null.

`0x80e6a07c` itself validates pool magic `0x42595445`, output pointer and
thread/interrupt context, then calls `0x80e6916c`. Direct use would bypass
SCI's metadata. Existing `SCI_FREE` at `0x8151ebe2` enters `0x8151ebaa`, which
requires a release-function pointer at user_pointer-4 and asserts if it does
not equal `0x8151e410`. **A raw ThreadX pool allocation cannot be passed to
the existing SCI_FREE wrapper.** A replacement allocator must prove matching
release semantics or use a reserved arena whose lifetime is the boot.

The Rust panic handler in the failing source allocates a formatted message
and then spins forever. It neither sets `panic_tripped` nor returns to stock.
The added C null check after `wos_init` cannot catch an infallible Rust
allocation failure or a stock allocator assertion. A claim that OOM always
falls back safely to stock is unsupported by this implementation.

### Independent floating-point context defect

Exact stock context-save instructions at both `0x80e66824` and `0x80e6a5dc`
are `VSTMDB R2!, {S0-S31}`, followed by FPSCR save. They preserve D0-D15,
not D16-D31.

The failing `os/userimg/weaveros-blob.elf` built at 16:30 contains 917
instructions mentioning D16-D31 or Q registers in IDA's analyzed code.
Examples in `wos_init` itself:

```
88cde670  VMOV.F64 D16, #1.0
88cde6ea  VSTR     D16, [R7,#0x80]
```

A task switch between production and use of such a value can corrupt it.
This violates the previously recorded D16-only register-file restriction
(`docs/history.md`); the phrase D16-only there means sixteen
D registers, D0 through D15. It does not mean the individual register D16.
Disable NEON and the 32-register FP extension for all Rust dependencies and
use `-mfpu=vfpv3-d16` for C. Check the **final linked ELF**, including bundled
compiler/library code, for high registers. Compiler flags alone are not proof.

### What the emulation establishes

The existing `userimg_stage1_emu.py` was executed in memory with UserImg made
read/execute only and the initial stack pointer placed 51200 bytes above a
guarded stack base. All five existing checks passed; observed WeaverOS stack
use peaked at 1180 bytes in that sequence. No image or repository test source
was overwritten by that experiment.

It still mocked allocator availability, LCD/stock calls and scheduling.
Consequently it did not test the 100 KiB heap bound, real stock stack depth,
FP context switching or complete boot. The incoming-call case uses a
20-byte synthetic signal which exercises fallback, not the real 264-byte
Stage 2 receive path.

For the next bounded emulator check, enforce the selected pool identity,
reject any 153600-byte allocation from the 102400-byte Base Heap, and bound
App Heap allocations by its configured 12039568 bytes. Distinguish total
configured capacity from currently available space; runtime preflight must
check that separately and fail closed before entering Rust initialization.

### Final ELF floating-point check

`src/re/userimg_fp_check.py` checks executable ELF32/ARM function extents and
uses ARM `$a`, `$t` and `$d` mapping symbols to exclude literal pools. It
rejects D16-D31, all Q-register/NEON instructions and undecoded code spans.
Run it inside the pinned kernel shell:

```
nix develop .#kernel -c python3 src/re/userimg_fp_check.py os/userimg/weaveros-blob.elf
```

On the preserved failing ELF in
`/mnt/data/agent-scratch/weaveros-userimg/failed-26361d10/` it reported
**FAIL: 48297 instructions, 575 functions, 917 violations, zero decode gaps**.
On the parent's rebuilt ELF it reported
**PASS: 48513 instructions, 582 functions, zero violations, zero decode gaps**.
This verifies instruction selection; it does not establish complete device
boot, available heap headroom or stock service ABI correctness.

### Follow-up after the d5df candidate also reset: alignment and thread scope

The owner reported that the allocator/FP-fixed `d5df39cd...` candidate still
boot-looped. The earlier findings remain defects, but are not a complete
explanation of that second reset. No phone access was performed in this
follow-up.

The exact SCI allocator does **not** establish an eight-byte malloc contract:

```
8151e940  LDR   R4, [SP,...raw_byte_pool_result]
8151e942  ADDS  R4, #0x20
8151e946  ADR.W R0, (0x8151e410+1)
8151e94a  STM   R4!, {R0}      ; stores release callback, advances by four
...
8151ea36  MOV   R0, R4        ; returned user pointer
```

A byte-pool allocation returns its native pointer plus **36 bytes** to SCI's
caller. The fixed-block path similarly adds 32 bytes in `0x811955a2`, then
four bytes in the same SCI success path. ThreadX's byte allocation entry
`0x80e6916c` rounds requested size as `(size + 3) & ~3`, guaranteeing only
word alignment. There is no eight-byte alignment step in the SCI wrapper.

The failing Rust `CAlloc` forwards all layouts with alignment <=8 directly to
that native function. Rust objects containing `u64`/`f64` need eight-byte
alignment, so this assumption violates the allocator contract. Existing
emulation explicitly rounded every returned allocation to eight bytes and
therefore could not expose the mismatch. An alignment shim must preserve the
original SCI pointer for `SCI_FREE`; the existing >8-alignment branch already
uses the appropriate original-pointer pattern. Do not assume this defect
always causes a hardware alignment abort: that depends on emitted
instructions and processor configuration. It is nevertheless an ABI defect.

The current-thread slot address itself is corroborated: `0x80f376ec` invokes
the function at `current_thread + 96`, supplying the word at `+100`.
`0x8151a512` copies the pointed-to 12-byte startup record onto its own stack
before invoking the application entry. Reusing the parameter word while that
application remains running is consistent with these two readers; a claim
that no other code ever reads it still requires a complete audit.

There is a separate scope issue: `get_state()` dereferences any nonzero
entry-parameter value before establishing that the current thread is P_APP.
The four LCD-gate hooks live in generic GUI invalidation paths, whose thread
scope has not been proven. Exact `SCI_CreateThread` implementation
`0x8151a528` initializes a MOCOR block with magic `0x20021201` at offset zero
and thread ID at offset four, then gives ThreadX the block at offset eight.
Thus the words at `current_thread - 8` and `current_thread - 4` identify the
MOCOR wrapper and task ID. A check for P_APP ID 21 before looking through the
entry-parameter pointer can prevent treating another task's parameter as a
WeaverState pointer. This is a guard justified by the constructor, not proof
that the existing LCD hook actually ran on another task during the reset.

### Follow-up after the alignment-fixed 40ecc candidate also reset

The owner subsequently reported that the alignment-fixed `40ecc84e...` image
also reset, while the C-only `09a5bb9d...` animation booted. This does not
establish which Rust operation failed. Isolate initialization/rendering with
manual stages while continuing stock dispatch; do not auto-run another full
candidate based solely on a plausible static fix.

Additional exact-kernel checks found no evidence for a missing per-task FPU
enable:

- `0x80e66290` writes CPACR `0x00f00000`; `0x80e66298` writes FPEXC
  `0x40000000` (enable).
- A scan of IDA-defined kernel instructions found only this CPACR/FPEXC write
  pair and a duplicate pair at `0x81a90a0c/0x81a90a14`; no kernel FPEXC
  disabling write was found. This scan does not prove absence in undefined
  bytes or the entire UserImg.
- Task restore `0x80e69628..0x80e69630` unconditionally restores FPSCR and
  S0-S31; task entry `0x80f376ec` does not toggle FPU access. Disabling FPEXC
  globally would also break this existing stock restore path.

The normal P_APP entry stack also satisfies eight-byte alignment:

- Thread creation `0x80f32f60` reserves 136 bytes for FP state.
- Stack builder `0x80f3777c` places its initial register frame at
  `(stack_end & ~7) - 76`.
- Initial restore pops eight bytes of frame tags and 60 bytes of general
  registers, leaving entry SP at `(stack_end & ~7) - 8`, aligned to eight.
- `0x80f376ec` pushes eight bytes, MOCOR wrapper `0x8151a512` pushes 16,
  and APP_Task at `0x88a5fdf2` pushes 16 before its event loop.

The emulator's nominal 51200-byte stack omits the stock FP reservation and
initial frames, but the previously observed 1180-byte WeaverOS usage is far
below that difference. These checks reduce the likelihood of an unconditional
FPU-enable or stack-alignment problem; they do not replace the manual staged
device result.

A further unproven distinction is paging: a small C-only animation may touch
only the first appended code page, whereas Rust initialization accesses code
and literals several pages farther into the appended blob. Flat-memory
Unicorn emulation does not test the stock NAND pager. If initialization dies
before reaching its first native allocation or FP probe, independently test
execution and reads at deeper appended offsets before blaming Rust semantics.

<a id="20-boot-animation"></a>

## Separate native UserImg boot-animation diagnostic

The owner requested a minimal real-phone animation after two full WeaverOS
images reset at the itel logo. This diagnostic preserves the stock OS and
adds a small animated band. It is deliberately separate from the Rust shell.

`os/userimg/src/boot_animation.c` contains only C code and constants. There
is no private heap, mutable global state, Rust runtime or TCB state slot.
All stock external signals and LCD flushes pass through. The two MMI-update
hooks first call stock, then write a cyan block in the top 20 framebuffer
rows and invalidate that rectangle. Its horizontal position follows the
stock tick count. The stock update cadence determines animation speed;
there is no new timer, busy loop or promise of 30 fps.

```sh
bash scripts/build-userimg-animation.sh
```

Artifacts are under `/mnt/data/agent-scratch/weaveros-userimg-animation/`:
`animation.bin` is the tiny native blob; `user-animation.bin` is the complete
stock-shaped UserImg. The builder checks zero data/BSS, scans final FP
instructions and patches the exact phone backup at the same seven proven
hook sites. It never opens USB or writes a phone.

Reviewed image SHA-256:
`09a5bb9deb15efb114c753f44b836837e7b3a60e8cbad3a0751956985df830e9`.

The owner then explicitly authorized the agent to flash this exact
animation test. After a pre-write FDL2-start timeout, the retry wrote only
UserImg and verified the complete 18350080-byte read-back with that hash.
Read-back: `/mnt/data/agent-scratch/userimg-verify-20261106-165741.bin`.
The owner subsequently confirmed the animation appears on the phone, with
flicker alongside the stock UI. Physical boot and execution of this C-only
diagnostic are therefore confirmed. Stock redraws remain enabled in this
test, which is consistent with the observed competing display updates.

The native blob is 336 bytes. Final ELF scan: 123 instructions, eight
functions, zero forbidden FP instructions or decode gaps. The emulator
checks all seven hooks, original signal/LCD argument forwarding, stock
return values, callee-saved registers and stack, RX UserImg pages, two
time-dependent frames, and drawing confined to the top 20 rows. It passes.
These are offline checks, not proof of physical boot or actual LCD calls.

Only the owner may run `scripts/userimg-write.sh` with the exact reviewed
hash. If it boots normally, expect the stock UI with a moving cyan block
above it. Record whether the stock menu opens and keys still work. If it
resets too, restore the known-good stock UserImg and isolate the C hook and
display calls further before enabling Rust. BOOT0, BOOT1 and KernelImg
must remain untouched.

<a id="22-hosted-reboot-findings"></a>

## Hosted WeaverOS: why it reboots, what is proven, what to do next

Written 2026-11-07 for the next session. Everything here is either a device
result the owner reported, a fact read from the exact stock kernel, or an
offline check that can be re-run. Nothing below is a guess unless marked.

### Continuation: owner result, 2026-11-07

The owner confirms `edc9189b` works and requests continuation of Claude's
unfinished stability/calls/SMS work. See the updated top of `handoff.md`.
The old "what to flash next" section below is historical, not current advice.
The emergency *+# hand-back now checks periodic updates, counts three seconds
for both keys and ignores key repeats when recording the start time.

### TL;DR

1. **The display path is solved and proven on the phone.** A flush from our
   hook never reboots. Our pixels reach the panel only on a pass where the
   stock screen update (`STOCK_UPDATE`) ran first; then draw into
   `LCD_GetMainBuffer()` and `LCD_InvalidateRect`. (Green probes `5e92684d`
   and `d3e27d68`.)
2. **Every image that ran Rust code rebooted at the takeover; every C-only
   image ran.** The one Rust image that survived (the old bisect, commit
   e53b911) predates most of the current Rust code.
3. **Prime cause, verified in the kernel: the stock CPU setup turns on strict
   alignment checking** (`SCTLR.A`). Rust for `armv7-linux-androideabi` and
   GCC for cortex-a7 both assume unaligned access is allowed and emit it; on
   this kernel each one is a data abort → silent reboot, at whatever point the
   first such access happens (which is why the crash point moved around).
   RAM mode (fpdoom) programs the CPU itself, so it never sees this.
4. **Fix applied:** `scripts/build-weaveros-host.sh` now builds Rust with
   `+strict-align` and C with `-mno-unaligned-access`. Image
   `e407fea0d995fe95d3807e10d55b7f00226238b9dfbe0df59a6bacdd7b4f6b98`
   (`/mnt/data/agent-scratch/weaveros-userimg-host/user-host-strict-e407fea0.bin`).
   The instruction count rose by ~360, i.e. the compiler did have to split
   accesses it previously emitted unaligned.
5. **Offline verifier:** `src/re/userimg_align_check.py` runs the takeover in
   Unicorn and lists every unaligned data access from blob code, by function.
   Results are in the section below (filled in as runs complete).

### RESULT (2026-11-07): image `90c850d6` RUNS ON THE PHONE

WeaverOS boots, draws and navigates on the device, hosted on the stock kernel.
Root cause of every hosted reboot was the strict-alignment mismatch (above);
the fix is the strict-aligned build of our code AND the standard library via
the flake toolchain. Owner's only complaint: stock's UI flashes through each
pass (the diagnostic build let stock's flush reach the panel). Image
`073bd2cc` drops stock's flush at `lcd_gate` once live (stock's update still
runs first every pass) and removes the green corner marker; nothing else
changed. Next: swallow keys again with the *+# hand-back (keys are still
forwarded to stock in these diagnostic builds -- press arrows only), heap
gate 2 MiB, throttle present(), hand back to stock on a Rust panic instead of
spinning, then a safe periodic wake-up for smooth animation.

#### `073bd2cc` on the device: black, backlight on, WeaverOS alive underneath

Stock's idle timer dims, then turns the backlight off AND sleeps the panel
(`MMIDEFAULT_CloseAllLight` → kernel `LCD_EnterSleep`); while asleep the
kernel `LCD_InvalidateRect` returns early, so every flush is a silent no-op.
Stock's key path wakes it with `0x88b2f3e9` (void: LCD exit-sleep, a stock
redraw our gate drops, backlight on, timer re-armed); `0x88b2f06d` (void)
re-arms the idle timer; `0x88b2ee91` returns 1 while on/dim, 0 asleep. All
three verified by disassembling the backup image. Image `edc9189b`
(commit 9a486aa): WeaverOS owns the keys (*+# 3 s hands back), wakes the
panel itself, re-arms the timer every 5 s, 40 ms tick with a pre-allocated
signal (nothing allocated in the timer callback; ext_signal swaps a spare
block in for the loop to free), present only on change, panic → hand back
via setjmp/longjmp, `wos_signal` peek for Phase 2, 12 s gate, heap gates
2 MiB / 512 KB. Verifier: 0 unaligned accesses; the wake/keep-awake/timer
paths ran in emulation without faults. Awaiting the device.

### Device evidence (chronological, this session)

| Image | What it did at takeover | Result |
|---|---|---|
| pass-through `f67bb5d9` | nothing (hooks forward to stock) | boots like stock |
| C animation `09a5bb9d` | after `STOCK_UPDATE`, draw a band + invalidate | works (flickers) |
| bisect `93a50348` (e53b911) | stock update first; at 44–60 s: slot write, 3×150 KB allocs, `wos_init`, `wos_frame`, full copy + invalidate | **stayed up**, WeaverOS frame shown |
| host.c blink builds | took over on first hook; blinks; Rust init | reboot after 1,2,3,5,2,4 blinks (varying) |
| `447936c3` | 12 s gate, stock update first, `wos_init_own` | stock, then reboot, no WeaverOS |
| `e96f6a84` | 30 s + heap gate, light path, gate DROPPED stock flush | dark 1–2 s, reboot |
| `af7ffa96` | same, gate pass-through | black (backlight on), reboot |
| `5e92684d` green probe, no stock update | paint green once, hold | **black, no reboot** |
| `d3e27d68` green probe, stock update first | paint green every pass | **green shows** (on keys / stock cadence) |
| `5b54a01d` real build, light path, no timer | claim, `wos_init`, frame, flush | reboot after 30 s, nothing shown |
| `32b7341c` step counter (green bars), `wos_init_own` | bars before each step | not flashed (owner paused) |

Reading: the three things that never reboot are C-only. The only Rust image
that survived is the old bisect. Rust changed a lot after it (allocator
alignment shim, `new_minimal`/`from_leaked`, clamps, probes), which changes
exactly where the first unaligned access falls.

### Facts read from the exact stock kernel (IDA, `kernel-exact.elf`)

- The MMU/cache enable routine sets, in the CPU control register, the
  alignment-check bit along with the MMU, caches and branch prediction; a
  second routine in the same family also sets it. So user code on this kernel
  runs with strict alignment checking on. (Our C hook code is simple and
  naturally aligned; the Rust shell does byte-buffer and text work where the
  compiler merges byte loads into word loads unless told not to.)
- `SCI_ALLOC_APP` has no failure path: a pool that cannot satisfy a request
  asserts (`threadx_mem.c:694`). Keep the heap gate (read the app pool's
  `available` word at `0x81C903D4+8`; magic `'BYTE'` at `+0`).
- The byte-pool wrapper refuses allocation from interrupt/timer context with
  an error that `SCI_ALLOC_APP` turns into that assert. **Never allocate in a
  timer callback.** (Every rebooting build before the probes had a 40 ms
  period timer that did.)
- `LCD_GetMainBuffer` allocates 153856 B only while `*(0x81C20038)` is 0;
  never call it before that word is non-zero (gate kept).
- `LCD_InvalidateRect` takes the LCD driver mutex (handle at `0x81C22108`),
  then waits for the DMA with a timeout that asserts (`lcd.c:1139`). Calling
  it right after `STOCK_UPDATE` returned, from P_APP, is proven safe.
- The per-task software watchdog gives P_APP 180 s; the hardware watchdog is
  fed by its own interrupt. Neither is the reset cause.
- The APP loop ignores the return value of the external-signal dispatch
  (after the `bl` at 0x88a6004e the next instructions overwrite r0 without
  reading it; verified by disassembling the backup image). Swallowing a key
  by returning NULL from `ext_signal` is therefore safe; the loop frees the
  signal itself. Keys must NOT be forwarded to stock once WeaverOS is live:
  stock's key handler would run blind underneath (digits + green = a hidden
  stock call in addition to WeaverOS's own).

### The alignment verifier

```
nix develop .#kernel -c arm-none-eabi-nm -n host.elf > host.syms
nix develop .#kernel -c python3 src/re/userimg_align_check.py \
    --image <user-host.bin> --syms host.syms
```

It mocks the stock imports (alloc returns 4-mod-8 pointers like SCI does),
runs: take over → claim state → `wos_init_own` → first `wos_frame` → present
→ 6 live frames → 4 key events, and prints every unaligned data access from
blob code grouped by function. It is slow (Python hooks on every instruction
and access): allow 10–20 minutes.

Results:

- **Old build (`32b7341c`, no strict-align): 28 unaligned data accesses
  from 3 functions.** By step: take over 0, claim state 0, **`wos_init_own`
  +5 (all in `wp_shell::Shell::new_with_last`, 4-byte stores to 2-aligned
  stack slots: the compiler merged adjacent 16-bit stores)**, first
  `wos_frame` +1, present 0, six live frames +6 (`wos_frame`, same pattern),
  four key events +16 (12 in `core::fmt::num::Display::fmt`: 2-byte reads of
  the digit lookup table at odd addresses, i.e. the clock digits). Stack
  peak 1956 bytes; no unexpected kernel calls.
  This matches the device exactly: the phone dies in the shell-init step,
  and would have died on the first keypress / clock redraw even if init had
  passed.
- **Strict-align build (`e407fea0`): 0 unaligned accesses through take
  over, claim, `wos_init_own`, first `wos_frame`, present and six live
  frames. 12 remain, all in `core::fmt::num::Display::fmt`** (2-byte reads of
  the digit lookup table at odd addresses), hit on the key events. So the
  rebuild fixed every access in our own crates, but NOT the precompiled
  standard library: under LTO each function keeps the target features it was
  originally compiled with, so `core`'s non-generic code (integer formatting)
  stays non-strict. On the device this code runs when numbers are drawn,
  i.e. when the boot animation hands over to Home and the clock is drawn,
  which is exactly the owner's "black, then reboot a few seconds later" with
  image `e407fea0`.
- **Device result for `e407fea0`:** green step bars flickered past (all five
  steps completed), then black (the boot animation's dark start), then a
  reboot a few seconds later. Consistent with the above.
- **Therefore the complete fix is to build the standard library itself with
  strict alignment. Done via the flake (owner's rule: tools come from
  `flake.nix`, not rustup or hand installs):** `rust-overlay` input,
  `rustStrict` nightly (pinned by `flake.lock`, with `rust-src` and the ARM
  target) in the `kernel` shell; `scripts/build-weaveros-host.sh` runs
  `nix develop .#kernel -c cargo build --release -Zbuild-std=core,alloc
  --target armv7-linux-androideabi` with
  `-Ctarget-feature=-neon,-d32,+strict-align`. Image
  `90c850d6d9363e2e3c97190aef67262ee32084b0dfa64b2318f4c3ce29ae5363`
  (`/mnt/data/agent-scratch/weaveros-userimg-host/user-host-90c850d6.bin`),
  FP check clean. **Verifier result: 0 unaligned accesses** through take
  over, claim, `wos_init_own`, first `wos_frame`, present, six live frames
  and four key events (the key path had 12 before). Stack peak 1944 bytes;
  the only other kernel calls are the backlight ADI read/write and
  LCD_SetBackLightBrightness, one set per present, as designed. A longer run
  (12 frames at 300 ms, reaching the Home clock) was started for extra
  coverage; its result goes here when it lands.
  Do NOT work around it by clearing the CPU's alignment-check bit from our
  hook: that is hand-written system-register code (owner's rule), and the
  kernel's own sleep/wake paths set the bit again, so it would come back.

Caveat: the pinned toolchain is stable `rustc 1.99.1` without `rust-src`, so
`core`/`alloc`/`compiler_builtins` are the prebuilt (non-strict) ones. Most
of `core` used by the shell is generic and monomorphised into our crate (so
it is compiled strict), and `memcpy`/`memset`/`memcmp` are our own C in
`glue.c`. If the verifier still reports hits inside sysroot code, install a
nightly with `rust-src` and build with `-Zbuild-std=core,alloc`.

### Lower-ranked items (real, keep the guards)

- Period timer + allocation in the callback → assert. If smooth animation is
  wanted, pre-allocate the tick signal in thread context, or find a stock
  wake-up that does not allocate in interrupt context.
- Dropping stock's flush at `lcd_gate` while NOT calling `STOCK_UPDATE` gives
  a black screen (not a reboot). With `STOCK_UPDATE` first every pass, dropping
  is fine and removes flicker.
- `Framebuffer::from_leaked` must never be dropped (it would free the live LCD
  buffer). `Os` is `Box::into_raw`'d and never reconstructed; fine today.

### What to flash next (one image)

`e407fea0` = the step-counter build (green with N bars before each step,
drawn on the proven path) rebuilt with strict alignment. Expected: stock
~30 s → green bars 1,2,3,4,5 in quick succession → WeaverOS. If it still
reboots, the bar count names the step, and the verifier output for that step
is the next thing to read.

Then, in order: shrink the 30 s gate (the real conditions are the LCD-buffer
word and the heap gate), add a safe periodic wake-up for animation, review and
merge the design pass (worktree `agent-a304aa896442e8387`,
report `/mnt/data/agent-scratch/design/REPORT.md`).

### Where things are

- Hook code: `os/userimg/src/host.c` (step-counter build, commit 3640edd);
  the real no-timer build is commit 27a6270; probes are 60e28e2 / c00d60a.
- Build: `scripts/build-weaveros-host.sh` (strict-align now on).
- Rust side: `os/userimg/src/lib.rs` (`wos_init_own` = bisect path with own
  heap framebuffer; `wos_init` = render into the stock buffer), `glue.c`
  (allocator shim, mem*, fault screen).
- Startup sequence and address map: `docs/device.md`.
- Flash (owner only): `WEAVEROS_WRITE_SHA256=<sha> SPD_NOSUDO=1
  scripts/userimg-write.sh <image>`; stock restore in `docs/handoff.md`.

<a id="24-flicker-and-stock-removal"></a>

## Stock UI flicker and removing the stock MMI (2026-11-07)

Desk analysis from the repository only. No firmware binaries were available
in this session, so nothing here was disassembled or device-tested.

### Owner report

After flashing the hosted image to the phone, WeaverOS runs and draws, but the
stock itel UI keeps showing through and the screen flickers between the two.

### Likely causes, most likely first

1. **The flush gate only covers four call sites, and only on P_APP.**
   `lcd_gate` patches the four `BL 0x882baa14` GUILCD sites
   (`0x882BAE1C/30/86/9C`, `src/re/userimg_patch_plan.py`). Any other route to
   `LCD_InvalidateRect` (`0x80EAA149`) or the layer blend `0x80fb83cd` is not
   gated. Inside the gate, `host()` returns NULL unless the current ThreadX
   thread is P_APP, so a GUILCD flush from any other task or a timer falls
   through to `STOCK_LCD` and reaches the panel.
2. **Stock still draws into the same main buffer.** `STOCK_UPDATE` runs first on
   every pass and writes into `LCD_GetMainBuffer()`. `present()` only overwrites
   it when WeaverOS's frame changed, on a forced wake, or every second. Any
   ungated flush in between shows stock pixels.
3. **The wake path.** `WAKE()` (`0x88b2f3e9`) performs a stock redraw. If that
   redraw uses an ungated path, every idle-timer sleep/wake shows stock.
4. Tearing between an asynchronous DMA and the next `STOCK_UPDATE` (lower
   likelihood; the symptom is stock showing, not bands).

### Candidate fixes (need the firmware first)

- A. Re-present WeaverOS's frame after every pass on which stock drew.
- B. Give stock a private dummy buffer behind `LCD_GetMainBuffer`; only safe if
  no stock code caches the buffer pointer.
- C. Gate `LCD_InvalidateRect` callers beyond the four sites (UserImg callers
  only; KernelImg is never patched).
- D. Make the gate thread-independent (needs a writable "live" word reachable
  from every thread; the blob has no `.data`/`.bss`).
- Not viable: skipping `STOCK_UPDATE` (proven black screen, docs/history.md).

Facts to read from the backup: all xrefs to `0x882baa14`, `0x80fb83cd` and
`0x80EAA149`; which threads call them; whether `LCD_InvalidateRect` waits for
its DMA; whether status bar/softkey layers flush outside `0x882baa14`.
On the phone: count gate pass-throughs where `host()` is NULL, with caller
`lr` and thread id.

### Removing the stock MMI, keeping only the kernel

"Removing" means **not calling** stock UI code, not deleting or relinking it:
the kernel holds ~322 veneers into UserImg plus the T_P_APP entry, stock RW/ZI
lives in kernel RAM, and pages never called are never faulted in, so shrinking
stock gains nothing. KernelImg is never modified.

Stock pieces WeaverOS still depends on: the P_APP task loop, `STOCK_UPDATE`
(display path setup), signal dispatch (modem/CC/SMS/PDP state), the idle and
backlight MMI functions (`WAKE`, `KEEP_AWAKE`, `LCD_ON`), the call MMI APIs
and stock audio. Pure UI that can stop being called: stock drawing, applets,
idle screen and the stock key handler (keys are already swallowed).

Order, lowest risk first:
1. Battery and RTC through kernel APIs (`CHGMNG_GetModuleInfo` `0x80ea8073`,
   `TM_GetSysTime` `0x8127e5cf`).
2. WeaverOS owns idle/backlight; find and stop stock's idle timer
   (started at `0x88b2fd1a`).
3. Call `STOCK_UPDATE` only as much as the display path needs.
4. Calls and SMS through kernel `CC_*` / `MNSMS_*` with a WeaverOS PS-signal
   layer; until then, keep forwarding every `APP_MN_*` signal to stock.
5. Audio, then NV storage (no kernel NV API is recorded yet).

Every stage keeps the `*`+`#` and panic hand-back to stock.

### Findings from the stock PAC (2026-11-07)

Source: `Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip` (sha256
`5e8ea99a…0637cb4`), unpacked in the cloud session. **Both images in this PAC
are different builds from the phone**: the UserImg is shifted (the phone's
GUILCD core `0x882baa14` is `0x882b1656` here) and several documented kernel
addresses (`GET_TICK 0x8151e24f`, `SCI_ALLOC 0x8151e879`) are not function
starts in this kernel. LCD driver addresses do match (`LCD_InvalidateRect
0x80eaa148`, `LCD_GetMainBuffer 0x81010608`, blend `0x80fb83cc`). Use the PAC
for structure only; every patch address must come from the phone's backup.

- UserImg has **no** veneer to `LCD_InvalidateRect`. It reaches the panel
  only through kernel functions that call it. Two veneers lead there:
  - `0x883820e4` → kernel blend+flush `0x80fb83cc` (33 kernel functions
    reach `LCD_InvalidateRect`; this is one of them). Six UserImg call
    sites, in three functions:
    - `0x882b1656` GUILCD core (`guilcd.c InvalidateLcdRect`), and
      `0x8833caa2`, which is only called from the GUILCD core. Both are
      covered by today's `lcd_gate`.
    - **`0x8833cec4`, a thin `ui_layer.c` wrapper that calls the blend+flush
      directly and is not gated.** Its callers (`0x8833b3be`, `0x8833bd4c`)
      are used by stock widgets: list boxes (`ctrllistbox.c`), strings
      (`guistring.c`, which scrolls long text on a timer), and the main-menu
      layer blit (`MatrixMenuSetBltIconMenuDispLayer`). This is the best
      candidate for the stock UI flashing over WeaverOS: any stock widget
      that animates or redraws itself blits straight to the panel.
  - `0x88b4d650` → kernel `0x812c1ab2` (ISP display, used by camera/video
    preview). Not relevant to the idle UI.
- Kernel-side direct callers of `LCD_InvalidateRect`: `0x80eaa5f6`,
  `0x80eaac90`, `0x80ead0a8`, `0x80fb83ac`, plus three in `isp_service.c`.

Next, with the phone's `user.bin`: find the phone build's equivalent of the
`0x8833cec4` wrapper (the other function that calls the blend veneer
outside the GUILCD core), check it's the only ungated path, and gate it the
same way as `lcd_gate` (drop while WeaverOS is live, from any thread).

### Fix, with the phone's own UserImg (2026-11-09)

The phone backup (`user.bin`, sha256 `efb33902…e8cf`, re-dumped by the owner
on 2026-11-09) has the same structure as the PAC:

- One veneer to the kernel blend+flush, `0x8838bb94` → `0x80fb83cd`; no
  UserImg veneer to `LCD_InvalidateRect`.
- Its callers: the GUILCD core `0x882baa14` (already gated), `0x88af6782`
  (only called from that core), and **`0x88af6ba4`, the ui_layer.c wrapper**
  (5 args, returns the blend result). Only two BLs reach that wrapper:
  `0x88af5228` (in `0x88af509e`) and `0x88af5b68` (in `0x88af5a2c`). Neither
  caller reads r0 afterwards.
- Kernel chain that makes this a panel flush: blend `0x80fb83cc` →
  `0x80fb8ad0` → `0x80fb91b2` → `0x80fb82ca` → `LCD_InvalidateRect`.

Fix: a fourth blob entry, `layer_gate` at `0x88cdb030`, patched into those two
BLs (`src/re/userimg_patch_plan.py`). In `host.c` it drops the blit while
WeaverOS is live, exactly like `lcd_gate`, and otherwise calls the stock
wrapper. Builds without a host (diag, stable, launch, animation) get a weak
pass-through from `entry.s`.

Checked in the cloud session, with clang/ld.lld and nightly Rust instead of
the flake toolchain: the patch plan's original-bytes checks pass on the
backup; the FP check passes; `userimg_align_check.py` (now also exercising
the gate) shows a blit passing through before takeover and dropped while
live, with no unaligned accesses. **Not device-tested.** The owner must build
with `scripts/build-weaveros-host.sh` and rerun the verifiers before flashing.

Open item found by the verifier: in this emulation the shell panics on the
first live frame (`fb.rs:152`, "range end index 64572 out of range for slice
of length 76800", which is not a real out-of-range), so the host hands back to
stock. The owner's device runs the shell normally, so this is probably the
emulator or this cloud toolchain, but rerun the verifier with the flake
toolchain: it now prints the host's `to_stock` state.

### Device result: black screen (2026-11-09)

Image `68d21f19` (layer_gate dropping blits while live, plus the census):
the panel stays black with the backlight on, and the owner saw no boot
animation. The only display-path change from the device-proven `edc9189b` is
dropping the ui_layer.c blits, so those blits are what carry the main buffer
to the panel in this build (consistent with docs/history.md: our pixels only reached
the panel on passes where the stock update ran).

Change: while live, `layer_gate` now refills the main buffer with WeaverOS's
frame and lets the blit through (image `dbfbe489…a4db`).
`HOST_CFLAGS=-DWOS_LAYER_PASS` builds a plain pass-through, i.e. the
`edc9189b` display path, as the fallback test (image `e505947d…4e73`).
Both pass the FP and alignment checks; neither is device-tested yet.

<a id="33-stock-cloud-phone-and-hub"></a>

## Stock Cloud Phone, stock menu shortcuts and the itel hub (2026-11-10)

The owner asked to "add more options to the stock OS cloud phone feature".
This page records what the stock firmware actually has and what was built.
All addresses are for the phone's own UserImg (sha256 `efb33902...e8cf`,
file offset 0 = `0x88000000`).

### What "Cloud Phone" is

The stock main-menu item "Cloud Phone" (menu id `0xb0`, text `0x400005de`,
icon `0x400002b7`, handler `0x88abae27` -> `0x882f5130`) is CloudMosa's
**Cloud Phone** client (Puffin, codename *lycoris*, MMI dir `puffin_spi`).
It is a thin client: apps are web pages rendered on CloudMosa servers
(`lycoris-prod-v02.puffin.com`) and streamed to the phone. So:

- There is no app list in the firmware to extend. The catalogue is server side.
- `0x882f4348` (start) takes no URL; the client cannot be told to open a
  given app from the firmware without reversing its protocol.
- Client settings come from `_puffin_.cfg`, `_network_.cfg` (use_wifi,
  data_sim_card) and `_settings_.cfg` (homepage cache). The folder is not
  pinned down yet.
- The supported way to add your own apps is Cloud Phone **Developer Mode**:
  Cloud Phone > left soft key (Settings) > About > press left soft key 7
  times > Yes, then add the IMEI at https://www.cloudphone.tech/my. Any web
  app registered there appears on the Cloud Phone home with a wrench icon.
  (developer.cloudfone.com/docs/guides/developer-tools/)

### Stock main menu table

`0x881c4890`, 23 entries of 24 bytes: `{u32 menu_id, u32 text_res,
u32 icon_res, u32 icon2_res, fn handler, u32 0}`. Labels and icons are
resource ids in the **MMIRes** partition, which `itel-flash` does not write,
so labels cannot be changed by a UserImg patch.

### Browser shortcuts (what the hub patch uses)

`0x8805c5d0(index)` opens the stock (Dorado WAP) browser with
`urls[index]`, `urls` = `0x881b27d4` (23 `const char *`). The browser entry
is `0x88a8fa5a(param)`, URL pointer at `param+0x14`.

`0x8805c5d0` is only called with 0x13..0x16 (from the menu-group-0x86 item
handler `0x8805c6e4` and from `0x8805ce92`); 0x15/0x16 build their URL with
`0x88a8fd10` instead of the table. Live slots:

| Menu item | URL slot | Stock URL |
|---|---|---|
| `0xa1` (text `0x400005a0`) | 0x13 | `http://transsion.mobi/itel_warranty/index.html` |
| `0xa2` (text `0x4000059f`) | 0x14 | `http://carlcare.afmobitek.com` |

Slots 0..0x12 (old China portal links and m.facebook.com) are never read.
`src/re/stock_hub_plan.py URL` writes the new URL over the dead strings of
slots 0..4 (168 bytes at `0x88cbe704`) and points slots 0x13 and 0x14 at
it: two 4-byte pointer changes plus the string. Build with
`src/re/userimg_image.py build`.

Which visible menu items carry ids 0xa1/0xa2 is inferred (Carlcare and
e-warranty); the owner confirms on the phone.

### The itel hub (apps/itel-hub)

One small site, no JavaScript, made for the stock browser and also usable
from Cloud Phone: AI chat, a web launcher that fetches and simplifies
modern pages server side (numbered links, search forms, 3.5 KB pages,
bookmarks), notes, to-do, calculator, unit and currency converter, weather
(Open-Meteo), news (RSS/Atom) and YouTube (yt-dlp + bundled ffmpeg; output
3GP MPEG-4 part 2 at most 240x180 15 fps + AAC mono, or MP3; the stock
firmware has mpeg4/H.263, H.264 and AAC decoders: `mpeg4_dec.c`,
`h264_dec.c`, `aac_dec.c`). Deploy with the root `render.yaml`.
See `apps/itel-hub/README.md`.

Open risks: the stock browser's HTTPS support with modern certificates is
untested on the phone (Render is HTTPS only; Fly.io can serve plain HTTP).

<a id="37-hosted-sd-card-and-flashlight"></a>

## SD card and flashlight in the hosted build

The hosted build (stock kernel kept for the radio) had no storage, so the
Agent could build an app over mobile data but not save it. It now uses the
stock file system, which is part of the UserImg (`sfs_api.c`) and which stock
has already mounted during its own start-up. The SD card is drive `E:`
(stock strings: `E:\Online_Update\tfload.pac`).

### Stock file system entries (dump efb33902, in the firmware map)

Each `*Internal` function logs its own name, which is how they were found.
The public entry is the short `b.w` stub (or small wrapper) right after it.

| Entry | Address | Call |
|---|---|---|
| SFS_CreateFile | 0x880a28c2 | (name, mode, 0, 0) -> handle, 0 = failed |
| SFS_CreateDirectory | 0x880a2994 | (name) -> 0 ok |
| SFS_DeleteFile | 0x880a2b00 | (name, 0) -> 0 ok |
| SFS_DeleteDirectory | 0x880a2b04 | (name) -> 0 ok |
| SFS_CloseFile | 0x880a322a | (handle) |
| SFS_ReadFile | 0x880a327a | (handle, buf, len, *done, 0) -> 0 ok |
| SFS_WriteFile | 0x880a32d0 | (handle, buf, len, *done, 0) -> 0 ok |
| SFS_GetFileSize | 0x880a341c | (handle, *size) -> 0 ok |
| SFS_FindFirstFile | 0x880a3420 | (pattern, find_data*) -> handle, 0 = none |
| SFS_FindNextFile | 0x880a3720 | (handle, find_data*) -> 0 ok |
| SFS_FindClose | 0x880a375e | (handle) |

Names are NUL-terminated UTF-16. Modes: 0x31 open existing for reading
(stock caller 0x8811d68a), 0x12 create new for writing, 0x22 create always.
`SFS_FIND_DATA_T` is 0x22c bytes (stock 0x880eda60): attr u16 at +0x14
(0x10 = folder), length u32 at +0x18, name u16[256] at +0x1c.

All calls run in the caller's task (P_APP) and block, as in stock's own apps.

### In WeaverOS

- `os/userimg/src/glue.c`: `wos_fs_list/size/read/write/mkdir/remove`.
- `os/userimg/src/lib.rs`: `/sdcard/...` becomes `E:\...`; Platform
  `list_dir`, `read_file`, `read_file_prefix`, `write_file`, `create_dir`,
  `copy_file`, `remove_file`. One read is capped at 192 KB because it is a
  single block from the stock heap. Removing works on files and empty folders.
- Flashlight: `wos_torch_set/get`, the same PMIC register as docs/device.md.

### Status

Offline: firmware map check, alignment check and the net emulation pass.
The file system calls themselves cannot be run offline. Not device-tested.
Not done: free space, hot-plug of the card, folders with more than 4096 entries.

<a id="39-hosted-sound-and-microphone"></a>

## Sound and microphone in the hosted build

Status: written and checked offline on 2026-11-10. Not yet run on a phone.

In the hosted build the stock kernel owns the audio codec and the audio DSP,
so WeaverOS asks the stock audio service (mmisrvaud, in the UserImg) the same
way the stock ringer, text-to-speech and recorder do. All calls run on the UI
task. Addresses are in `os/userimg/src/fw/it9220-ls2404-20240815.h`
(`FW_AUD_*`); `src/re/fw_map_check.py` checks them.

### What the stock code shows

- `MMISRVMGR_Request("audio service", req, type)` 0x882df046 returns a handle.
  `req` is 0x14 bytes: +0 u16 priority (0x12c tones and TTS, 0x136 recorder),
  +4 byte auto-free, +0xc client name, +0x10 notify function. `type` is 0xe8
  bytes: +0 type, +0xca u16 route, +0xcc volume, +0xe0 u16 = 1.
- `MMISRVAUD_Play(handle, 0)` 0x88a8eb76 returns 1 when started.
  `MMISRVAUD_Stop` 0x88a8ebc8, `MMISRVMGR_Free` 0x882df0f0,
  set volume 0x88a8ef3c (0..7).
- Tones: 0x88a8f218 `(priority, type, id, ms, hz, flag)` builds a "TONE SRV"
  request that frees itself at the end and replaces the tone that is playing.
  Type 7 is a DTMF key, 8 a generic tone id, 9 a custom frequency (the fifth
  argument). Stock callers found use types 7 and 8 only; type 9 is read from
  the function body. Stop: 0x88a8f3f0.
- Ring buffer (type 2): +4 format, +8 data, +0xc length. The stock TTS example
  at 0x883a40e4 uses format 8 and its data starts with `#!AMR`, so format 8 is
  AMR, not WAV. The WAV format number is not confirmed (5 or 6), so PCM
  playback is not used yet.
- Record file (type 4), stock 0x88ad0f84 and 0x88ad12ee: +4 format, +8 source
  (0 microphone, 1 call), +0xc 0, +0x14 file name (UTF-16), +0x18 name length,
  route 0x1a, volume 9. Format 0 is ADPCM .wav, 1 .amr, 2 .mp3 (suffix check
  at 0x88ad0d42; the recorder app maps its own setting at 0x8811eede).

### What WeaverOS does

- `wos_tone(hz, ms, volume)` and `wos_tone_stop()` in glue.c. The shell's
  ringtones, message tones, alarm and key clicks are played as their lead
  melody, one tone per note (`Sound::lead_note`), from the 40 ms tick.
- `wos_rec_start(name, chars)` and `wos_rec_stop(handle)`: AMR into a new
  file on the SD card. `Platform::record_start/record_stop`.
- Sound stays off after boot until Settings > Hardware test > Sound has been
  tried once, so a fault in this untested path cannot hit every key press or
  an incoming call. Remove `sound_armed` once a phone has played it.
- Settings > Hardware test has Sound, Microphone: record, Microphone: stop.
  Stop reports whether `/sdcard/mic-test.amr` starts with `#!AMR`.
- A hand-back to stock stops the tone and closes a running recording.

### Voice typing

- Agent screen: hold `#`, say the app, press any key (30 s at most). The
  recording goes to `/sdcard/dictate.amr`, is read back, deleted, and posted
  to the hub's `/api/dictate` as `audio/amr`. The words land in the text
  field to check before Build. The hub password is asked first when no key
  is stored.
- Hub: `transcribe()` in apps/itel-hub/app.py converts with ffmpeg and calls
  an OpenAI-compatible transcription API. It needs `STT_API_KEY` or
  `OPENAI_API_KEY` on the server; without one the phone shows that
  speech-to-text is not set up. The conversion and the API call are not
  tested here (no ffmpeg or key in the build container); the routing is.

### Open

- First device run of sound, recording and voice typing.
- A speech-to-text key on the hub (the owner's choice of provider).
- PCM playback (the full synthesized sounds) once the WAV format number is
  known.

<a id="handoff-log"></a>

## Handoff log (2026-11-06 to 2026-11-14)

### Latest handoff — 2026-11-14, LTE clean reload tested

- Readback retains the tested IRAM clock-initializer bits; E4DC bit 0 is a
  stock sleep veto, not LTE-ready. Missing NV type 55 expects 72 bytes in
  0x80F37B60; downstream effects remain to trace. Details in docs/lte.md §0.

- Phone recovered after owner reconnected it; setup diagnostic passed.
  Verified CPU-awake LTE test still produced no VERSION (docs/lte.md §0).
  Temporary busy-loop worker killed; phone responsive. Continue LTE hardware
  investigation, with no probe of CM4 vectors until setup/run markers are clear.

- Fixed assert formatter hook 0x815224AC: IDA shows `fmt, ...` returning
  buffer 0x81C90751, whereas the old hook cleared its first argument as if
  it were sprintf's destination. Hook now formats into stock's buffer;
  asserts print the detail string. QEMU proved original format unchanged,
  correct return pointer and `LTE diag 2a 7` detail. Build 1cbded79b192b8f5…
  deployed; one phone run reached LTE's original VERSION wait.

- mocord now logs NV-load, hook-installation and ready stages, plus a marker
  before `get`/`pr` accesses, to distinguish setup stalls from probe failures.
  Built `af54433ef2514bc9…`; fake-memory QEMU run reached all stages and read
  both a DSP RAM word and a physical register alias. Not deployed to phone.
  Existing build warnings in mocord_trace.h and hook-name truncation remain.

- Offline IDA work identified the IRAM clock initialization behind
  0x813EF180; disassembly and candidate comparison registers in docs/lte.md §0.
  This is a lead, not a verified LTE fix. Phone still offline at last check.

- **Phone currently unresponsive:** planned CM4 probe timed out during mocord
  setup, before its hook-installation marker. There is no evidence that the
  CM4 read executed; earlier causal attribution was premature (docs/lte.md §0).
  Watchdog request did not restore networking. Battery reinsertion requested;
  check setup/storage before further probes. Argon High research still running.

- Fresh Linux boot + clean LTE firmware + cleared shared handshake word also
  failed to elicit VERSION (`lte-clean/fresh-zero.log`), with no GSM assert.
  Opus hit quota; Antigravity Argon High research was started. No LTE success.

- Follow-up: post-start queue is empty; adding stock's missing power-domain
  initializer did not fix LTE. Details and logs in docs/lte.md §0. IDA database
  `/mnt/data/agent-scratch/net-re/k/phonek.i64` opened through IDA MCP.
  Antigravity CLI read-only investigation runs with Opus 5.5 High; collect
  its findings before choosing another register experiment.

- User asked to prioritize 4G. A clean reload of the phone's LTE DSP image
  with boot disabled and reset held did not make the DSP version response
  arrive; LCONTROL remained waiting. Details and limitations in docs/lte.md §0;
  log `/mnt/data/agent-scratch/lte-clean/run.log`. Phone reachable. No flash.
- Next investigate stock boot-time clock/power state and CM4 dependency, and
  capture post-start LTE queue and shared-word state. LTE is not working.

### Latest handoff — 2026-11-14, REGISTERED on the GSM network under Linux

- `scripts/with-phone.sh scripts/phone-mocord-serve.sh start`, wait 30 s, then
  `scripts/phone-at.py 'AT+CREG?' 'AT+COPS?' 'AT+CSQ'` -> `+CREG: 2,1,...`,
  `+COPS: 0,2,"60202",3`, `+CSQ: 24,5` (image 5151593f, reproduced twice).
  Fix that made it work: docs/modem.md (mailbox HAL state + DoIdleOnPage timer, now
  in both run scripts as $MBOXHAL). GSM-only mode by default (docs/modem.md).
- **Next 1, data:** `AT+CGATT=1` answers OK but `+CGATT?` stays 0 and
  `+CGREG: 2,0`; `AT+CGDCONT=2,"IP","internet.vodafone.net"` OK;
  `AT+CGACT=1,2` -> `^CEND: 2,,29,16,2`, no address. So GPRS attach does not
  complete yet: find why (GMM/GRR/GRLC traces, line 93 = GPRS LLC cipher
  engine is not forwarded, docs/lte.md). Data bridge is coded in mocord
  (`tun:CID`, interface mdm0, docs/connectivity.md) and needs the kernel with CONFIG_TUN:
  image `/mnt/data/agent-scratch/linux-blockb/user-linux-fc0886a6.bin`
  (sha256 fc0886a69faf8c7ba29655422caca4f7b4d7a402fe66c9bc2c1dcb02e2e02413),
  built, checks pass, NOT flashed, alert not yet sounded
  (`scripts/alert-flash.sh`). Consider adding line 93 to the mocirq node
  before asking for the flash.
- **Next 2, calls:** ATD/ATA through the AT channel; only to the test number
  and only when the owner expects it. Audio: T_AUDIO is parked; plan in docs/connectivity.md.
- `AT+CPIN?` still answers CME ERROR 14 although the SIM is read and the
  phone registers. About 1 run in 6 hangs in start-up (watchdog reboots).

### Latest handoff — 2026-11-14, GSM layer 1 activates but the DSP's answers are never read

- Tools: `scripts/phone-mocord-serve.sh start|log|stop` + `scripts/phone-at.py`
  (live AT session), `scripts/phone-mocord-run.sh` (timed runs; env
  `MOCORD_TRACE=96,24` traces, `MOCORD_WHERE=1` thread positions),
  `scripts/alert-flash.sh` (loud alert when the owner must flash). Reports:
  docs/modem.md..55.
- GSM-only mode: `at:3000:AT+SPTESTMODEM=10,254` after the SIM power-on and
  before `later:MS:0x8150B3EE:0` (docs/modem.md). Then GRR activates GSM layer 1
  ("s_is_layer1_active is changed from 0 to 1!") and "GLAYER1 Task" asserts
  "L1:event fail Act" (layer1_main.c:9897, 0x814A6058): it sent DSP commands
  2 and 27 and waited (120 ticks) for event bit 2 of "GL1 EVENT".
- Cause found: event bit 2 is set by the DSP response handler 0x8117F9F6 on
  response type 0 / 0xE00. The DSP does answer (after the assert: response
  queue in = 7, out = 0; frame queue 9/9), but nobody reads the answers:
  the mailbox LISR runs (trace 0xFE10BB core 2) and the per-core callback
  returns 0 (trace 0xFE10FF) because layer 1's core-2 mailbox callback is
  unregistered. Start-up's `0x80F79E3A` always takes the "inactive" branch
  (`0x81506C24()` is a constant 1) and calls `0x80FDF5F2` (unregister, mode
  word 0x81ECD9BC = 2). Re-registration is `0x80FDF5B6` (frame ISR
  0x80FDE2CE) inside `0x80F79C62` / `0x80F79C1C`, reached from the L1C
  dual-mode handler `0x80FDF9AC` (message types 10/12/14, from 0x80F790D0,
  the "L1C Task" config handler). Under mocord "L1C Task" never runs (runs
  1) and no trace of 0x80FDF9AC appears (module 24). Calling 0x80F79C62
  directly asserts in L1c_ShareMemoryProc.c:1766 (state not prepared).
- Open question: in GSM-only operation on this firmware, who is supposed to
  send the L1C config that re-registers the frame ISR (which task, which
  message), or which other path registers the core-2 callback. Traces seen
  at activation: `L1c_Export.c | 20` then `| 19` (id 0x1800074).
- LTE (docs/lte.md): the LTE DSP never answers after stock releases it; cause
  unknown; GSM first.

### Latest handoff — 2026-11-14, SIM read under Linux; LTE power-on confirm is the next blocker

- Phone: image **5151593f** (owner flashed; lines 10/13 forwarded). Everything
  through `scripts/with-phone.sh scripts/phone-mocord-run.sh MS ...`.
- **SIM works:** `later:1000:0x80F19004:0:0` powers the SIM (vddsim0 stays
  1.8 V), line 10 fires several hundred times, stock logs
  `Merge SIM delta nv: card:0 mcc:602 mnc:2` (the SIM's home network).
  Needed two stubs: freq_hal.c set/restore ARM clock (0x812DA8AC, 0x812DAAFA).
- **Do not call 0x8150AF88** after that: it power-cycles the SIM (CPIN then
  says "not inserted", CME ERROR 10). 0x81505DCC and 0x815E12A6 return 0 and
  show no effect.
- After `later:5000:0x8150B3EE:0` (stack power-on): GSM layer-1 traces appear
  (`MOCORD_TRACE=96`: layer1_main.c, mphhandle.c), SIM files are read, IMS
  confirms, then about 20 s later stock asserts in "MM Task":
  `NAM_IND_AS_AL_powerOn_Confirm failure` (nam.c:14331). The LTE access
  stratum never confirms power-on: the LTE DSP path is not served under
  Linux (stock also registers lines 71 and 93, not forwarded; LTE DSP image
  and its mailbox core unverified).
- `AT^SYSCONFIG?` -> `17,5,1,2`; `AT^SYSCONFIG=13,3,2,4` (GSM only) ->
  CME ERROR 65536014. `AT+CPIN?` stays CME ERROR 14, `AT+CREG?` 2,0.
- Next: (1) get the stack into GSM-only mode before power-on (find the
  accepted ^SYSCONFIG / +SPTESTMODEM form or the work-mode NV/API:
  "lte GetWorkMode is 2", `MNPHONE_GetWorkMode` near 0x80F3949E), or
  (2) serve the LTE side: forward lines 71 and 93, check the LTE DSP image
  in RAM (0x80468000) and its mailbox. Then expect RR to activate GSM layer 1
  (frame ISR 0x80FDE2CE installed, mailbox line 69 counting up).
- Unknown start-up hangs: about 1 run in 6 freezes during start-up and the
  watchdog reboots the phone.

### Latest handoff — 2026-11-14, image 5151593f built (SIM interrupt lines)

- SIM finding (docs/modem.md): stock's SIM driver starts with
  `later:1000:0x8150B3EE:0 later:3000:0x80F19004:0:0` and switches vddsim0
  1.8 V / 3.0 V / 1.8 V, but the card's answer comes by SIM controller
  interrupts 10 (slot 1) and 13 (slot 2), which Linux did not forward.
- **Built, not flashed:** `/mnt/data/agent-scratch/linux-blockb/user-linux-5151593f.bin`
  (sha256 5151593f89712a5f21e8c6477c39cb8f9977dc00e65eb837bcd63994725cdc25):
  e8c24538 plus lines 10 and 13 in the mocirq node. Launch emu ALL PASS,
  loader 9 PASS, dual-boot 8/8. mocord already claims 10 and 13.
- After the flash: `scripts/with-phone.sh scripts/phone-mocord-run.sh 15000
  later:1000:0x8150B3EE:0 later:3000:0x80F19004:0:0 at:8000:AT+CPIN?
  at:10000:AT+CREG? at:12000:AT+CSQ`; expect lines 10/13 to count and
  +CPIN to change. An agent's SIM-polling mocord was refused by the
  permission system; do not run it.

### Latest handoff — 2026-11-14, AT commands work against stock's stack under Linux

- Read docs/modem.md (how stock runs in mocord), docs/modem.md (control interface), docs/modem.md
  (modem timers), docs/modem.md (trace decoding). Owner: get calls and internet
  working; Sonnet agents allowed, phone only through `scripts/with-phone.sh`
  (agent rules: `/mnt/data/agent-scratch/research/README.md`).
- Phone: image e8c24538 (48 MB RAM, /dev/mocirq, swap, watchdog). One command
  runs everything: `scripts/with-phone.sh scripts/phone-mocord-run.sh MS
  [at:MS:AT+CMD] [later:MS:ADDR:ARGS]` (stock's normal start-up 0x80F33EF2,
  109 threads, AT task). Build first: `scripts/build-mocord.sh`.
- Works: `AT` -> OK, `AT+CGMR` -> stock version, `AT+CFUN?` -> 1,
  `AT+CFUN=1` -> OK, `AT+CREG?` -> 2,0, `AT+CSQ` -> 0,99, `AT+SFUN=?` -> (0-5).
  Not yet: `AT+CPIN?` -> CME ERROR 14 (SIM busy), `AT+SFUN=2/4` -> CME ERROR 3.
- Blocker now: the SIM is not powered on / read, so no network search and
  GSM layer 1 is not activated (its frame ISR is installed only on
  activation, docs/modem.md). A Sonnet agent is on the SIM power-on
  (`/mnt/data/agent-scratch/research/sim-poweron.md` when done).
- Keep lines 113/115 claimed but never serviced or unmasked (unmasking 113
  froze the phone; mocord holds them). Stale mailbox messages are dropped
  before the mailbox line is taken.

### Latest handoff — 2026-11-14, stock's modem start-up runs on the phone; image e8c24538 built

- Read docs/modem.md first. Owner: "do whatever you want, get calls and internet".
- **On the phone (image 0cd64906 + swap):** stock's whole modem start-up
  list ran in mocord with real hardware, no assert, no freeze:
  `native:alloc native:sci_alloc native:free call:0x810105A4 txinit
  call:0x8151A9AA call:0x80F473F8 call:0x80F2B98C call:0x815A392C
  call:0x80feddd8 set:0x81c3d43c:2 call:0x8104B65E call:0x815A3B9A:0
  call:0x8154400E call:0x8105DC5A acall:0x813EF820 call:0x80FB241E
  call:0x811F5C3A`. Not run yet: the threads (`txrun`), because they use the
  mailbox and need the interrupt lines.
- **Swap:** 64 MB file `/sdcard/.weaveros/swap` (made 2026-11-14, on). Stock's
  pools need about 25 MB; without swap mocord is killed (OOM).
- **Built, not flashed:** `/mnt/data/agent-scratch/linux-blockb/user-linux-e8c24538.bin`
  (sha256 e8c24538044f9c545de1d7ce95592ee2be093f7661c6e378d98c2915f96d308c):
  0cd64906 plus `/dev/mocirq` (lines 68, 69, 113, 115), gsmdsp taking the
  mailbox lines at open, Linux RAM 0x81000000..0x83fe0000 (48 MB instead of
  22; a 20 s checksum watch showed no writer in the added range), swapon at
  boot. Launch emu ALL PASS, loader 9 PASS, dual-boot 8/8. Supersedes
  32448001. The irqfwd driver and the bigger RAM have never run.
- After the flash: `free`, `cat /sys/devices/platform/mocirq/lines`; push
  mocord + hooks.txt to /tmp (user.bin is on the card); gsmdspd `close`;
  then the list above + `call:0x815252C2` (stock's mailbox init) + `irqfwd`
  + stock's DSP start + `txrun:MS`, watchdog armed, live output.

### Latest handoff — 2026-11-14, stock's scheduler runs in mocord; irqfwd image built

- Owner: "do whatever you want, just get the phone working: calls and
  internet". Plan and facts: **docs/modem.md** (read it first), docs/modem.md §9.
- Done: mocord runs stock's ThreadX scheduler (`txinit`, `txrun:MS`,
  `txtest`; PC and phone), stock's own allocators and SCI/OSA init natively
  (`native:alloc native:sci_alloc native:free call:0x810105A4 txinit
  call:0x8151A9AA call:0x80F473F8 ...`). Build: `scripts/build-mocord.sh`;
  PC runs: `qemu-arm -B 0x100000000 OUT/bin/mocord --fake OUT/fakemem -d OUT CMD...`
  in `.#kernel`.
- Built, **not flashed**: `/mnt/data/agent-scratch/linux-blockb/user-linux-32448001.bin`
  (sha256 324480014122876bbaa72f6e8cdc73935cf7df74a778b3d303f049d9b1ab96e1):
  image 0cd64906 plus `/dev/mocirq` (ums9117-irqfwd.c: lines 68, 69, 113,
  115 to mocord) and gsmdsp taking the mailbox lines at open. Launch emu ALL
  PASS, loader 9 PASS, dual-boot 8/8, driver check 29/29. The irqfwd driver
  has never run.
- Next, in order: (1) owner flashes 32448001; `cat /sys/devices/platform/mocirq/lines`.
  (2) On the phone: gsmdspd `close` (frees the mailbox lines), then mocord:
  stock init list from docs/modem.md with real hardware, `call:0x815252C2`
  (mailbox), `irqfwd`, stock's own DSP start, `txrun`. Watchdog armed.
  (3) Map stock's user image (`dump/backup-20261106-093440/user.bin`,
  RAM `0x88000200` up): `0x813EF820` in the init list jumps into it
  (`0x88A575F1`). (4) An ARM-mode `call`. (5) Then follow what the tasks
  assert on.
- Phone now: image 0cd64906, mocord and hooks.txt pushed to /tmp (lost on
  reboot), SD FAT damaged (read-only after the first delete).

### Latest handoff — 2026-11-14, GSM DSP boots fully under Linux

- Phone runs Linux image **0cd64906** (owner flashed it). Watchdog proven
  (starve test: back in 23 s). `echo 10 > /sys/devices/platform/40600000.pmic/watchdog`
  before risky tests.
- `scripts/phone-mocord-driverstart.sh` now boots the GSM DSP completely:
  both markers, run word 0x5a5a, version string, two responses (0x4d, 0x72),
  no freeze (docs/modem.md §9). Needs mocord + hooks.txt in /tmp first (see below).
- Next: feed frame instructions = run stock layer 1 for real: interrupt
  forwarding to mocord (SPI 68/69/113/115) and stock's ThreadX scheduler.
- Note: this image's kernel is 6.12.0 (default LINUX_SRC ../linux), the
  previous flashed one was 6.12.16; it boots and USB/PMIC/SD work.

### Latest handoff — 2026-11-14 late night (watchdog + ready-word image built)

- Owner agreed to the docs/modem.md route (stock modem code inside Linux) and said
  "ok start" to: one new Linux image with the DSP ready-word fix and a freeze
  watchdog, flashed once by the owner.
- Built: `/mnt/data/agent-scratch/linux-blockb/user-linux-0cd64906.bin`
  (sha256 0cd64906166bbc4497807fc600c34a9d5d54f37515276b9695e80caf123f69c5).
  Contains: ready-word fix 006b7cc, block B clear 8f70e4d, gsmdspd's
  0xE0020000 refusal, PMIC freeze watchdog (docs/modem.md §8). Launch emu ALL
  PASS, loader emu 9 PASS, dual-boot 8/8, gsmdsp_driver_check 29/29.
  **Not flashed.** Owner flashes with `scripts/userimg-write.sh`.
- After the flash: (1) `echo 8 > /sys/devices/platform/40600000.pmic/watchdog`,
  then `echo 1 > .../watchdog_starve`: the phone must restart by itself and
  come back on 192.168.7.2 in about 25 s. (2) `scripts/phone-mocord-driverstart.sh`
  with the watchdog armed: expect marker 2 (0x87654321 at ram 0x20054) from
  the driver's own start, then probably the known freeze and an automatic
  restart. (3) Work on the freeze (sleep vote suspect).
- mocord lives in /tmp after each boot (push `/mnt/data/agent-scratch/mocord/bin/mocord`
  and hooks.txt, bind-mount hooks.txt): the SD card's FAT is damaged.

### Latest handoff — 2026-11-14 night (mocord: stock modem code running inside Linux)

- Owner goal: "get the mocor driver ready to use and make internet working",
  Linux only (never the hosted image). Route: docs/modem.md, run stock MOCOR's
  modem code inside Linux at stock's own addresses (`mocord`).
- `os/linux/rootfs/src/mocord.c` + `src/re/mocord_prep.py` (files for
  /sdcard/.weaveros/mocord/), pushed with `scripts/phone-push.py`, run with
  `scripts/phone-sh.py`. Build and PC-test commands: docs/modem.md §7.
- On the phone (Linux image 5bdc8bd2): stock radio power-on 0x8106469a and
  all 22 steps of stock layer-1 init 0x8104b65e run natively (about 7,600
  modem register accesses emulated, no freeze). Step lists:
  `src/re/data/mocord-l1init.cmd`, `src/re/data/mocord-gsml1.cmd`.
- The next run (layer-1 init + stock mailbox init 0x815252c2 + GSM l1_init
  steps with stock DSP start 0x8119941e and calibration 0x810eeb6c) FROZE the
  phone. Every call returned; the freeze came a few ms after stock's DSP
  start (docs/modem.md §7).
- **DSP stall root cause found and confirmed on the phone (docs/modem.md §7.1 to
  7.3):** the Linux driver set the ready word 0x801b8000 to 1 before a cold
  start; the DSP then answers 2 and waits. With stock's layer-1 init run by
  mocord and the word left at 0, the DSP writes marker 2 (0x87654321) and
  boots on. Driver fix 006b7cc (29/29), not in any flashed image yet.
- **Open blocker:** the phone freezes 1 to 5 ms after that full DSP boot
  (3 of 3). Suspect: sleep vote with no AP-awake vote. Untested.
- The SD card's FAT is damaged (a freeze during a write): the kernel turns
  it read-only on the first delete. mocord and hooks.txt are run from /tmp
  (hooks.txt bind-mounted over the old copy). Needs fsck.
- Owner asked for a watchdog / self-update so freezes need no manual reset,
  and agreed to discuss the docs/modem.md route as the main plan (issue list given
  in chat). Phone runs Linux image 5bdc8bd2.

### Latest handoff — 2026-11-14 evening (MOCOR route: hosted image rebuilt and checked)

- Owner goal: "get the mocor driver ready to use and make internet working".
  The Linux GSM DSP is still stuck (docs/gsm-dsp.md §14–14.3). The route that uses
  MOCOR's own modem stack is the hosted build (WeaverOS on the stock
  kernel): mobile data through the stock PDP manager and HTTP client
  (docs/connectivity.md), calls through the stock call app (docs/calls-and-sms.md).
- Rebuilt from this branch (includes the 2026-11-13 clock-gate fix 294fc9c
  for the 2026-11-11 crash): `/mnt/data/agent-scratch/weaveros-userimg-host/user-host-48863f57.bin`
  (sha256 48863f57…). Offline checks on this exact image: `userimg_net_emu.py`
  33 ok / 0 problems, `userimg_calls_emu.py` 18/18, `calls_emu.py` 26/26,
  `fw_map_check.py --userimg` 153 entries 0 problems,
  `userimg_align_check.py --own-lcd --no-mem-hook` no unaligned access.
  Not run: `usbdbg_emu.py` (needs clang, not in the kernel shell).
- Not flashed. Owner test: write it, then Settings > Internet (link on,
  http test, https test), then a call to the test number (docs/calls-and-sms.md list).
  If it crashes, note when and whether the cable was in (docs/boot-flash-recovery.md).
- Note: run the emulators without `python3 -I` inside `nix develop .#kernel`
  (-I hides the shell's unicorn); `userimg_calls_emu.py` takes only the image;
  `userimg_align_check.py` needs `--image`.
- Linux driver: `gd_hw_clear_shared` now zeroes 0xB0AC bytes of DSP block B
  before start, as stock's l1c_clear_td2 does (`gsmdsp_driver_check.py`
  29/29). Linux image with it (and gsmdspd's 0xE0020000 refusal):
  `/mnt/data/agent-scratch/linux-blockb/user-linux-0a27ed30.bin` (sha256
  0a27ed30…), launch emu ALL PASS, dual-boot 8/8. Not flashed yet.
- Owner rule 2026-11-14: Linux only. The hosted image 48863f57 was flashed
  and hung after the WeaverOS screen; do not offer the hosted route again. The phone was
  frozen by a 0xE0020000 read and is off USB; it needs a battery pull.

### Latest handoff — 2026-11-14 later (GSM DSP: other projects, 3 suspects ruled out)

- Owner: continue RE on calls/driver/LTE, look at similar online projects.
- docs/gsm-dsp.md §14: ruio-f286 / f286-bringup (same SoC, Linux, their LTE DSP
  stalls like our GSM DSP), Nokia-2660-Emulator (fakes the DSP; GPTA
  `0xE0020000`, RF SPI `0x40070000`). Ruled out: ECC-corrupted image (PAC
  identical), clock/power/INTC enables (all as stock), `0xFF` tail
  (zeroed, still no progress). Next: stock-order table download, mode
  `0xAA`, PMU `0x0CC` bit 1, GPTA; a stock-side trace is the reliable way.
- phone-dsp.py: port numbers now hex like gsmdspd.

### Latest handoff — 2026-11-14 (fastest calls + internet: dual boot built)

- Owner: "find out how to get internet and calls working fast", "add any
  missing thing to it".
- Fastest working calls, SMS and mobile data = the stock phone. Fastest
  Linux internet = USB cable sharing (works, docs/linux.md). The missing piece was
  that the Linux image had no way back to the stock phone: the dual-boot key
  (docs/calls-and-sms.md route B) existed but was off. It is now on by default in
  `scripts/build-linux.sh` (`STOCK_KEY=0x30`, `LAUNCHER_ONLY=1` relinks only
  the launcher).
- Image: `/mnt/data/agent-scratch/linux-dualboot/user-linux-8f7d0e5f.bin`,
  same Linux as the flashed 5bdc8bd2. Checks pass (dual-boot 8/8, launcher
  hand-off). Not flashed; the owner writes it.
- Phone test: power on, tap 0 a few times on the logo → stock phone (call
  the test number, mobile data in the stock browser). Press nothing → Linux
  about 8 s later than before.
- Linux GSM: still blocked at "DSP runs nothing after ready" (docs/gsm-dsp.md).
  Hosted WeaverOS calls are still untested on the phone (docs/calls-and-sms.md).

### Post-flash hardware checks — 2026-11-13

- New kernel confirmed over USB telnet: Linux 6.12.16-itel #10 built
  Nov 13 16:02:19. tail_mode=1. WeaverOS GUI process is running.
- USB Ethernet works: standard ping 3/3; payload sizes 6,7,10,11 each
  2/2, no loss. These are initial checks, not a sustained-transfer proof.
- SD mounted. FAT reports previous unclean unmount; no fsck/repair run.
- Command ioctl recognized: command 0 0 2 0 0 returns ENXIO with driver
  running=0, as intended, rather than ENOTTY. No DSP start/load/stop issued.
- Stock DSP snapshot saved BEFORE experiments via daemon TCP 4729:
  work/gsm-postflash-stock-20261113-161327.txt. Parameter range now 0x800,
  tables 0x3000 and scratch 0xB30. Includes word477=1, word476=0x870133.
- Read-only logs: work/linux-postflash-health.txt and linux-postflash-log.txt.
- Desktop status window repaired for this session by launching view with
  absolute WAYLAND_DISPLAY; MCP server itself lacks display environment.

### Phone flashed and readback verified — 2026-11-13

- Owner explicitly asked agent to flash this prepared image (overriding
  the earlier owner-only execution instruction for this exact flash).
- UserImg only written with scripts/userimg-write.sh; all 18350080 bytes
  read back and SHA256 matched:
  5bdc8bd2b68fa87f8067a1de14a6341a537da0827b129449f5b95f3cad5ab84d.
- Readback/log: /mnt/data/agent-scratch/userimg-verify-20261113-161025.bin
  and matching .log. BOOT0, BOOT1 and KernelImg untouched.
- Owner told to unplug and power on. Boot/new USB tail/command ioctl
  hardware checks pending. DSP run blocker remains; this is a development
  Linux image, not working telephony.
- genui tools reported open success but user confirms no window appeared;
  subsequent patch says window absent. Investigating desktop launch.

### Linux test image and additional DSP results — 2026-11-13

- Prepared image user-linux-5bdc8bd2.bin, full hash and owner-only write
  command in docs/linux.md. Build, loader/decompression,
  29 driver comparisons, 23 GUI unit tests, 4 ARM GUI checks pass.
- Not flashed. Installed phone still has old driver and no USB tail_mode.
- Two new RAM tests FAILED to unblock DSP: clear stock's extra regions;
  then parameter command 0 with params [0,2,0,0] + kick. Run word stays 0,
  command unread. DSP stopped at end. See docs/gsm-dsp.md section 12.
- IDA verified target core2/zero payload. Suspected startup callee
  0x815B903C is a no-op, not a timer initializer. Boot callback only sets
  an AP byte on its unconditional path; its conditional path needs study.
- Linux health: SD mounted, RTC responds but date wrong, battery/charging
  readings present, ALSA playback node exists. Full OS/telephony NOT ready.

### Linux driver continuation — 2026-11-13

- Added GSMDSP_IOC_COMMAND (6): stock-format 12-byte command queue, seven
  usable slots. Queues only; KICK is separate so a failed kick can be
  retried without duplicating a command. gsmdspd: command NUMBER P0 P1 P2 P3.
- Reject invalid FrameInst/command/RespQ indices; serialize KICK, FRAMES,
  COMMAND against STOP/START. gsmdspd uses the shared UAPI header; fixed
  its 40-token parser's missing terminator slot.
- PC stock/driver comparison 29/29; ARM driver W=1 compile and static
  gsmdspd compile pass. Linux GUI host tests 23/23. Not on phone yet.
- DSP execution still blocked. No new image flashed; no call attempted.

### DSP continuation result — 2026-11-13

- Fresh restart capture completed at uptime 1 min on ttyACM1; committed
  docs/research/gsm-dsp-stock-20261113.txt preserves all 628 memory rows.
- Exact captured parameter block tested from RAM: ready=2 after 1 ms,
  run word remains 0 over ~8 seconds; DSP stopped afterward. See docs/gsm-dsp.md.
- Next: investigate boot mailbox/shared counter handling and frame timer.
  Core 2 / zero payload already matches stock decompilation.
- Note captured parameter range is only 0x700: word 477 lies outside it.
  Obtain remaining bytes on a fresh boot if needed; do not claim full
  parameter-block equivalence from this test.

### Continuation — 2026-11-13 (DSP baseline capture)

- Serial works. Two complete captures saved in work/, but uptime 40 min
  proves neither is a fresh restart baseline. Plain reboot did nothing;
  sync; reboot -f sent next. Check re-enumeration and uptime, then capture
  the three regions from docs/gsm-dsp.md before any stop/load/start.
- Mailbox audit: stock mbox_kick_core(0,2) uses second argument as target;
  target 2 / zero payload matches our driver. See docs/gsm-dsp.md section 10.
- No flash, DSP load/start, or calls performed in this continuation.

### Latest handoff — 2026-11-13 (USB on the phone: first test results, fix)

- GSM DSP BOOTS UNDER LINUX on the phone (ready word 2 after 1 ms), see
  docs/gsm-dsp.md "Phone results". Idle frames are queued but NOT consumed: the
  DSP never sets its "run" word (0x80119CA4). docs/gsm-dsp.md is
  the hand-off spec: stock bring-up order, what our driver skips, the
  AP->DSP command queue (dp 0x70C) and parameter-table protocol, the
  experiments to try next, and where each call step is in the research.

- Image d87b568f ran on the phone: boots, SD mounted, serial shell on
  ttyACM0 works, usb0 up at 192.168.7.2, gsmdspd running.
- Fault 1: IN data (phone to PC) often only left when the PC sent
  something: TX-complete interrupts are missed, and every interrupt also
  reads INTRTX. Fault 2: data into CDC ECM (hw endpoint 1, which carried
  bulk IN and bulk OUT) arrived damaged: ICMP InCsumErrors on every reply,
  ARP requests from the PC never answered, so PC to phone networking fails.
  Phone to PC ping works. Serial input (endpoint used one way) was intact.
- Fix in ums9117-musb.c: 1 ms hrtimer poll of the status registers, and
  every endpoint one direction only (FIFO_RXTX, endpoints 1..7), as os/usbdbg
  does. Image 13a79c98 (copy user-linux-13a79c98.bin); launch and loader emu
  PASS; NOT yet phone-tested. Restore image: user-linux-d87b568f is the
  previous one (rebuild from 9a367c7 if needed).
- Kernel has no CONFIG_PACKET (raw sockets fail with EAFNOSUPPORT).
- 13a79c98 on the phone: real cause found. Byte reads of the RX FIFO give
  a wrong LAST byte when the packet length is 2 or 3 mod 4 (lengths 0/1 mod
  4 fine); this broke ECM and also serial commands (a final \r read as 'z'
  left the shell in PS2). Fix: tail of 2-3 bytes read with one 32-bit read;
  /sys/module/ums9117_musb/parameters/tail_mode 0/1/2 switches the method
  at run time. Image f68a3751 (copy user-linux-f68a3751.bin), emu PASS, not
  phone-tested. Serial upload helper: scratchpad rup.py (answers ash's
  ESC[6n, raw head -c chunks, md5 per chunk).

### Latest handoff — 2026-11-13 (Linux drivers, branch claude/drivers-takeover)

- Took over from agy (out of quota). Linux 6.12 image now has: microSD
  (ums9117-mmc), PMIC (RTC, battery, charger, torch, key light, vibrator,
  power off/restart), LCD backlight, USB device port (ums9117-musb: serial
  shell on ttyACM0, network 192.168.7.2 + telnet), loudspeaker (ums9117-audio,
  ALSA, docs/linux.md). Details: docs/linux.md, docs/linux.md, docs/linux.md.
- Codex review findings (ADI error handling, RTC epoch window 2024..2033,
  contacts safety, clock_settime64, SD mount order) fixed in 772dd5e; the
  same RTC fix went into the hosted build (os/phone/src/lib.rs).
- Build: `nix develop .#linux -c env LINUX_SRC=… BUSYBOX=tools/busybox-armhf
  CROSS=armv7l-unknown-linux-gnueabihf- scripts/build-linux.sh` →
  /mnt/data/agent-scratch/linux/user-linux.bin (about 1.8 MB free in the
  partition). Kernel W=1 clean, GUI tests 14/14, linux_gui_check 4/4 under
  qemu-arm. NOTHING here has run on the phone; only the owner writes it
  (scripts/userimg-write.sh).
- Phone-test risks: USB bulk by PIO (stock uses DMA); USB bring-up on a cold
  controller (drop the usb@20200000 node if boot hangs); speaker gain and PA
  set-up byte guessed (sysfs spk_gain, pa_cfg).
- Calls: impossible under Linux as is (the GSM stack lives in the stock
  ThreadX kernel). They go through the hosted build: see the next entry
  and docs/calls-and-sms.md.

### Latest handoff — 2026-11-13 (calls: routes studied, hosted call path audited)

- `docs/calls-and-sms.md`: the four ways to get calls (hosted, dual boot, stock
  beside Linux, the stack as a Linux program) with firmware evidence, and
  the owner's test list. Chosen: hosted for calls, dual boot for Linux.
- Hosted call path audited against the stock call app and fixed: SIM slot,
  return values (`MakeCall` returns 0 when sent), a 4 Hz check against
  stock's call table (`call_state.rs`, `sync_call`), `SETUP_IND` call_form,
  DTMF and loudspeaker through stock functions.
- New PC checks: `src/re/calls_emu.py` (stock call app alone, 26 checks) and
  `src/re/userimg_calls_emu.py IMAGE` (the built image, keys to modem
  requests, 18 checks). `userimg_align_check.py` needs `--no-mem-hook` for
  the live path and now models the bus clock bits.
- Launcher: `-DWOS_STOCK_KEY=0x30` keeps the stock phone for a boot when 0
  is pressed during the logo (`src/re/userimg_dualboot_emu.py`). Off by
  default; the default launcher code is byte-identical.
- Route C first step: `src/re/secure_state_scan.py` (the boot chain never
  leaves the Secure state) and the stock memory table in docs/calls-and-sms.md. Next step
  is two `itel-debug peek` reads on the phone.
- Nothing ran on the phone. No call has been made yet.

### Latest handoff — 2026-11-11 (A 20ae7a96 and B f48dd522 crashed on the phone)

- Owner: "it crashed both of them" (no detail yet: when, what was on screen,
  cable in or not).
- Shared by both and never run on a phone: the blend veneer gate (PR #33),
  the USB link changes of PRs #34 to #36, sound/mic (dormant until used).
- Prime suspect: since PR #35 `wos_usb_poll` reads the MUSB DEVCTL register
  (0x20200060) on every 10 ms poll, cable or not. PR #32 only touched the
  controller when the charger bit was set, and that image (cd98d39e) ran.
  If stock gates the USB controller clock with no cable in, that read
  faults in timer context.
- The gate was re-checked on paper: all six stock callers pass exactly five
  arguments (one on the stack), the kernel entry reads one stack argument.
- Test images (USB link off with `-DWOS_NO_USBDBG`, which had stopped
  compiling: `usb_cb` unused): 1 own path, 2 stock flush path, 3 own path
  without the veneer patch (`WOS_NO_BLEND_VENEER=1` for
  userimg_patch_plan.py, diagnostic only). Order: 1; if it crashes, 3; if 1
  is mangled, 2.

### Latest handoff — 2026-11-10 night (voice typing)

- Agent screen: hold `#` records the request, the hub's new `/api/dictate`
  turns it into words (docs/history.md, apps/itel-hub/README.md). The hub needs
  `STT_API_KEY` or `OPENAI_API_KEY`; until the owner sets one the phone says
  speech-to-text is not set up. Untested on a phone and against a real key.

### Latest handoff — 2026-11-10 night (sound and microphone, hosted)

- New: sound and microphone in the hosted build through the stock audio
  service, `docs/history.md`. Tones (one per melody
  note) for ringtones, message tones, alarm, key clicks; AMR recording to the
  SD card. Untested on a phone.
- Sound is off after boot until Settings > Hardware test > Sound is tried
  once (`sound_armed` in os/userimg/src/lib.rs). Remove that once proven.
- Corrected: ring-buffer format 8 is AMR, not WAV (the TTS data is `#!AMR`).
- Screen: the other kernel LCD imports in module 0x882dccxx belong to
  autotest_device.c (factory test), not to normal running. Nothing to gate.
- Next: device result for images A/B; voice typing needs speech-to-text on
  the hub (provider and key are the owner's choice).

### Latest handoff — 2026-11-10 (third hosted device result: mangled; blend gate)

- PR #31 image: picture mangled with no pattern, strip unreadable. So stock
  still reaches the screen hardware while WeaverOS drives it.
- Found: the kernel blend 0x80fb83cd (programs LCDC + SPI, starts a
  transfer) is imported through ONE veneer, 0x8838bb94, with six stock
  callers. Only the GUILCD core and the ui_layer wrapper 0x88af6ba4 were
  gated; ui_layer.c 0x88af67ce / 0x88af67f4 / 0x88af6840 call the veneer
  directly. host() also returns NULL off the UI task, so any other task's
  blend passed too.
- Fix: `userimg_patch_plan.py` VENEERS re-points that veneer's address word
  to blob entry 4 `blend_gate` (entry.s; weak pass-through for the other
  builds). Own path live: drop (UI task via Host, other tasks via the LCDC
  marker, read only when the LCDC clock gate bit is set). Stock flush builds
  (`-DWOS_STOCK_FLUSH`): refill the main buffer, then pass.
- Strip now ends `B<n> U<n>` (blends handled, USB link state). The debug
  link shows `lcd.fail_*` and logs one line per panel repair.
- Two images delivered: A own path, B stock flush path (README-complete.md).
- Other kernel LCD imports not gated (seen in the veneer list): 0x80eaa0b7
  LCD_InvalidateRect (1 caller, 0x882dcc32, sleep/wake code), 0x80eaa455 and
  0x80eaa4f5 (sleep/wake module 0x882dccxx), 0x80ea8073 (24 callers, not a
  draw call by its body). Look here next if B still shows stock.

### Latest handoff — 2026-11-10 (USB debug link)

- New: a live debug channel over the phone's USB cable, in both builds.
  Phone side `os/usbdbg/` (polled MUSB, PIO, no interrupts, no DMA), PC side
  `src/dumper/itel_debug.py` (`itel-debug watch/log/peek/poke/screenshot/key`).
  Details and unknowns: `docs/boot-flash-recovery.md`.
- Hosted C logs with `wos_log(fmt, ...)`; counters go in
  `wos_dbg_port_stats` (host.c). Rust log lines and panics land in the ring.
- Tested end to end against a register model of the controller only; the
  first phone run decides whether soft-disconnect and FIFO PIO work here.
- The compiled hosted blob's USB code also runs under unicorn against the
  model (`src/re/usbdbg_emu.py host.elf`): all commands pass at both speeds,
  no unaligned or stray accesses, one poll ~22k instructions.

### Latest handoff — 2026-11-10 (second hosted device result: glitching)

- With PR #30 the phone no longer froze, but the owner saw glitching and the
  strip was unreadable. PR #30 re-ran the panel set-up (with a panel reset)
  after only 3 late frames, and late frames are common on the device.
- Now: a frame may take 150 ms before it counts as late, only 20 late frames
  in a row re-run the set-up, and the strip is drawn double size.
- Still unknown: why frames are late at all (bus slower than 48 MHz under
  stock? raw bit cleared by stock?), and whether stock re-programs the panel
  path repeatedly (R keeps rising). Ask for a photo of the strip.

### Latest handoff — 2026-11-10 (first hosted device result: freeze after takeover)

- Owner flashed a hosted image: WeaverOS took the screen over (the own-LCD
  path works), then froze with the strip `F66 T0/10 I2 R1 W0 E1 K0`.
- Reading: 10 late frames while stock still touched the panel, then
  `lcd_own.c` switched the LCDC interrupt on (its 3-late-frames fallback) and
  the stock kernel's handler took it. Fix: never enable that interrupt; three
  late frames in a row now re-run the panel set-up (counted in R). This is
  the best explanation, not proven until the next device run.

### Latest handoff — 2026-11-10 (complete test image)

- The hosted build now also has the SD card (stock file system, drive E:)
  and the flashlight, so one image carries everything merged so far:
  Glowgrid, apps, Agent app building, calls/SMS, mobile data, vibration, key
  light. `docs/history.md`. Not device-tested.
- Image and the single test list: project files weaveros-builds/
  `README-complete.md`.
- Found but not used yet (for sound and the mic in the hosted build): the
  stock audio service. `MMISRVMGR_Request("audio service", req, type)`
  0x882df046, `MMISRVAUD_Play(handle, 0)` 0x88a8eb76, `MMISRVAUD_Stop`
  0x88a8ebc8, `MMISRVMGR_Free` 0x882df0f0. Worked examples: stock TTS plays a
  WAV buffer at 0x883a40e4 (type 2, fmt 8, data, len); the recorder records
  to a file at 0x88ad1222 / 0x88ad0f84 (type 4, fmt, source, name at +0x14,
  name_len at +0x18; volume at +0xcc, route mask at +0xca).
- Next: device result; sound and mic through that audio service.

### Latest handoff — 2026-11-10 (the phone builds and installs apps)

- Agent screen: type an app, Build. With mobile data (hosted build) the
  phone logs in to the itel hub once (password -> `hub_key` in settings),
  has the hub build the app, downloads it into the apps folder and opens
  it. Hub side: `POST /api/login`, JSON 401 on `/api/*`. Details in
  `docs/ui-and-apps.md`. Tests: `cargo test -p wp-shell agent`,
  `python3 -m unittest test_builder` in apps/itel-hub.
- Checked end to end in the simulator against a local hub with a fake AI
  (`WOS_SIM_NET=1 WOS_SIM_HUB=...`). Not device-tested.
- Next: device test of the hosted image; mic dictation waits on a mic
  driver; "change this app" from the phone.

### Latest handoff — 2026-11-10 (vibration and keypad light)

- New drivers for both builds: vibration motor and keypad light, PMIC
  registers over ADI (`os/phone/haptics.c`; hosted in `os/userimg/src/glue.c`
  with the registers in the firmware map). `Platform::vibrate` /
  `set_key_light`, Settings > Hardware test. Details:
  `docs/device.md`. Not device-tested.
- Cloud build of the launcher image without the stock .pac tools: the
  pinmap (288 pairs + 64 bytes) and keymap (128 bytes) can be cut out of any
  delivered WeaverOS-only image (they sit together in the embedded RAM image
  and equal the stock KernelImg tables at 0xaeb9c0 / 0xaeb940); a `nix` shim
  that runs the `-c` command with the fetched gcc-arm-embedded, xxd and make
  on PATH is enough for `scripts/build-weaveros-launcher.sh`.
- Next: sound output and microphone (needed for dictation on the phone).
### Latest handoff — 2026-11-10 (mobile data and HTTPS)

- The modem cannot be extracted from stock: the protocol stack is part of
  the stock KernelImg (docs/calls-and-sms.md, docs/connectivity.md). Internet is therefore in the hosted
  build: `os/userimg/src/net.c` drives the stock PDP manager and HTTP client,
  `Platform::net_*` / `http_*` expose it, Settings > Internet tests it.
  Details: `docs/connectivity.md`.
- Checked offline against the real stock code with
  `src/re/userimg_net_emu.py` (33 checks pass). Not device-tested. Image and
  test list in project files weaveros-builds/ (README-internet.md).
- Simulator: `WOS_SIM_NET=1` gives it a real network through curl.
- Next: device result; then audio/mic/vibrator/keypad light bare-metal for
  WeaverOS-only; custom HTTP headers.
### Latest handoff — 2026-11-10 (apps and the voice app builder)

- WeaverOS now runs apps: Weave scripts (`.wapp`) from `/sdcard/apps` and
  six built-ins, via the new Apps tile. Language, runtime and the hub's
  voice builder (`/build`): `docs/ui-and-apps.md`; language reference
  (also the builder's prompt): `apps/itel-hub/weave_spec.md`.
- Phone and hub interpreters are kept equal by shared tests in
  `apps/weave/tests/` (cargo test -p wp-shell; python3 -m unittest
  test_weave test_builder in apps/itel-hub).
- Installing from the phone and dictating on it wait on internet and mic
  drivers ("Port stock drivers into WeaverOS" thread).
- Image `user-weaveros-apps-f61bcb76.bin` + `README-apps.md` +
  `sdcard-apps.zip` in project files weaveros-builds/ (built from the
  Glowgrid line; stock region byte-identical). Not device-tested yet.
- Cloud build that worked (no full nix shell): worktree, stock .pac from
  the androiddatahost zip, user.bin from uploads/hearth, gcc pack_reloc,
  `nix build --inputs-from path:<tree> nixpkgs#gcc-arm-embedded nixpkgs#xxd
  nixpkgs#gnumake`, maps via `unpac` + `fphelper_t117 unpack`, a `nix`
  shim that runs the `-c` command, then scripts/build-weaveros-launcher.sh.

### Latest handoff — 2026-11-10 (Glowgrid restyle)

- The whole UI now follows the owner's design system, Glowgrid
  (github.com/maxmaster55/pixal_design_system): `docs/ui-and-apps.md`.
  Themes Ember/Forge/Frost in Settings > Display > Theme; Plex/Silkscreen/
  Pixelify/VT323 bitmap type; cave scenes on home and lock.
- WeaverOS-only image `user-glowgrid-5f652d44.bin` in project files
  weaveros-builds/ (README-glowgrid.md). Same stock region as the
  device-proven `1923dd00`; only the WeaverOS blob differs. Not device-tested.
- Cloud recipe for the launcher image: `OUT=... NIX_DEVELOP_ARGS="--override-input
  rust-overlay git+file://<local rust-overlay checkout>?rev=<flake.lock rev>"
  scripts/build-weaveros-launcher.sh`, with an `xxd` on PATH (the kernel
  shell has none) and the device inputs (pinmap/keymap from the stock .pac
  KernelImg via `fphelper_t117 unpack`, the user.bin backup).

### Latest handoff — 2026-11-09 (hosted calls and SMS)

- Hosted build with its own panel path, radio status, SMS send/receive, power
  menu, real battery and clock: `docs/calls-and-sms.md`. First image
  `user-calls-sms-362446bd.bin` in project files weaveros-builds/, waiting
  for the owner's device test (README-calls-sms.md).
- 15:43 check-in: SIM PIN/PUK screen (docs/calls-and-sms.md). Image
  `user-calls-sms-35d48afa.bin` supersedes 362446bd.
- Device result 362446bd: stock drew over WeaverOS, glitch, no response.
  Cause found: stock's ESD check task (docs/calls-and-sms.md). Fix image
  `user-calls-sms-88c4a9ad.bin` stops it, repairs the panel path, shows a
  diag strip and a panic screen.
- 20:43 check-in: no device result yet. Internet/browser research in
  `docs/connectivity.md` (stock has PDP, sockets, TLS, HTTP and
  a WAP browser; suggested: open stock browser first, then own text browser).
- Cloud build: `scripts/build-weaveros-host-cloud.sh` (no Nix).

### Latest handoff — 2026-11-09 (WeaverOS-only boot works)

- The owner confirmed `user-weaveros-only-f1c9ee80.bin` (merge `585ef44`)
  "is now working fine": the WeaverOS-only flashed boot is solved.
- The three device fixes after launcher v2 (details in docs/boot-flash-recovery.md "Device
  fixes"):
  1. The panel is always reset, which cured the 2x stretched picture.
  2. The ADI and LCD/SPI waits are bounded.
  3. The stock AP watchdog (APB `0x40310000`) is stopped. It caused the
     freeze at ~14 s.
- Next steps, owned by other threads:
  - calls and SMS through a hosted build that uses the fpdoom LCD path;
  - RTC and the SD card ("card does not contain a supported filesystem").
- The diag overlay (5 numbers at the bottom) and the start blinks are still
  in the image. They can be removed once nothing more needs debugging.

### Latest handoff — 2026-11-09 (calls and SMS research)

- The whole radio protocol stack is inside the stock KernelImg on the AP
  (ThreadX); there is no separate modem to talk to. Calls and SMS therefore
  need the stock kernel running. The owner chose the hosted route
  (stock kernel + radio, WeaverOS as the only app). Details and the step
  plan: `docs/calls-and-sms.md`.
- New lead: the stock AT-command task (T_P_ATC) in UserImg can be used as an
  internal call/SMS API: input `0x88B3E52F(link, len, buf)`, output through
  the veneer at `0x8838BA9C`. ATC does not open call audio.
- Step 0 of that plan is the flashed hosted black screen, which the boot
  thread owns. No image was built for calls/SMS yet.

### Latest handoff — 2026-11-09 (WeaverOS-only boot)

- Owner: every hosted image now ends at "logo, then blank, backlight on",
  even `edc9189b` written with itel-flash. Agent reviews found the itel-flash
  write byte-identical to spd_dump's and no persistent state in any image, so
  the cause is unproven. The owner asked for the flashed image to work the way
  RAM mode does.
- New: the launcher UserImg v2 (`os/userimg/src/launch.c`,
  `scripts/build-weaveros-launcher.sh`, docs/boot-flash-recovery.md). The stock kernel boots, and
  on the first UI update the whole phone goes to the standalone RAM WeaverOS
  at `0x81000000`, inside the dead AP kernel area. MMU off, then a jump, the
  way FDL does it. No radio. Unicorn check: `src/re/userimg_launch_emu.py`
  (4/4 pass).
- fpdoom changes, STANDALONE only:
  - RAM window `0x80F00000..0x81B00000`;
  - `os/phone/standalone.ld`;
  - `start.s` moves `sp` with the image (no effect when loaded at the link
    address).
- itel-flash now tells the owner to pull the battery after a write. The phone
  is otherwise left running FDL2, which looks blank with the backlight on.

### Latest handoff — 2026-11-09 (itel-dump)

- New `src/dumper/`: `itel-dump`, a single read-only program (Windows .exe and
  Linux binary, built by the `itel-dump` GitHub Actions workflow) that copies
  the phone's UserImg to `user.bin`. It is `scripts/userimg-readback.sh` in one
  program: run-mode 0x82, stock FDL1/FDL2 into RAM, `READ_FLASH 0x80000004`.
  It has no write/erase code; the test asserts that. Tested against a simulated
  phone only, not yet on the device.
- Purpose: the owner can produce `user.bin` from any machine, so the flicker fix
  (ui_layer.c wrapper, docs/history.md) can get the phone build's addresses.

### Latest handoff — 2026-11-07

This section supersedes the historical notes below. Read
`docs/history.md` for the verified boot-loop diagnosis.

- The owner reported hosted image `90c850d6` boots, draws and navigates.
  Strict alignment must apply to Rust **and rebuilt core/alloc**, as well
  as C. Use `scripts/build-weaveros-host.sh` and its pinned flake toolchain.
- Image `073bd2cc` subsequently produced a black screen with WeaverOS alive.
  The stock idle path sleeps the panel; image `edc9189b` adds wake/keep-awake,
  key ownership, a preallocated tick signal and panic hand-back. The previous
  agent recorded a clean alignment verifier. The owner now confirms this
  image works; this does not establish working calls or SMS.
- This continuation fixes the emergency *+# hold: poll on periodic MMI
  updates, require both keys held for three seconds, preserve timestamps on
  repeats, and handle the millisecond counter wrapping. It does not change
  the Home/Lock-only hold-0 flashlight shortcut.
- Host regression test: `cc -Wall -Wextra -Werror
  os/userimg/tests/host_controls.c -o /mnt/data/agent-scratch/weaveros-host-controls-test`
  followed by running that executable. Passed.
- No phone writes performed in this continuation. The latest Claude log also
  contains a stock-restore request; current installed image is not independently
  read back. Owner confirms the stability image worked.
- Owner explicitly requested a GitHub push, overriding the old no-push
  preference for this task. Created private repository `https://github.com/maxmaster55/itel-weaver`
  at the owner's request; configured origin. Initial push completed at `fc68f5f`; `master` tracks `origin/master`.
  Owner now requests a push after each completed change, with the handoff
  updated alongside each commit.
- Untracked tools, local agent configuration and IDA databases remain
  untouched. `docs/history.md` contains an earlier agent's unsaved
  historical addition; preserve it without treating its old hypotheses as
  the current diagnosis.
- Design work remains in `.claude/worktrees/agent-a304aa896442e8387`, report
  `/mnt/data/agent-scratch/design/REPORT.md`; review separately after device
  takeover is confirmed. Calls/SMS/data/audio integration is not yet proven.

##### Current build / next work

- Rebuilt hosted image SHA-256:
  `b3f66d8c0d607a06ace776fe6271a59f8ed8f7885d34b4b5428c4c4d033bfd15`.
  File `/mnt/data/agent-scratch/weaveros-userimg-host/user-host-b3f66d8c.bin`.
  FP check: 75,173 instructions, 1,471 functions, zero violations/decode gaps.
  Alignment verifier passed: zero unaligned accesses through startup, six live
  frames and four key events; peak emulated stack 2,056 bytes. Log
  `align-b3f66d8c.log` in that directory.
  This new shortcut fix has not been device-tested.
- Read Claude session `c708d997-bc4b-4d2c-bd53-30ad32b05028`: Phase 2
  workers stopped at an API usage limit. SMS worktree
  `agent-a76cf6efc14c95f48` has unfinished changes in `lib.rs` / `services.rs`;
  status worktree `agent-a4e0f4ffd667936e0` has no saved changes. Reviewing
  SMS and existing calls bindings before integration; no modem success claimed.
- Phase 2 continuation: `docs/calls-and-sms.md` records recovered
  Claude work, native ABI uncertainties and the next verification steps.
  Integrated honest pending-answer state, failure-aware hangup UI and disabled
  the incorrect speaker-to-mute mapping. Three call UI tests passed and the
  Answering screen was inspected. Recovered the independent SMS text codec
  with nine passing tests; native SMS sending remains unwired.

##### Phase 2 reviewed build

- Latest built image SHA-256:
  `683cec6271e1ff95e20a7b6f0bb95fcf7e40a94182dc022123a581ca7f0bd6aa`.
  Immutable file:
  `/mnt/data/agent-scratch/weaveros-userimg-host/user-host-683cec62.bin`.
- Includes the emergency shortcut fix, call-state/UI corrections and standalone
  SMS codec. No new native SMS sender or guessed modem API was added.
- Validation: all 19 shell tests and 9 SMS codec tests pass; C shortcut test
  passes; hosted build and FP instruction check pass. Alignment emulator:
  zero unaligned accesses across initialization, six live frames and keys;
  peak stack 2,056 bytes. Logs `build-phase2.log` and `align-phase2.log` in
  the same scratch directory. These checks do not exercise physical modem
  operations or prove all paths in the image are alignment-safe.
- Not flashed/device-tested. Next feature task is the explicit ABI verification
  checklist in `calls-and-sms.md`, followed by owner device tests.
- Reviewed helpers have finished; no subagent or device loader remains active
  from this continuation. Prior unrelated untracked files are preserved.
- README now describes the current hosted workflow instead of the obsolete
  KernelImg replacement plan and untracked tooling commands.

##### Flicker report and bug fixes (2026-11-07, cloud session)

- Owner flashed the hosted image: WeaverOS runs, but the stock UI shows
  through and flickers. Analysis and the plan to stop running the stock MMI
  are in `docs/history.md`. Not fixed yet: needs the
  firmware backup to find the ungated flush paths.
- Fixed from code review (no image built, not device-tested):
  - host.c: if the tick's spare block cannot be allocated, the loop freed
    `tick_sig` while the host kept it, and `tick_cb` would then write to and
    re-post freed memory. The host now forgets `tick_sig` (animation stops)
    and the tick test runs before the `to_stock` test.
  - lib.rs: a SETUP_IND while not Idle (repeat, or call waiting) no longer
    stacks a second ring screen or overwrites the active call's state.
  - incall.rs: the call timer uses `wrapping_sub`, so it no longer freezes
    at 00:00 across the 49.7-day tick wrap.
  - services.rs: an international number with no digits decodes to empty,
    so the URI/"Private" fallback applies instead of showing "+".
- Known, not changed: the shell's sleep state (bit 2 of `wos_frame`) is not
  used by the host, so the panel never turns off; `wall()` jumps back after
  the 32-bit tick wraps.
##### Portability: firmware map (2026-11-07, cloud session)

- All stock addresses used by `host.c`/`glue.c` moved to
  `os/userimg/src/fw/it9220-ls2404-20240815.h` via `fw.h`; objects are
  byte-identical before and after (clang Thumb-2 check). New checker
  `src/re/fw_map_check.py`, run by `build-weaveros-host.sh`. Porting steps:
  `docs/device.md`. Duplicate unused address constants were removed from
  `services.rs`.

##### Stock layer-blit gate (2026-11-09, cloud session)

- Flicker fix for the stock UI showing through: new `layer_gate` hook drops
  ui_layer.c blend+flush blits while WeaverOS is live (2 BL sites,
  `0xAF5228`, `0xAF5B68`). Details and checks in docs/history.md. Not device-tested.
  The owner rebuilds with `scripts/build-weaveros-host.sh` before any flash.
- Firmware map fix: `ARMVB_FM_SetMute` / `SetVolume` pointed inside their
  functions (docs/modem.md listed trace-call sites). SetMute is now at its real entry;
  SetVolume reports unavailable because its real entry takes 2 unverified args.
- `fw_map_check.py --userimg` is now clean on the backup (hand-checked leaf
  entries are listed in the script).

##### Stock-free boot, Phase 1 and census image (2026-11-09, cloud session)

- Plan and Phase 1 findings: `docs/boot-flash-recovery.md` (owner wants the
  stock OS gone; radio start-up lives in stock apps, so the takeover point is
  the APP_Task main loop plus a signal filter). Tool: `src/re/userimg_map.py`.
- Census image `68d21f19…43e2` (Settings -> Signal census), copy and flash
  notes in the project files `weaveros-builds/`. Verifiers clean; the
  verifier's `fb.rs:152` panic is a Unicorn IT-state bug (docs/boot-flash-recovery.md). Not
  device-tested. Next: owner's census photos -> forward/handle/drop table.

- 2026-11-09: census image `68d21f19` was black on the device (backlight
  on). Cause and the two follow-up images (`dbfbe489` fix, `e505947d`
  pass-through fallback) are in docs/history.md "Device result: black screen".
  Owner flashes with `itel-flash` (src/dumper, PR #8).

#### Historical handoff (superseded)

### Handoff: state of WeaverOS on 2026-11-06 (afternoon)

Read `AGENTS.md` first (rules, build, layout). This file says where the work
stopped and what to do next.

#### Current phone state: animation UserImg written and verified

The owner explicitly asked this agent to flash the separate animation.
The first attempt timed out starting FDL2, before partition writing. The
retry succeeded and read back all 18350080 bytes, matching animation SHA
`09a5bb9deb15efb114c753f44b836837e7b3a60e8cbad3a0751956985df830e9`.
Read-back: `/mnt/data/agent-scratch/userimg-verify-20261106-165741.bin`.
Log: `/mnt/data/agent-scratch/weaveros-userimg-animation/flash.log`.
No flasher remains running. The owner was told to unplug/power on and
report stock UI + cyan band / stock without band / repeated logo.
The owner confirmed the animation appears while stock also paints, causing
flicker. This establishes physical boot and display-hook execution for the
C-only image. It does not prove the full Rust shell boots. The owner now
requests the corrected full WeaverOS test and its exact flash command;
the agent will provide the immutable 40ecc84e image command for the owner.
No full-image flash has been performed by this agent.

The full WeaverOS alignment and thread-scope fixes now build and pass the
stronger emulator. New full-shell image SHA:
`40ecc84ebef7eb99d9651369965a28308e06c0ec21d9d39b169a884b2ae0cdbf`.
Immutable copy: `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros-40ecc84e.bin`.
The owner has requested its flash command for testing; the physical result
is still pending. Do not record success until the owner reports it.
Tests: final ELF 48818 instructions, 582 functions, zero forbidden FP
instructions/decode gaps; five bounded hook checks, 309602 mock allocated
bytes, 1180-byte stack peak. With SCI returning four-byte-aligned pointers,
the old d5df image fails `Rust Os allocation is not 8-aligned`; the new one
passes. State lookup now validates RAM pointers and P_APP's thread header
before using its parameter slot. See `history.md`.
No sub-agent is still working on this investigation.

#### Most recent result: second image also reset; C-only diagnostic next

The owner flashed `d5df39cd…98d29`, with matching read-back
`/mnt/data/agent-scratch/userimg-verify-20261106-164736.bin`, and reported
the itel logo repeating again. That image is **also withdrawn**. The phone
currently holds it unless the owner has restored stock again. The previous
stock restore was confirmed working; agents have performed no phone writes.

The owner requested a separate simple animation image to prove basic boot.
`scripts/build-userimg-animation.sh` builds one from stock with no Rust,
no private heap and no thread-state slot. It preserves the stock UI and
draws a moving cyan block in a 20-pixel band at the top of the screen.
Its rate follows stock MMI updates. See `docs/history.md` for the
exact image hash and test. The full WeaverOS image is kept separate.
Animation SHA-256: `09a5bb9deb15efb114c753f44b836837e7b3a60e8cbad3a0751956985df830e9`.
The owner has explicitly requested that this agent flash this animation
test now; this is a specific override for this one UserImg test, not
standing authorization for other images or partitions. Read-back and
screen results must be recorded after the operation.

Full-image fixes now implemented and checked: native SCI allocations are
only four-byte aligned, but Rust assumed eight; CAlloc now aligns layouts
above four with a matching free shim. State access now checks the MOCOR
thread header/task ID 21 and RAM bounds before using the TCB parameter.
The emulator now supplies 4-mod-8 SCI pointers. Do not claim these changes
device verified; the next test remains the separate animation.

#### Latest update: boot-loop recovery and corrected offline candidate

Historical snapshot below: its candidate later failed as recorded above.

This section supersedes the older afternoon snapshot below.

- The owner flashed image `26361d10d8866152c2afc41406d4d82c95ef3939a12292684a1fcd657751e727`
  and reported a repeating itel logo. Its flash read-back matched exactly.
- The owner then restored `dump/backup-20261106-093440/user.bin` and confirmed
  stock boots normally. Read-back `userimg-verify-20261106-163627.bin` has
  the stock SHA-256 `efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf`.
- **Agents never execute `scripts/userimg-write.sh`. Only the owner does.**
  Earlier permission wording below is obsolete. Do not write BOOT0, BOOT1,
  KernelImg or NV, and do not use the old KernelImg-replacing PAC.
- Current review/fix: `docs/history.md`; exact heap evidence:
  `docs/history.md`. The previous `0x33333333` pool is only 100 KiB;
  a framebuffer needs 153600 bytes. Allocations now use the stock application
  pool `0x44444444`. The build also disables NEON/D16-D31 because ThreadX
  only saves D0-D15.
- Rebuilt candidate, **not yet tested on the phone**:
  `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin`, SHA-256
  `d5df39cda174db637df3515a536f2f9ed69a48db76b706eb60982d5575198d29`.
  The five bounded hook checks pass; old image fails at its first
  153600-byte allocation. Emulation is not a physical boot test.
  Final ELF register scan: 48513 instructions / 582 functions, zero
  violations or decode gaps; failed ELF is rejected with 917 violations.
  An immutable copy is `user-weaveros-d5df39cd.bin` in the same directory.
- Failed artifacts are preserved in
  `/mnt/data/agent-scratch/weaveros-userimg/failed-26361d10/`.
  Build and bounded-emulation logs are beside that directory.
- Fake battery percentage, signal strength and operator were removed from
  MocorPhone. Calls/FM bindings exist but are not device-verified; SMS/data
  are still unavailable. Do not claim those features work.
- Hold-0 is reserved for Home and Lock only, per the owner's latest request.
- Update this handoff with each new commit and each device result.

#### The owner's goal right now

The phone should boot straight into WeaverOS on its own: no cable, no stock
itel UI visible. Calls, SMS, 4G/internet and the FM radio should work. The
owner wants to test on the real phone as soon as possible.

#### What is on the phone now

- **UserImg = the pass-through image** `firmware/userimg-passthrough-v1.bin`
  (sha256 `f67bb5d9bcf96159bd9bef196313854561496faea09ea9202fc078f9c6e83f69`).
  It is the phone's own UserImg with 7 BLs redirected through a blob at
  `0x88cdb000` that jumps straight back to stock. The write was verified by
  read-back. It boots and behaves like stock. **WeaverOS is not on the phone
  yet.** BOOT0, BOOT1 and KernelImg are untouched.
- Backup / restore source: `dump/backup-20261106-093440/user.bin` (sha256
  `efb33902…cfe8cf`). A second read-back on 2026-11-06 matched it.

#### How to flash (proven)

Only the owner runs the write command. Agents may inspect and build images
or perform authorized read-only checks. Plug in holding `*`, not red.

```sh
SPD_NOSUDO=1 scripts/userimg-readback.sh          # read-only, prints MATCH
WEAVEROS_WRITE_SHA256=<sha of IMAGE> SPD_NOSUDO=1 scripts/userimg-write.sh IMAGE
# restore stock:
WEAVEROS_WRITE_SHA256=efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf \
  SPD_NOSUDO=1 scripts/userimg-write.sh dump/backup-20261106-093440/user.bin
```

- Run the script in the background first, then tell the owner to plug in
  holding `*`. A write plus read-back takes about 1 minute.
- FDL2 start sometimes drops (`LIBUSB_ERROR_IO`, the phone reboots to the
  listener). Nothing is written at that point; ask the owner to replug and
  retry.
- The battery is removable, and red also powers the phone off. Pull the
  battery if a bad image hangs.
- Recovery analysis: `docs/boot-flash-recovery.md`. The hold-`*` listener is
  in KernelImg and runs before any UserImg code, so a bad UserImg is always
  recoverable.

#### The WeaverOS-in-UserImg design (docs/history.md)

- Patch sites, blob address and kernel imports are in `docs/history.md` and
  `/mnt/data/agent-scratch/weaveros-userimg/patch-plan.json`. Regenerate the
  plan with `src/re/userimg_patch_plan.py`.
- Build images only with `src/re/userimg_image.py` (it verifies the original
  bytes). Check them with `src/re/userimg_emu_check.py` (unicorn).
- The blob entries are at `+0x00` ext_signal, `+0x10` mmi_update and `+0x20`
  lcd_gate.
- The blob is demand-paged and read-only: code and constants only. All
  writable state must live in a heap block from SCI_ALLOC_APP. Commit
  6d4274e removed the last mutable static from the shell: text::SIZE goes
  through `wp_text_size_slot` under the `ext-state` feature.
- **The open blocker is the state pointer.** The hooks need one writable
  word to find that heap block.
  - Rejected:
    - CPU system registers. Do not scan for or use them; this tripped a
      safety stop twice.
    - Stock ZI globals (no provably dead one).
    - APP_Task frame slots (none free).
  - Being tried: the P_APP thread's entry-parameter field in its kernel
    thread block. It should be read once at thread start and rewritten at
    every boot, so it can't hold a stale value after a watchdog reset. This
    needs proof (all readers of that field, plus how P_APP gets its own
    thread block).
- Stage 1 image, which should be built once the slot is proven:
  - Boots into WeaverOS: frames presented, stock flushes dropped, keys go
    to WeaverOS.
  - Panic or OOM switches to pass-through for the rest of that boot.
  - Holding `*`+`#` for 3 s shows stock.
  - An incoming call (41317/41311) switches to stock so the stock call UI
    handles it.
  - Radio, SMS, data and FM report "not in this build".
- Facts already proven:
  - Keys reach `0x8854bf04`: code 0x201 is down, 0x202 is up, and the raw
    key is at sig+16 (`*`=0x2a, `#`=0x23).
  - 41311 = CALL_START_IND.
  - Inferred-strong (enum order): 41312 ALERTING, 41313/41314
    SETUP_COMPLETE, 41315 DISCONNECTED, 41316 CALL_ERR, 41317 SETUP_IND
    (incoming), 41318 START_DTMF_CNF.

#### Background agents that were running at handoff

Their results never came back to this session. Check `git log`, `docs/`,
`src/re/` and `/mnt/data/agent-scratch/` for their output:

1. **State slot + stage 1 image.** Expected output:
   - `docs/history.md`
   - `scripts/build-weaveros-userimg.sh`
   - `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin`

   If they are missing, redo the task as described above.
2. **Radio services research** (capstone only). It finds the stock
   functions for calls, SMS, SIM, PDP/data, FM, audio, backlight, battery
   and RTC. Expected output:
   - `docs/modem.md`
   - `/mnt/data/agent-scratch/radio-re/services.json`
   - `src/re/svc_*.py`

   Use these for stage 2: a `MocorPhone` Platform that implements only
   proven entries, so WeaverOS handles calls, SMS, data and FM itself.

Do not trust any agent's image blindly. Before offering it to the owner:
- re-run `userimg_image.py check` and `diff` against the backup;
- disassemble the patch sites;
- run the unicorn checks yourself;
- look at the emulated frame PNG.

#### Next steps, in order

1. Finish stage 1 (state slot proven, image built and verified). Then flash
   it with the owner, and have them test boot into WeaverOS, the `*`+`#`
   escape, and an incoming call switching to stock.
2. Stage 2: wire the proven services from docs/modem.md into `MocorPhone`. Start
   with calls (dial, answer, hang up, events), then SMS, then data, then FM.
   Do this one flash at a time, and add an observe/log build if codes are
   uncertain.
3. Later:
   - the battery saver tick policy;
   - the backlight;
   - SIM contacts;
   - the agent link over the tailnet;
   - the glow on the Living Pixels.

   See docs/history.md.

##### Stock Cloud Phone and the itel hub (2026-11-10, cloud session)

Stock "Cloud Phone" is CloudMosa's thin client: its app list is on their
servers, so firmware can't add apps to it (Developer Mode + IMEI can).
Built `apps/itel-hub` (chat, web simplifier, notes, to-do, calculator,
converter, weather, news; stdlib, no JS) and `src/re/stock_hub_plan.py`,
which points the stock Carlcare/e-warranty browser shortcuts (URL slots
0x13/0x14) at the hub. Details: docs/history.md.

#### Other state

- Tests (2026-11-06): wp-living 4, wp-shell 18, wp-sim 17 (1 ignored), all
  pass. The RAM phone build is 217 KB.
- Recent shell fixes are in 750392b:
  - lock-screen emergency calls need the green key;
  - call state comes from `Platform::call_phase`;
  - the red key goes home;
  - an alarm keeps the lock;
  - FM fixes.
- The owner-facing RAM test checklist is `docs/history.md`.
- `firmware/weaveros.pac` is an old, never-flashed KernelImg-replacing pac.
  Do not use it.
- `https://claude.ai/artifact/TdZwWGpF3CnJ7ThAZWK71D` is a half-filled
  online doc. The owner wanted .md files instead; offer to delete it.

<a id="project-overview"></a>

## RAM-mode architecture overview (old PROJECT.md)

### Project: WeaverOS

#### Architecture
WeaverOS is a custom operating system for the itel IT9220 feature phone (Unisoc UMS9117 SoC, Cortex-A7, 64 MB RAM, 240x320 LCD).
The architecture is structured in four decoupled layers:
1. `os/living`: Framebuffer (240x320 RGB565), living cell grid (6 px pitch, 1 px seam, 40x53), palette, Terminus PSF2 bitmap text rendering (Small 6x12, Medium 8x14, Large 8x16).
2. `os/shell`: Pure hardware-agnostic UI state machine (`no_std` + `alloc`). Screen stack, navigation, transition animations, toast notifications, motion springs (`weave-core`), earcon audio synthesizer (`sound.rs`), and the `Platform` hardware abstraction trait.
3. `os/sim`: Desktop simulator (`std`). Implements `Platform` (`SimPhone`), simulates time/battery/modem/storage, renders audio to WAV, records GIF sessions, and produces PNG snapshots (`wp-sim`).
4. `os/phone`: Real phone implementation (`no_std` + `alloc` Rust staticlib `libwos_phone.a` + C runtime on fpdoom). Runs in RAM mode (loaded at 0x80100000, 3 MB limit including BSS). Implements `Platform` (`RamPhone`), ST7789 SPI LCD driver, keypad matrix & power key polling, native PMIC torch driver, SDIO microSD FatFs storage driver, and TJpgDec baseline JPEG decoder.

```
+-------------------------------------------------------------+
|                          os/shell                           |
| Screens, Prefs, Motion (weave-core), Sound Synthesis, Living |
+-------------------------------------------------------------+
                              |
                     Platform Trait ABI
                              |
               +--------------+--------------+
               |                             |
      +-----------------+           +------------------+
      |     os/sim      |           |     os/phone     |
      |    SimPhone     |           |     RamPhone     |
      | Desktop Runner  |           | C Glue + fpdoom  |
      | Subprocess I/O  |           | Native Drivers   |
      | GIF/PNG Capture |           | RAM Mode (3 MB)  |
      +-----------------+           +------------------+
```

#### Feature Inventory
Every feature from the Survey phase is assigned to a specific milestone.

| # | Feature | Description | Milestone | Source |
|---|---------|-------------|-----------|--------|
| F1 | Outgoing Voice Call | Dial digits, display matched contact, originate voice call via modem | M3 | survey / dialer.rs |
| F2 | In-Call Screen | Active call display showing call timer, number/name, in-call options | M3 | survey / docs/history.md, 11 |
| F3 | Incoming Call Screen | Ringing alert showing caller ID, allowing answer or rejection | M3 | survey / docs/history.md, 11 |
| F4 | Emergency Calling | Dialing 112/122 from lock screen or dialer bypassing lock PIN | M3 | survey / lock.rs |
| F5 | USSD Requests | Dialing *#...# codes for prepaid balance queries & services | M3 | survey / docs/modem.md |
| F6 | SMS Compose | Multi-tap text composition with 160-char counter and recipient field | M3 | survey / messages.rs |
| F7 | SMS Inbox & Threads | List incoming & sent messages by contact thread, read message detail | M3 | survey / docs/history.md, 11 |
| F8 | SMS Delivery Reports | Asynchronous network delivery confirmation for sent SMS | M3 | survey / docs/modem.md |
| F9 | SIM Contacts (ADN) | Read/write contacts stored in SIM card NVRAM, display "SIM" badge | M3 | survey / contacts.rs |
| F10 | Phone Contacts & VCF | Store contacts on device/SD, export/import .vcf vCard files | M3 | survey / viewer.rs |
| F11 | Call History | Unified call log of incoming, outgoing, and missed calls with timestamps | M3 | survey / calls.rs |
| F12 | SIM Toolkit (STK) | Interactive carrier menu driven by 3GPP TS 31.111 proactive commands | M3 | survey / stk.rs |
| F13 | Dual SIM Management | Status bar signal indicator (0-4 bars), carrier name, SIM 1/2 routing | M3 | survey / prefs.rs |
| F14 | Earcon Synthesis | Synthesizes 5 original ringtones & 5 notification cues @ 22,050 Hz | M2 | survey / sound.rs |
| F15 | Tone Preview Picker | Settings menu to browse and preview ringtones and notification sounds | M2 | survey / settings.rs |
| F16 | Keypad Clicks | Tactile audio feedback on physical keypad button presses | M2 | survey / sound.rs |
| F17 | Alarm Sound Alert | Alarm clock audio that rings at scheduled minute, repeating phrase | M2 | survey / clock.rs |
| F18 | Volume Control | Dedicated volume settings for Ring, Media, and Alarm (0 to 7) | M2 | survey / prefs.rs |
| F19 | Audio Session WAV | Simulator audio output synchronized to screen frame timeline | M2 | survey / sim/audio.rs |
| F20 | Fuel Gauge & Charging | Reads battery percentage & charge state; animates charging status | M4 | survey / platform.rs |
| F21 | Auto Battery Saver | Enters low-power mode automatically when battery <= threshold (15%) | M4 | survey / lib.rs |
| F22 | Real Clock & NITZ | Reads hardware RTC and cellular network time; formats date/time | M4 | survey / phone/lib.rs |
| F23 | Manual Clock Setting | Set date, time, 12h/24h format, and timezone offset manually | M4 | survey / settings.rs |
| F24 | Persistent Settings | Saves user preferences across reboot in human-readable text format | M4 | survey / prefs.rs |
| F25 | Keylock & PIN Security | Automatic keylock (SoftL then *) and optional 4-8 digit lock PIN | M4 | survey / lock.rs |
| F26 | Hardware Torch Driver | Toggles LED torch via native UMS9117 PMIC ADI register bits | M1 | survey / torch.c |
| F27 | Display Sleep & Wake | Screen backlight turns off after timeout (15–300s); wakes on key | M4 | survey / lib.rs |
| F28 | Music Player Screen | Dedicated music playback interface with folder/track navigation | M2 | survey / viewer.rs |
| F29 | Audio Codec Decoders | Streaming playback of WAV, MP3, AAC, FLAC, OGG, Opus, AMR | M2 | survey / sim/media.rs |
| F30 | Video Player Screen | Playback of MJPEG/AVI, 3GP, MP4 in 240x200 window @ 10 fps | M2 | survey / viewer.rs |
| F31 | FM Radio Application | Tuner interface for scanning, saving presets, and listening to FM | M2 | survey / docs/history.md |
| F32 | MicroSD Storage Driver | Native FatFs R0.16 driver supporting FAT12/16/32 and exFAT | M1 | survey / storage.c |
| F33 | File Manager Operations | Browse folders, create directory, copy, move, rename, delete files | M4 | survey / files.rs |
| F34 | Baseline JPEG Decoder | Hardware-bounded baseline JPEG decoding via TJpgDec directly to RGB565 | M1 | survey / image.c |
| F35 | Image Viewer Navigation | Image display supporting fit-to-screen, zoom in/out, and panning | M4 | survey / viewer.rs |
| F36 | Document Text Viewers | Extracted text preview for PDF, DOCX, ODT, EPUB, XLSX strings | M4 | survey / viewer.rs |
| F37 | Archive Content Listing | Read-only directory listing of ZIP and TAR archives without unpacking | M4 | survey / viewer.rs |
| F38 | Hex & Metadata Fallback | Diagnostic viewer for unknown, damaged, or binary files | M4 | survey / viewer.rs |
| F39 | Mobile Data Management | Cellular packet data toggle, data roaming toggle, APN configuration | M5 | survey / prefs.rs |
| F40 | Wi-Fi Station Mode | Scan for SSIDs, connect with WPA2 passphrase, save credentials | M5 | survey / prefs.rs |
| F41 | Bluetooth Management | Device discovery, pairing, audio headset profile, file exchange | M5 | survey / prefs.rs |
| F42 | Wi-Fi Hotspot | SoftAP configuration to tether cellular data connection over Wi-Fi | M5 | survey / prefs.rs |
| F43 | Tailscale Agent Link | Secure outbound HTTPS link to WeaverOS agent relay via Tailscale | M5 | survey / agent.rs |
| F44 | USB Mode Configuration | Switch USB controller between Charge, Storage, Keyboard, Mouse | M5 | survey / settings.rs |

#### Milestones

| # | Name | Scope | Dependencies | Status |
|---|------|-------|-------------|--------|
| M1 | Phone Native Drivers & Image Integration | Link `image.c` (TJpgDec) into `os/phone/Makefile` & `RamPhone::load_image`; verify torch PMIC driver, microSD FatFs driver, image size <= 3 MB, and host C test suites. | none | PLANNED |
| M2 | Sound System, Tone Picker & Media Playback | Earcon ringtone/message tone preview in Settings, keypad clicks, alarm audio alert, standalone Music player, Video player, FM Radio UI screen, simulator decoders, honest phone fallbacks. | none | PLANNED |
| M3 | Telephony & Messaging UI | Platform trait calling/SMS extensions; In-Call screen, Incoming Call alert, SMS Compose & Thread view, SIM vs Phone contacts, Call History, SIM Toolkit, Emergency 112/122, honest phone fallbacks. | none | PLANNED |
| M4 | Battery, Real Clock, Saved Settings & Viewers | Battery fuel gauge, auto battery saver (15 FPS, 40% brightness, no particles), real clock & NITZ formatting, manual time edit, persistent settings (/sdcard/.weaveros/prefs.txt), keylock & PIN, image zoom/pan, doc viewers, archive listing. | none | PLANNED |
| M5 | Connectivity & Peripheral Management | Settings UI for Mobile Data, APN, Wi-Fi station, Bluetooth pairing, Wi-Fi hotspot, USB mode switcher (Charge/Storage/HID Keyboard/Mouse), Tailscale agent chat screen, honest phone fallbacks. | none | PLANNED |
| M6 | Final Milestone: E2E Test Pass & Phone Checklist | Phase 1: Pass 100% of E2E test suite (Tiers 1-4). Phase 2: Adversarial coverage hardening (Tier 5). Phone test checklist ordered by risk, docs/history.md updated, final verification. | M1, M2, M3, M4, M5, E2E Track | PLANNED |

#### Parallel Track: E2E Testing Track
- **E2E Testing Track Orchestrator**: Runs in parallel with Implementation Milestones. Derives opaque-box tests from `ORIGINAL_REQUEST.md` and feature requirements across Tiers 1-4.
- Produces `TEST_INFRA.md` and publishes `TEST_READY.md`.

#### Interface Contracts

##### Telephony & Modem (`Platform` Trait)
- `dial(&mut self, number: &str) -> bool`
- `hangup(&mut self) -> bool`
- `answer(&mut self) -> bool`
- `send_dtmf(&mut self, digit: char) -> bool`
- `incoming_call(&self) -> Option<IncomingCall>`
- `send_sms(&mut self, number: &str, text: &str) -> bool`
- `call_log(&self) -> Vec<CallEntry>`
- `contacts(&self) -> Vec<Contact>`
- `save_contact(&mut self, c: &Contact) -> bool`
- `stk_menu(&mut self, slot: u8) -> Option<StkPage>`
- `stk_respond(&mut self, slot: u8, r: StkResponse) -> StkPage`

##### Sound & Media (`Platform` Trait)
- `play_sound(&mut self, sound: Sound) -> bool`
- `stop_sound(&mut self)`
- `open_media(&mut self, path: &str, video: bool) -> Result<MediaInfo, &'static str>`
- `media_state(&self) -> MediaState`
- `pause_media(&mut self, paused: bool)`
- `seek_media(&mut self, position_ms: u32) -> bool`
- `media_volume(&mut self, volume: u8)`
- `media_frame(&mut self) -> Option<Picture>`
- `close_media(&mut self)`
- `set_fm_freq(&mut self, khz: u32) -> bool`
- `fm_state(&self) -> FmState`

##### System, Power & Storage (`Platform` Trait)
- `wall(&self) -> WallTime`
- `set_wall(&mut self, w: WallTime) -> bool`
- `battery(&self) -> Battery`
- `flashlight(&self) -> Option<bool>`
- `set_flashlight(&mut self, on: bool) -> bool`
- `load_prefs(&self) -> Option<Vec<u8>>`
- `save_prefs(&mut self, data: &[u8]) -> bool`
- `apply_prefs(&mut self, p: &Prefs)`
- `list_dir(&self, path: &str) -> Vec<DirEntry>`
- `read_file(&self, path: &str) -> Option<Vec<u8>>`
- `write_file(&mut self, path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str>`
- `copy_file(&mut self, src: &str, dst: &str, overwrite: bool) -> Result<(), &'static str>`
- `remove_file(&mut self, path: &str) -> Result<(), &'static str>`
- `load_image(&mut self, path: &str) -> Result<Picture, &'static str>`

#### Code Layout
- `os/living/`: Display framebuffer, living cell grid, palette, Terminus bitmap text rendering.
- `os/shell/src/`:
  - `lib.rs`: Screen trait, Shell orchestrator, Sys state, Nav transitions, Policy (Full vs Saver).
  - `platform.rs`: Platform trait abstraction.
  - `prefs.rs`: Prefs structure, serialization, defaults, limits.
  - `sound.rs`: Synthesizer streaming 22,050 Hz PCM, ringtones, message tones, keypad clicks.
  - `motion.rs`: Spring physics wrappers.
  - `screens/`: All application screens (Home, Dialer, Calls, Messages, Contacts, Files, Viewer, Clock, Settings, STK, Agent).
- `os/sim/src/`:
  - `main.rs`: Desktop simulator runner, SimPhone Platform implementation.
  - `audio.rs`: Audio session WAV stream writer.
  - `media.rs`: Subprocess decoders (FFmpeg, Poppler, Pandoc).
  - `storage.rs`: Host filesystem abstraction rooted in `os/sim/sdcard/`.
- `os/phone/`:
  - `src/lib.rs`: RamPhone Platform implementation (`no_std` + `alloc` Rust staticlib).
  - `glue.c`: fpdoom UMS9117 hardware glue, ST7789 SPI driver, key polling, VFP init.
  - `torch.c`: Native PMIC flashlight driver via ADI registers.
  - `storage.c`, `fatfs.c`, `unicode.c`: Native SDIO microSD driver using FatFs R0.16.
  - `image.c`, `image.h`: Native TJpgDec baseline JPEG decoder.
  - `tests/`: Host C test harnesses (`test-torch.sh`, `test-image.sh`, `test-storage.sh`).
  - `Makefile`, `build.sh`: Cross-compilation scripts for `armv7-linux-androideabi`.
