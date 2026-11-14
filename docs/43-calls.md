# 43. Calls: the four routes, the one chosen, and what is proven (2026-11-13)

The owner asked: "get the calls to work, extract them from the stock kernel".
This is the study of every way to do that, with evidence from the phone's
own firmware, and the work done on the route chosen. Nothing here ran on the
phone and nothing was flashed. Addresses are for the phone's own image pair
(`dump/backup-20261106-093440/user.bin`, `dump/hello-20261106-092734/kernel.bin`).

## Short answer

- The radio software cannot be lifted out of the stock kernel (route D), and
  it cannot run beside Linux in a useful way on 64 MB (route C). Both are
  explained below with numbers.
- Calls in WeaverOS come from **keeping the stock kernel and driving its call
  app** (route A, the hosted build of docs/27 to docs/39). That path was
  audited against the stock code, five real faults were fixed, and the whole
  path from a key press to the modem request now runs on the PC against the
  real stock code: 26 + 18 checks pass.
- Linux and calls on one phone is a **dual boot** (route B): a launcher
  option keeps the stock phone for a boot when one key is pressed.
- **No call has been made.** The radio, the earpiece and microphone path and
  the ringtone can only be proven on the phone. The owner's test list is at
  the end.

| Route | What it is | Effort | Risk | Verdict |
|---|---|---|---|---|
| A | Hosted WeaverOS calls the stock call app | done offline; one phone session | medium: the hosted build itself has not yet run cleanly on the phone | **chosen** |
| B | One image, a key picks stock or Linux at power-on | done offline (opt-in build) | low: the default build is byte-identical | **chosen, with A** |
| C | Stock kernel and Linux at the same time (TrustZone or HYP split) | months, phone in the loop | high; Linux would get about 8 MB | not now; first step done |
| D | Stock protocol stack as a Linux program behind an API shim | not finite | certain failure on timing and memory | rejected |

## What the stock call app is (evidence)

All of this was read from the UserImg and then **run** under Unicorn
(`src/re/calls_emu.py`: the stock code itself, kernel imports answered with 0).

- The call app is `ccapp.c` in the UserImg. Its context is at `0x81CEC214`:
  call count at +4, index of the current call at +5 (`0xFF` = none), 0x370
  bytes per call, the call's state at +0x4B4, its SIM at +0x2D0, its call id
  at +0x2D5.
- Call state values (written at `0x880E42AE`, `0x880E3D7A`/`0x880E3FD0`,
  `0x880E31BC`, `0x880E2250`): **0 none, 2 outgoing, 3 active, 4 incoming,
  5 held, 6 waiting**. The getter `0x880E24BA` is a leaf that only reads.
- Signals, from the dispatcher `MMICC_HandlePsMsg` `0x880E467C`:

  | Signal | Handler | Stock state after it (emulated) |
  |---|---|---|
  | `0xA15F` CALL_START_IND | `0x880E4226` | 2 outgoing |
  | `0xA160` ALERTING_IND | `0x880E4128` | 2 |
  | `0xA161` SETUP_COMPLETE_IND (we answered) | `0x880E3F4E` | 3 active |
  | `0xA162` SETUP_COMPLETE_CNF (they answered) | `0x880E3B5A` | 3 active |
  | `0xA163` DISCONNECTED_IND | `0x880E4838` | 0, at once |
  | `0xA164` CALL_ERR_IND | `0x880E490A` | 0 |
  | `0xA165` SETUP_IND (incoming) | `0x880E4952` → `CC_CallSetupInd` `0x880E7274` | 4 incoming |

  These are the ids WeaverOS already used (41311 to 41317); they were
  "inferred from enum order" until now.
- `SETUP_IND` rings only when `call_form` (u32 at +0x80) is 1 or 2
  (`0x880E728A`); when `call_type` (+0x78) is 2 stock releases the call itself
  with cause 0x58 (`0x880E46A6`).
