# Phone test checklist (RAM mode)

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

## Before you start

- [ ] Tools are built (`AGENTS.md`, "From a fresh clone"). The script stops
      with `missing ...` if `tools/bin/spd_dump`, `tools/bin/libc_server`,
      `work/loaders/fdl1.bin` or `os/ramtest/work/pinmap.bin` is missing.
- [ ] No stray `spd_dump` is running (`pgrep spd_dump` prints nothing). A
      leftover one grabs the phone when you plug it in.
- [ ] For `SPD_NOSUDO=1`: the udev rule from `scripts/setup-flasher.sh` is
      installed. It is lost on reboot.
- [ ] The phone battery has some charge.
- [ ] A microSD card is in the phone. The phone reads FAT12, FAT16, FAT32
      and exFAT (*storage.c*, *docs/09-native-storage.md*). NTFS and other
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

## Build and start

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

## 1. Boot and display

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

## 2. Keys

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

## 3. Navigation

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

## 4. Settings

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

## 5. Text size

- [ ] Settings > Display > Text size (row 3). Left/Right cycle `Small`,
      `Medium`, `Large`.
- [ ] With `Large`: list titles, the Settings rows, toasts and Reader text
      are bigger. The status bar and the softkey labels stay small.
- [ ] Open Reader from the grid (`7`), open `the-cell-keeper.txt`. Text
      wraps to the screen, no letters cut off at the right edge. Down
      scrolls a line, OK or Right a page, Left a page back.
- [ ] Set it back to `Small`.

## 6. Lock and PIN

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

## 7. Clock and alarm (optional)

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

## 8. Files on the microSD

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

## 9. Image viewer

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

## 10. Flashlight (drives hardware; do it last)

Hold `0` on **Home** or the **lock screen** only (*lib.rs* `check_hold`,
*torch.c*, *docs/10-torch.md*). This sets one PMIC register bit, the same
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

## Known not to work in RAM mode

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

## Calls and SMS (not RAM mode)

RAM mode has no modem. Calls and SMS are tested with the **hosted image**
(stock kernel kept, WeaverOS on top), which has to be written to the phone
by the owner. The step-by-step list, with the log lines to send back, is in
`docs/43-calls.md` ("Owner test: calls from WeaverOS"). The dual-boot Linux
image has its own short list there ("Owner test: the keyed Linux image").
