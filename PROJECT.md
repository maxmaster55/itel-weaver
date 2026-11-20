# Project: WeaverOS

## Architecture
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

## Feature Inventory
Every feature from the Survey phase is assigned to a specific milestone.

| # | Feature | Description | Milestone | Source |
|---|---------|-------------|-----------|--------|
| F1 | Outgoing Voice Call | Dial digits, display matched contact, originate voice call via modem | M3 | survey / dialer.rs |
| F2 | In-Call Screen | Active call display showing call timer, number/name, in-call options | M3 | survey / docs/06, 11 |
| F3 | Incoming Call Screen | Ringing alert showing caller ID, allowing answer or rejection | M3 | survey / docs/06, 11 |
| F4 | Emergency Calling | Dialing 112/122 from lock screen or dialer bypassing lock PIN | M3 | survey / lock.rs |
| F5 | USSD Requests | Dialing *#...# codes for prepaid balance queries & services | M3 | survey / docs/11 |
| F6 | SMS Compose | Multi-tap text composition with 160-char counter and recipient field | M3 | survey / messages.rs |
| F7 | SMS Inbox & Threads | List incoming & sent messages by contact thread, read message detail | M3 | survey / docs/06, 11 |
| F8 | SMS Delivery Reports | Asynchronous network delivery confirmation for sent SMS | M3 | survey / docs/11 |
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
| F31 | FM Radio Application | Tuner interface for scanning, saving presets, and listening to FM | M2 | survey / docs/06 |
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

## Milestones

| # | Name | Scope | Dependencies | Status |
|---|------|-------|-------------|--------|
| M1 | Phone Native Drivers & Image Integration | Link `image.c` (TJpgDec) into `os/phone/Makefile` & `RamPhone::load_image`; verify torch PMIC driver, microSD FatFs driver, image size <= 3 MB, and host C test suites. | none | PLANNED |
| M2 | Sound System, Tone Picker & Media Playback | Earcon ringtone/message tone preview in Settings, keypad clicks, alarm audio alert, standalone Music player, Video player, FM Radio UI screen, simulator decoders, honest phone fallbacks. | none | PLANNED |
| M3 | Telephony & Messaging UI | Platform trait calling/SMS extensions; In-Call screen, Incoming Call alert, SMS Compose & Thread view, SIM vs Phone contacts, Call History, SIM Toolkit, Emergency 112/122, honest phone fallbacks. | none | PLANNED |
| M4 | Battery, Real Clock, Saved Settings & Viewers | Battery fuel gauge, auto battery saver (15 FPS, 40% brightness, no particles), real clock & NITZ formatting, manual time edit, persistent settings (/sdcard/.weaveros/prefs.txt), keylock & PIN, image zoom/pan, doc viewers, archive listing. | none | PLANNED |
| M5 | Connectivity & Peripheral Management | Settings UI for Mobile Data, APN, Wi-Fi station, Bluetooth pairing, Wi-Fi hotspot, USB mode switcher (Charge/Storage/HID Keyboard/Mouse), Tailscale agent chat screen, honest phone fallbacks. | none | PLANNED |
| M6 | Final Milestone: E2E Test Pass & Phone Checklist | Phase 1: Pass 100% of E2E test suite (Tiers 1-4). Phase 2: Adversarial coverage hardening (Tier 5). Phone test checklist ordered by risk, docs/06 updated, final verification. | M1, M2, M3, M4, M5, E2E Track | PLANNED |

## Parallel Track: E2E Testing Track
- **E2E Testing Track Orchestrator**: Runs in parallel with Implementation Milestones. Derives opaque-box tests from `ORIGINAL_REQUEST.md` and feature requirements across Tiers 1-4.
- Produces `TEST_INFRA.md` and publishes `TEST_READY.md`.

## Interface Contracts

### Telephony & Modem (`Platform` Trait)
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

### Sound & Media (`Platform` Trait)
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

### System, Power & Storage (`Platform` Trait)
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

## Code Layout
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