- `MMIAPICC_MakeCall` `0x880E1D24`
  `(dual_sys, number, len, 0, 0, sim_type, 0, 0)`. Every stock dialer passes
  `dual_sys = 2, sim_type = 4` (for example `0x88561F12`, `0x88563142`):
  "stock picks the SIM" (`0x880E7680`). `sim_type` 0 or 1 forces that slot.
  It **returns 0 when the call went to the modem and 1 when it opened an
  error window instead**. On the way it sets `s_dial_method`
  (`0x81C24310`) to 1 and calls the kernel originate `0x8174C635`.
- `FilterMsgFromATCmdCall` `0x880E446A`: a `CALL_START_IND` that arrives with
  `s_dial_method == 0` is treated as an AT-command call and the call app
  ignores it. So a call started below the call app (the kernel import, or
  the AT route of docs/29) gets no audio path and no call state. Dialling
  through `MMIAPICC_MakeCall` is the only route that gives a complete call.
- `MMIAPIPHONE` "SIM is OK" `0x883892A4(sim)`: status 0, initialised
  (`0x81C24468[sim] == 2`) and not in flight mode. The dial path uses it
  (`0x880E09E8`) and shows "SIM not ready" otherwise.
- `MMICC_AnswerCall` `0x880E6190`: returns 1 and sends the kernel connect
  `0x8174CE43(sim, call_id, 0)` when the state is 4; returns 0 with no call.
- `MMIAPICC_HangUpCall` `0x880E5506(cause)` → `0x880E184A`: returns 0 and
  sends the kernel release `0x8174CE89(sim, call_id, cause, 0)`; returns 1
  with no call. Stock uses cause 16 (end) and 17 (reject), `0x880A819C`.
- DTMF: `0x880E4FAC(dual_sys, key, single)`: kernel start
  `0x8174D1A3(sim, key, call_id)`, and with `single = 1` the stop
  `0x8174D231(sim, call_id)` right after. `dual_sys = 2` means "the call's
  SIM". Stock's DTMF-string sender `0x880E5A1C` calls it as `(2, ch, 1)`.
- Loudspeaker: `0x8804B978(0, device)`, device 0 earpiece, 2 loudspeaker,
  0x11 Bluetooth. The in-call H-Free softkey is `0x880A6BF0(on)`, which calls
  `(0, 2)` or `(0, 0)`. It needs the call's audio handle
  (`0x81E3AD58 + 0x14`), which the emulation cannot create, so this one is
  read from the code only.
- In-call audio is opened by the call app itself on the connect signals
  (docs/29), which the hosted build forwards. Nothing in WeaverOS touches
  the codec.

## Route A: the hosted build (chosen)

The stock kernel boots and stays. WeaverOS runs inside the stock UI task and
is the only thing on screen; the stock call app runs unseen underneath and
owns the call (docs/31). WeaverOS presses its buttons.

### Faults found in the audit, all fixed

1. **Dial forced SIM slot 1** (`MakeCall(0, …, sim_type 0, …)`). With the
   SIM in slot 2 stock would have opened "SIM not ready" where nobody sees
   it. Now: the slot stock itself calls usable (`FW_PHONE_SIM_OK`), and with
   no usable SIM the stock dialer's own arguments (2, 4), which is what an
   emergency call needs. The status bar, the operator name and SMS sending
   follow the same slot.
2. **Return values were ignored.** `MakeCall` was declared `void` and a
   dial always showed "Dialing". Read and emulated: 0 means sent. A refused
   dial now says "Could not call. Check the SIM and the signal." Answer and
   hang-up results are used too.
3. **Nothing checked stock's own call state.** One missed or misnumbered
   signal left the call screen stuck or blind. Now `sync_call` (lib.rs)
   compares WeaverOS's phase with stock's call table four times a second
   (`call_state.rs`, pure and unit-tested): an incoming call rings even if
   its signal never arrived, a connect or an ended call is noticed, a call
   WeaverOS believes in is dropped after 4 s of "no call" in stock.
4. **`SETUP_IND` was shown without stock's own test** (`call_form`): WeaverOS
   could ring for a call stock would not answer. It now applies the same
   test.
5. **DTMF and the loudspeaker were stubs** ("not available in this build").
   They now call the stock functions above. Without DTMF no voice menu
   (balance, bank, voicemail) works.
6. A number longer than stock's 40 digits was cut and the wrong number
   dialled; it is refused now.

