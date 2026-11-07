# WeaverOS: missing features

As of 2026-11-06. Sound design and simulator audio are now implemented;
see `docs/07-sound-design.md`.

Latest device status (2026-11-07): hosted image `90c850d6` boots, draws and
navigates on the phone after rebuilding Rust and its standard library with
strict alignment. The owner also confirms the subsequent `edc9189b` screen ownership/panel-wake
build works. Calls and SMS still need integration and device validation. See `docs/18-handoff.md` and `docs/22-hosted-reboot-findings.md`.
The tables below are historical RAM-mode status; they do not establish working
hosted calls, SMS, data or audio.

The WeaverOS shell runs on the itel IT9220 from RAM at about 29 fps, but
only as a UI. It has no modem, sound, storage or battery gauge yet.
Nothing is flashed: unplugging brings back the stock phone.

Most missing items wait on one piece of work, the **MOCOR integration**:
running the shell on top of the stock kernel (KernelImg), which already
drives the modem, audio, FM, SD card, SIM and charger. See
`docs/05-mocor-interface.md`.

## Where it stands

| Area | On the phone (RAM mode) | In the simulator |
| --- | --- | --- |
| Boot animation, home clock, launcher, screen transitions | Works | Works |
| Settings (every option), lock screen, PIN, sleep | Works; settings lost on unplug | Works |
| Keys: arrows, softkeys, digits, green, long press, repeat | Works; red key untested | Works |
| Text size (small, medium, large) | Works | Works |
| Contacts, dialer, call history, messages | Screens only | Fake data |
| SIM services (STK) | Says there is no SIM link | Fake carrier menu |
| Reader, files | Built-in text files; other decoders unavailable | Text/HTML/calendar, images, PDF/document text, vCards, archive listings and media playback; see `08-files-and-media.md` |
| Agent | Screen only | Screen only |
| Ringtone/message preview, keypad tones, alarm sound | Explains audio is unavailable | Shared synthesis; session and individual WAV exports |

## Phone basics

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

## Connectivity

| Feature | Missing part | Notes |
| --- | --- | --- |
| Mobile internet | Data connection (APN) through the modem | Needs MOCOR |
| Wi-Fi | Scan, connect, saved networks | The chip is driven by stock WCN firmware |
| Bluetooth | Pairing, audio, file transfer | Same chip as Wi-Fi |
| Hotspot | Share mobile data | Setting exists only |
| Agent link | HTTPS to the WeaverOS relay on the tailnet via Tailscale Funnel | Agent screen shows a placeholder answer |
| Full Tailscale node | WireGuard on the phone | Deferred: too heavy for now |

## Media

| Feature | Missing part | Notes |
| --- | --- | --- |
| Sounds | Phone audio output and real incoming-call/message triggers | Five ringtones and five notification tones, preview picker, keypad and alarm audio done in simulator |
| Music player | Library by folder, artist and album; playlists; shuffle and repeat; equaliser; resume; sleep timer; lock-screen controls | Asked for by the user |
| Video player | Play common feature-phone formats (MJPEG/AVI, 3GP); seek, resume, brightness and volume while playing | Asked for by the user |
| FM radio | Scan, save stations, favourites, record, speaker or headphones (the headphone cable is the antenna) | Asked for by the user; needs the FM chip via MOCOR |
| Camera | Photo and video capture, gallery | Later, by the user's choice |
| Opening file types | Phone storage/decoders; full document layout, archive extraction, encrypted formats | Common formats and info/hex fallback implemented in simulator; see `08-files-and-media.md` |
| Voice recorder | Record and play memos | Not asked for; common on stock phones |

## System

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

## Polish and checks

- **Glow on the real screen.** The additive glow around embers and icons shows in the simulator but is too faint on the phone's LCD. It needs tuning on the device.
- **Stock settings comparison.** Pull the menu text from the stock UserImg backup and add any setting WeaverOS still lacks.
- **Red key.** Now polled through `keypad_read_pb()`; still needs checking on the phone.
- **Loading the image.** Loading it into RAM failed twice with `LIBUSB_ERROR_IO` and worked with `SPDARGS="--verbose 1"`. The cause is still unknown.
- **Contacts list at Large text.** The selection bar looked misplaced in one simulator snapshot, probably caught mid-transition. Check it on the phone.

## Order of work

1. Sounds: simulator done; phone output waits on MOCOR audio.
2. Stock settings comparison.
3. Music player, video player, FM radio and file viewers: UI and decoders in the simulator.
4. MOCOR integration: name the kernel veneers, find the UI entry point, then build calls, SMS, SIM contacts, STK, battery, clock, storage and audio on top of it.
5. Connect the media apps to real audio and FM.
6. Agent relay over the tailnet.
7. USB file transfer and HID.
8. Apps runtime, self-update, booting from flash.