Not changed: mute (`MMICC_EnableMute`), call volume, SMS send and receive
(docs/31), the SIM PIN screen (SIM 1 only).

### What is proven on the PC

| Check | What runs | Result |
|---|---|---|
| `src/re/calls_emu.py` | the stock call app alone: every signal, answer, hang-up, reject, DTMF, three dial cases, the SIM test | 26 pass |
| `src/re/userimg_calls_emu.py IMAGE` | **the built image**: keys go into the patched stock hook, the Rust shell handles them, the real stock call app runs, the kernel's modem requests are recorded | 18 pass |
| `cargo test --test call_state` (os/userimg) | the reconcile rules, SIM choice, `SETUP_IND` test | 8 pass |
| `src/re/fw_map_check.py --userimg …` | every new address is a function entry in the phone's image | 0 problems |
| `userimg_align_check.py --own-lcd --no-mem-hook`, `usbdbg_emu.py`, `test_itel_debug` | the rest of the hosted build is unchanged | pass |

The end-to-end run shows, with the real code on both sides of the hook:

- incoming call → green key → kernel connect (SIM 1, call 1);
- digit 5 in the call → kernel DTMF start ('5', call 1), then stop;
- right soft key → kernel release, cause 16; on a ringing call, cause 17;
- an incoming call whose signal WeaverOS never got still rings and is
  answered, and its connect is noticed;
- ten digits and the green key → kernel originate on SIM 1 with the number
  in BCD, `s_dial_method` 1; then outgoing, active, released;
- without a usable SIM nothing is sent, and the next dial with a SIM works.

### What only the phone can show

- That the hosted build runs at all for more than a few minutes. Its last
  images crashed on 2026-11-11; the likely cause (the USB clock gate,
  docs/38) was fixed on 2026-11-13 and is in this branch, untested.
- Sound in both directions, the earpiece and loudspeaker routes, the ring.
  Stock rings by itself; WeaverOS's own ringtone is still off until Settings
  > Hardware test > Sound has been tried (docs/39).
- Whether stock's unseen call windows disturb the screen (stock wakes the
  panel for an incoming call; host.c re-initialises it and counts `W`).
- The network: registration, a real call set-up, SMS.

## Route B: dual boot by key (chosen, on by default since 2026-11-14)

Linux has no radio (docs/41). The stock phone has. The launcher that starts
Linux (`os/userimg/src/launch.c`) can now keep the stock phone for one boot:

```sh
scripts/build-linux.sh                       # STOCK_KEY=0x30 (the 0 key) is the default
STOCK_KEY=none scripts/build-linux.sh        # Linux always, no stock window
OUT=<dir with linux-ram.bin> LAUNCHER_ONLY=1 scripts/build-linux.sh   # relink the launcher only
```

Built 2026-11-14 from the flashed Linux image 5bdc8bd2 (same `linux-ram.bin`,
byte-compared inside both images): `/mnt/data/agent-scratch/linux-dualboot/user-linux-8f7d0e5f.bin`
(sha256 8f7d0e5f…). `userimg_dualboot_emu.py` 8/8, `userimg_launch_emu.py`
all pass (the emulator now answers `SCI_GET_TICK`, which keyed launchers
call). Not flashed.

- The hand-off waits until the kernel has run 8 s
  (`WOS_STOCK_KEY_WINDOW_MS`).
- A press of that key before then (the stock keypad signal, the path the
  hosted build already reads its keys from) marks the boot: the launcher
  does nothing more and the stock phone, with calls and SMS, carries on.
- No key: Linux starts as today, a few seconds later.
- Without the define the code is not compiled: the launcher's machine code
  is byte-identical to before (632 bytes compared).

`src/re/userimg_dualboot_emu.py` builds both launchers and checks eight
cases (window, key, other key, key release, same code from another task).

Not known until tried on the phone: whether a key **held** while the phone
powers on produces a key-down signal. Pressing it once or twice while the
boot logo shows does not depend on that.

Next step for B, after A has run on the phone: put the Linux payload (3.0 MB)
into the hosted image (4.3 MB of the partition is free) and start it from
WeaverOS's Power page with the same hand-off. Then the phone boots into
WeaverOS with calls, and Linux is one menu entry away; a restart returns.

## Route C: stock kernel and Linux together

### What makes it thinkable

- **The processor never leaves the Secure state.** `src/re/secure_state_scan.py`
  finds no SCR access, no MVBAR write, no NSACR write, no CPS to Monitor
  mode and no Thumb SMC in BOOT0, BOOT1, the TF loader or the kernel (the
  only ARM-encoded "smc" bit patterns sit inside Thumb code and decode as
  ordinary branches). The `hyp` and `tos` partitions in the backup are
  empty, and `TF_LOAD` is the TF-card updater, not ARM trusted firmware.
  SCR.NS can only be set by an SCR write, so the stock kernel runs in Secure
  SVC. From there our code can install a monitor, and from Monitor mode
  enter HYP.
- The interrupt controller is a GIC-400 (GICD `0x12001000`, GICC
  `0x12002000`, docs/40), whose hypervisor blocks would be at `0x12004000`
  and `0x12006000`. Stock never writes GICD_IGROUPR (no literal
  `0x12001080`), so every interrupt is Group 0.
- Stock never uses the A7's generic timer (docs/40), so Linux could have it.

Two designs follow:

1. **TrustZone split.** Stock stays in the Secure world, untouched. Linux
   runs in the Normal world with its interrupts moved to Group 1. A monitor
   switches: a stock thread of the lowest priority (created from the hosted
   blob) "yields" to Linux; any Group 0 interrupt (stock's tick, the DSP
   mailbox) brings stock back. This is the published SafeG / dual-OS design.
2. **HYP split.** A small hypervisor, or KVM, with stock as a guest. KVM
   needs the generic timer and the GIC's virtual interface, both present.

### What stops it

- **Memory.** Stock's own layout (`mem_prod.c`, set at `0x810105A4`) fills
  the 64 MB:

  | Range | Size | Use | Evidence |
  |---|---|---|---|
  | `0x80000000..0x80E66000` | 14.4 MB | below the AP kernel: boot stack, and three regions the kernel hands out by getter (`0x80020000` + 0xD4000, `0x80120000` + 3 MB, `0x80468000` + 4.6 MB); users not identified, sizes fit the DSP images | getters at `0x810105E0..0x810105FA` |
  | `0x80E66000..0x81B00000` | 12.6 MB | kernel code, run in place | `0xC9A000` at `0x810105A6` |
  | `0x81B00000..0x81C20000` | 1.1 MB | page pool: the UserImg is demand-paged from flash through it | docs/40 |
  | `0x81C20000..0x8276D000` | 11.3 MB | kernel data and bss | `0xB4D000` at `0x810105B4` |
  | `0x8276D000..0x83715800` | 15.7 MB | heaps: system 1.9 MB, base 0.1 MB, **app 11.5 MB**, block pools 2.2 MB | `0xFA8800`, `0xD79D90`, `0xB7B590`; docs/19 |
  | `0x83715800..0x84000000` | 9.1 MB | not in the AP's heap table; the top 128 KB is zeroed at boot; user unknown | scatter table |

  Linux today takes `0x81000000..0x82600000`, which is the stock kernel's
  own code and data: it works only because stock is dead by then. With
  stock alive the one region that can be borrowed is part of the app heap
  (the launcher already takes 3 MB from it). How much is free while the
  stock UI idles has never been measured; 6 to 8 MB is the hope. Linux 6.12
  with the WeaverOS interface in 8 MB is at the edge of what boots at all.
- **Peripheral access from the Normal world** (design 1) depends on the
  chip's bus protection, which no stage ever programs. If the reset state
  denies Normal-world access to RAM or to the LCD and keypad blocks, design
  1 is dead; this cannot be read from the firmware.
- **Interrupt masking.** Stock mostly masks IRQ only (17 `cpsid i` against
  8 `cpsid if` in Thumb). Group 0 must therefore keep arriving as IRQ while
  stock runs and as FIQ only while Linux runs: the monitor has to rewrite
  GICC_CTLR on every switch. Possible, delicate.
- **Shared devices.** Stock keeps the LCD, keypad, audio and USB drivers
  running. Linux would need the hosted build's gates (docs/24) just to own
  the screen.
- **No debugger.** A wrong step is a silent hang; the only channels are the
  screen and the USB link, which is itself not proven on the phone.

Effort: months of work with the phone on the desk, and a real chance that
step 2 or 3 below ends it. And the result is a Linux squeezed into 8 MB next
to a stock system that still decides when Linux may run. Route B gives the
same two systems with all the RAM each, at the price of a restart.

### Staged plan, if the owner wants it anyway

1. **Done offline:** the Secure-state evidence (`secure_state_scan.py`) and
   the memory table above.
2. **Read-only, on the phone, with the hosted build:**
   `itel-debug peek 0x81c903dc` (free bytes of the app heap) at idle, during
   a call and with the stock browser open; `itel-debug peek 0x83715800 0x100`
   and a few addresses up to `0x83FE0000` twice, a minute apart, to see
   whether the top 9 MB is in use. If less than about 8 MB can be found in
   total, stop here.
3. **One probe build** (no Linux): from the hosted blob enter Monitor mode
   and return; then set one unused interrupt to Group 1 and read it back
   (in the Secure state the bit sticks); then switch to the Normal world,
   read RAM, the LCDC id and the keypad status, and come back. Each result
   is one line in the debug log. A hang here answers the bus-protection
   question.
4. A monitor with a yield call and Group 0 hand-back; Linux with the
   generic timer and a memory node inside the borrowed heap block.
5. A call channel: a shared ring, the hosted blob runs the stock call
   functions for Linux (the same functions as route A).

## Route D: the stack as a Linux program

The idea: load the stock protocol stack into a Linux process and give it the
operating-system calls it expects, as Wine does for Windows programs.

- There is no "stack" to load. The kernel image is one statically linked
  12.6 MB Thumb-2 program without symbols or relocations: about 51,600
  functions, 1,171 C files named in its assert strings of which 504 are
  under `PS/` (182 WCDMA, 88 NAS, 74 WCDMA layer 1, 65 LTE), and about
  65,000 words that are absolute pointers into itself. The stack, ThreadX,
  the drivers and the DSP glue call each other directly. No boundary exists
  at which a shim could be placed without first identifying thousands of
  functions.
- So "extracting" means running the **whole** kernel image as a guest
  program at its own addresses, trapping every privileged instruction and
  every device access. That is route C built in software, with the same
  memory wall (the image still needs its 50 MB and the DSPs still share
  physical RAM with it) and a new one: layer-1 control talks to the DSPs on
  the radio's clock (4.6 ms GSM frames, 1 ms LTE subframes). A Linux process
  woken by signals cannot hold that timing; calls would drop or never
  register.
- The call app and the phone app that power the SIM and the radio on are in
  the UserImg (docs/29), a second 13 MB image with about 2,000 imports from
  the kernel. It would have to come along.

Rejected. Every part that could work is already in route C, and route C's
honest result is "use route B".

## Recommendation

1. Phone-test the hosted "calls" image of this branch with the list below.
   This is the only step between the owner and a call from WeaverOS.
2. Use the keyed Linux image when both systems are wanted on one phone.
3. After 1 passes, merge the two (Linux started from WeaverOS's Power
   page).
4. Do step 2 of the route C plan during the same phone session (two `peek`
   commands). It costs a minute and settles whether C is worth more thought.

## Owner test: calls from WeaverOS (hosted image)

Build (PC, nothing is written): `scripts/build-weaveros-host.sh`. It prints
the image path and its sha256. Before offering it, run the checks in
"What is proven on the PC". Writing it to the phone is the owner's step
(`scripts/userimg-write.sh`, docs/18); restoring stock is the same command
with the backup file.

Have a second phone at hand, and the USB cable in the PC with
`itel-debug log -f` running if the link works (docs/38). If it does not,
photos of the screen with the top-left strip readable are enough.

Keys in WeaverOS: green dials and answers; the **right soft key** ends or
rejects; the left soft key mutes; OK switches the loudspeaker; digits send
tones during a call.

1. **Start.** Power on, wait for WeaverOS (about 15 s). The status bar
   shows the operator and signal bars within a minute.
   Send back: operator shown or not; the strip line.
2. **Stays up.** Leave it 5 minutes, press a few keys, plug the cable in
   and pull it out twice.
   Send back: any restart or freeze, and what was on screen.
3. **Call out.** At home type `+201029914996`, press green.
   Expect: the call screen "Calling", then the other phone rings, then
   "Active" with a running time when it is answered.
   Log lines: `WeaverOS: Dialing …`, `Call start indication`,
   `Call alerting indication`, `Call connected indication`.
   Send back: which of these appeared; whether each side hears the other.
4. **In the call.** Press OK (loudspeaker on, then off), the left soft key
   (mute on: the other side hears nothing; off again), then `1` `2` `3`
   (the other side hears three tones).
   Send back: what each did, and the words WeaverOS showed.
5. **Hang up.** Right soft key.
   Expect: the call ends on both phones; log `Hangup requested`, then
   `Call disconnected indication`.
6. **Call in.** Call the phone from the second phone.
   Expect: WeaverOS shows the caller's number and the phone rings (stock's
   ring). Green answers; talk; right soft key ends.
   Log: `incoming call from …`, `Answer requested`,
   `Call connected indication`. A line with `(from stock's call state)`
   means a signal was missed and the safety net caught it: send it.
7. **Reject and miss.** Call in again and press the right soft key (the
   caller hears busy). Call in once more and let the caller hang up (the
   ringing screen goes away by itself).
8. **Refused dial.** Type `12345678901234567890123456789012345678901`
   (41 digits), green: WeaverOS says "Could not call." and stays in the
   dialler.
9. **SMS.** Send a short message to `+201029914996`; send one back.
   Expect "Message sent." and the incoming text in Messages (docs/31).
10. **Route C numbers** (only if `itel-debug` works):
    `itel-debug peek 0x81c903dc` at home, and again during the call of
    step 3. Send both values.

If WeaverOS shows "Calling" for 4 s and then "ended" without the other phone
ringing, stock refused or dropped the call: send the log from the dial on.
If the phone restarts during a call, send the last screen and log lines; the
stock phone is one restore away.

## Owner test: the keyed Linux image (route B)

Build with the line above (the key is on by default), check with
`userimg_launch_emu.py` and `linux_loader_emu.py` as in docs/40.

1. Power on, press nothing: the stock logo stays about 8 s longer than
   before, then Linux and the WeaverOS interface start.
2. Power off. Power on and press `0` three or four times while the logo
   shows: the stock phone starts and stays. Make a call with it.
3. Power off, power on holding `0` down the whole time. Send back which
   system started: it tells whether a held key counts.

## Incoming calls: confirming to the network (Linux + mocord, 2026-11-15)

**Symptom** (2026-11-14 22:31:47, `/sdcard/callwatch.log` and
`/tmp/mocord.log`): an incoming call rings on the phone (`+SIND: 5,1`,
`^DSCI: 1,1,4,...`, `+CRING: VOICE`, `+CLIP`, `+CLCC` state 4), but the
caller hears no ringback, and about 7 s later the network clears it
(`^DSCI: 1,1,6,...,16`, `+SPERRLOG ... 16`, `^CEND: 1,,29,16`); the
operator then sends a missed-call SMS. Outgoing calls were fine.

**What stock does on an incoming call** (kernel MN = `mncall_module.c`,
user = `user.bin`):

1. CC hands the network's SETUP to MN; MN's handler `0x80FC901A` puts the
   call in **state 4** (entry `+16` in the 7 x 304-byte call table at
   `*(0x81C3A9A8 + 4*sim)`, written by `0x80FC542A`; `+33` = call id), sends
   request 4217 (`0x8160C514`) itself, and posts `APP_MN_SETUP_IND` (event
   0x806 = signal 0xA165, `0x80FD44C6`). It then sets the flags
   `ctx[3113] = ctx[3115] = 1` (`0x80FC65A8(0,1,1,id)`) and at once posts
   `APP_MN_ALERTING_IND` with **type 1** (`0x80FD42EE(sim, 1, id, 0)`,
   event 0x801 = 0xA160): "alert the user now". MN does not send ALERTING
   to the network on its own.
2. Stock's call app answers that signal: ccapp's ALERTING_IND handler
   `0x880E4128`, for type 1 and the call it holds from SETUP_IND, calls
   **`MNCALL_IndicateAlert` `0x8174CC94(sim, call_id)`** at `0x880E41FC`
   and only then opens the incoming-call window (`0x880E2178`). That is the
   only network request ccapp makes for an incoming call before the user
   answers (every veneer call from `0x880D....0x880E....` into
   `mncall_api.c` was listed; the other requests are dial, connect,
   release, DTMF, hold, codec).
3. `0x8174CC94` posts request **8195** to MN (152-byte signal, call id at
   `+8`, `0x80FB950C`); MN's handler `0x80FCC810` (dispatcher `0x80FC02A6`,
   8195 - 3303 = 4892) sends the MNCC alert request 2074 (`0x8160C5AA(4)`)
   when the call is in state 4, and CC sends **ALERTING**. The network then
   plays ringback to the caller and starts its no-answer timer instead of
   clearing the call.

**Why it was missing under Linux:** mocord parks T_P_APP, so step 2 never
runs. The ATC (the only other subscriber) also calls `0x8174CC94`, but only
in some modes: its SETUP_IND case (`0x88B434AC`, dispatcher table at
`0x88B42B04`, index = signal - 0xA138) alerts only when `*(0x81E664FC +
0x16C)` is set or `0x814F9844()` (byte `*(0x81C3B370) + 120`) is non-zero;
on this phone both are 0 (read 2026-11-15). Its ALERTING_IND case
(`0x88B43616` -> `0x886ADC60`, `0x886B00E4`) alerts only after more checks
of its own call table (`0x81E5DA2C`), and `0x886ADC60` alone covers the
call-waiting case. The caller hearing silence says none of them fired.
No AT command was found that turns this on: the one setter of `+120`,
`0x814F8F6E`, has no direct caller in either image and no user veneer; the
writer of the ATC byte `+0x16C` was not traced (`+SPAUTO`,
`+SPCALLSETTING`, `+SPMTCALLINFO` exist, but were not shown to control
it). Doing what ccapp does is simpler and does not depend on ATC modes.

**Fix (mocord):**

- `0x8174CC94` is now a raw mocord hook (`mn_alert`, `src/re/mocord_prep.py`)
  that builds the same 8195 request and logs
  `incoming call: alert request sim S call N from stock`, so the log shows
  whether stock ever alerts by itself.
- The serve thread (every ~20 ms) looks at both SIMs' MN call tables; a call
  in state 4 that has not been alerted for about 100 ms gets the request
  (`... from mocord`). An entry leaving state 4 resets it, so each call is
  alerted once; call waiting (a second call in state 4) is covered too.
- By hand: `!call:0x8174CC94:0:CALLID` (call id = `^DSCI` index - 1).

Nothing changes in wtui: the ring, `ATA` (the ATC's answer path enables the
codec through `0x817574B0`, `0x886AF3A4`) and `ATH` stay as they were.

**Owner test:** call the phone from +201029914996 and let it ring for
20 s or more without answering. Expected: ringback on the calling phone, the
call stays up until the network's no-answer timeout or until you hang up,
and `/tmp/mocord.log` has an `incoming call: alert request` line. Then call
again and answer on the phone: voice both ways.

## Open risks

- The hosted build has not yet run cleanly on the phone; calls cannot work
  before it does.
- Stock's call windows exist unseen. If one of them waits for a key (a
  dual-SIM chooser, a "call ended" note), stock still times it out itself;
  no such wait was found on the paths emulated, but not every branch of
  `MMIAPICC_MakeCall` was walked.
- The loudspeaker switch is read from the code, not run.
- Call waiting and holding (stock states 5 and 6) are left to stock:
  WeaverOS shows one call.
- The emulation answers every kernel call with 0. A kernel service that
  fails on the phone (for example the originate when the radio is not
  registered) takes stock's error branch; WeaverOS then sees "no call" and
  ends the call screen after 4 s.
- Firmware addresses are for this phone's build only (`fw_map_check.py`
  refuses another).
