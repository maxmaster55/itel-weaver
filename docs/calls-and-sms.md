# Calls, SMS and SIM data

Call routes, in-call features, call speech, SMS and the SIM phonebook.

## Contents

- [Calls: the four routes, the one chosen, and what is proven (2026-11-13)](#43-calls)
- [Calls like a real phone: in-call controls, call waiting, emergency, voicemail](#65-calls-in-call)
- [Speech in calls: the phone says its message (2026-11-14)](#59-call-speech)
- [SIM SMS and phonebook under mocord](#56-sim-sms-phonebook)
- [Calls and SMS in WeaverOS (2026-11-09)](#29-calls-and-sms)
- [Hosted WeaverOS with calls and SMS (2026-11-09)](#31-hosted-calls-sms)
- [Phase 2 continuation: calls and texts](#23-phase2-continuation)

<a id="43-calls"></a>

## Calls: the four routes, the one chosen, and what is proven (2026-11-13)

The owner asked: "get the calls to work, extract them from the stock kernel".
This is the study of every way to do that, with evidence from the phone's
own firmware, and the work done on the route chosen. Nothing here ran on the
phone and nothing was flashed. Addresses are for the phone's own image pair
(`dump/backup-20261106-093440/user.bin`, `dump/hello-20261106-092734/kernel.bin`).

### Short answer

- The radio software cannot be lifted out of the stock kernel (route D), and
  it cannot run beside Linux in a useful way on 64 MB (route C). Both are
  explained below with numbers.
- Calls in WeaverOS come from **keeping the stock kernel and driving its call
  app** (route A, the hosted build of docs/boot-flash-recovery.md to docs/history.md). That path was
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

### What the stock call app is (evidence)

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
  the AT route of docs/calls-and-sms.md) gets no audio path and no call state. Dialling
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
  (docs/calls-and-sms.md), which the hosted build forwards. Nothing in WeaverOS touches
  the codec.

### Route A: the hosted build (chosen)

The stock kernel boots and stays. WeaverOS runs inside the stock UI task and
is the only thing on screen; the stock call app runs unseen underneath and
owns the call (docs/calls-and-sms.md). WeaverOS presses its buttons.

#### Faults found in the audit, all fixed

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
(docs/calls-and-sms.md), the SIM PIN screen (SIM 1 only).

#### What is proven on the PC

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

#### What only the phone can show

- That the hosted build runs at all for more than a few minutes. Its last
  images crashed on 2026-11-11; the likely cause (the USB clock gate,
  docs/boot-flash-recovery.md) was fixed on 2026-11-13 and is in this branch, untested.
- Sound in both directions, the earpiece and loudspeaker routes, the ring.
  Stock rings by itself; WeaverOS's own ringtone is still off until Settings
  > Hardware test > Sound has been tried (docs/history.md).
- Whether stock's unseen call windows disturb the screen (stock wakes the
  panel for an incoming call; host.c re-initialises it and counts `W`).
- The network: registration, a real call set-up, SMS.

### Route B: dual boot by key (chosen, on by default since 2026-11-14)

Linux has no radio (docs/linux.md). The stock phone has. The launcher that starts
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

### Route C: stock kernel and Linux together

#### What makes it thinkable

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
  `0x12002000`, docs/linux.md), whose hypervisor blocks would be at `0x12004000`
  and `0x12006000`. Stock never writes GICD_IGROUPR (no literal
  `0x12001080`), so every interrupt is Group 0.
- Stock never uses the A7's generic timer (docs/linux.md), so Linux could have it.

Two designs follow:

1. **TrustZone split.** Stock stays in the Secure world, untouched. Linux
   runs in the Normal world with its interrupts moved to Group 1. A monitor
   switches: a stock thread of the lowest priority (created from the hosted
   blob) "yields" to Linux; any Group 0 interrupt (stock's tick, the DSP
   mailbox) brings stock back. This is the published SafeG / dual-OS design.
2. **HYP split.** A small hypervisor, or KVM, with stock as a guest. KVM
   needs the generic timer and the GIC's virtual interface, both present.

#### What stops it

- **Memory.** Stock's own layout (`mem_prod.c`, set at `0x810105A4`) fills
  the 64 MB:

  | Range | Size | Use | Evidence |
  |---|---|---|---|
  | `0x80000000..0x80E66000` | 14.4 MB | below the AP kernel: boot stack, and three regions the kernel hands out by getter (`0x80020000` + 0xD4000, `0x80120000` + 3 MB, `0x80468000` + 4.6 MB); users not identified, sizes fit the DSP images | getters at `0x810105E0..0x810105FA` |
  | `0x80E66000..0x81B00000` | 12.6 MB | kernel code, run in place | `0xC9A000` at `0x810105A6` |
  | `0x81B00000..0x81C20000` | 1.1 MB | page pool: the UserImg is demand-paged from flash through it | docs/linux.md |
  | `0x81C20000..0x8276D000` | 11.3 MB | kernel data and bss | `0xB4D000` at `0x810105B4` |
  | `0x8276D000..0x83715800` | 15.7 MB | heaps: system 1.9 MB, base 0.1 MB, **app 11.5 MB**, block pools 2.2 MB | `0xFA8800`, `0xD79D90`, `0xB7B590`; docs/history.md |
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
  running. Linux would need the hosted build's gates (docs/history.md) just to own
  the screen.
- **No debugger.** A wrong step is a silent hang; the only channels are the
  screen and the USB link, which is itself not proven on the phone.

Effort: months of work with the phone on the desk, and a real chance that
step 2 or 3 below ends it. And the result is a Linux squeezed into 8 MB next
to a stock system that still decides when Linux may run. Route B gives the
same two systems with all the RAM each, at the price of a restart.

#### Staged plan, if the owner wants it anyway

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

### Route D: the stack as a Linux program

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
  the UserImg (docs/calls-and-sms.md), a second 13 MB image with about 2,000 imports from
  the kernel. It would have to come along.

Rejected. Every part that could work is already in route C, and route C's
honest result is "use route B".

### Recommendation

1. Phone-test the hosted "calls" image of this branch with the list below.
   This is the only step between the owner and a call from WeaverOS.
2. Use the keyed Linux image when both systems are wanted on one phone.
3. After 1 passes, merge the two (Linux started from WeaverOS's Power
   page).
4. Do step 2 of the route C plan during the same phone session (two `peek`
   commands). It costs a minute and settles whether C is worth more thought.

### Owner test: calls from WeaverOS (hosted image)

Build (PC, nothing is written): `scripts/build-weaveros-host.sh`. It prints
the image path and its sha256. Before offering it, run the checks in
"What is proven on the PC". Writing it to the phone is the owner's step
(`scripts/userimg-write.sh`, docs/handoff.md); restoring stock is the same command
with the backup file.

Have a second phone at hand, and the USB cable in the PC with
`itel-debug log -f` running if the link works (docs/boot-flash-recovery.md). If it does not,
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
   Expect "Message sent." and the incoming text in Messages (docs/calls-and-sms.md).
10. **Route C numbers** (only if `itel-debug` works):
    `itel-debug peek 0x81c903dc` at home, and again during the call of
    step 3. Send both values.

If WeaverOS shows "Calling" for 4 s and then "ended" without the other phone
ringing, stock refused or dropped the call: send the log from the dial on.
If the phone restarts during a call, send the last screen and log lines; the
stock phone is one restore away.

### Owner test: the keyed Linux image (route B)

Build with the line above (the key is on by default), check with
`userimg_launch_emu.py` and `linux_loader_emu.py` as in docs/linux.md.

1. Power on, press nothing: the stock logo stays about 8 s longer than
   before, then Linux and the WeaverOS interface start.
2. Power off. Power on and press `0` three or four times while the logo
   shows: the stock phone starts and stays. Make a call with it.
3. Power off, power on holding `0` down the whole time. Send back which
   system started: it tells whether a held key counts.

### Incoming calls: confirming to the network (Linux + mocord, 2026-11-15)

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

### Open risks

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

<a id="65-calls-in-call"></a>

## Calls like a real phone: in-call controls, call waiting, emergency, voicemail

Status (2026-11-15): built and checked on the PC (wtui `--host --fake`,
screenshots, unit tests, a wasm app calling every new import). **Not run on
the phone yet**: the owner put the modem on hold (no state-changing AT
commands, no calls, no OTA) while this was written. The AT behaviour below
marked [phone] was seen on the phone before that hold, outside a call;
everything about routing *during* a call is from the stock code and still
has to be confirmed with one test call.

Code: `os/linux/tui/src/incall.rs` (all controls), `apps/call.rs` (call
screen), `apps/callset.rs` (emergency dialler, Settings > Calls pages),
`devapi/callctl.rs` (wasm imports), `devsvc.rs` (`/call/...` routes),
SDK `weaver_phone::incall`, MCP tool `call_control`.

### The AT commands this modem has

The stock ATC table (user image) lists `+SSAM +SSAP +SADM +SPEAKER +CMUT
+CLVL +VGR +VGT +CRSL +SPAUDVOLTYPE +ECHO +CCWA +CHLD +CCFC +CLIR +CLCK
+CSVM`. Answers on the phone [phone]:

| command | answer | notes |
| --- | --- | --- |
| `AT+SSAM=?` / `?` | `(0-128)` / `1` after boot | set 0 and 2 read back; **a bare `1` does not take** (reads back the old value), `AT+SSAM=01` does — the same parser quirk as `AT+CMGD=1` vs `01` (docs/modem.md). **`AT+SSAM=3` was followed by a phone reset** (cause not proven: another agent may have restarted it; uptime was 0 min afterwards). wtui never sends values above 2. |
| `AT+SPEAKER=?` / `?` | `(0-1),(0-1)` / `0,0` | `=1,1` answers OK and still reads `0,0`: not used |
| `AT+CMUT=?` / `?` | `(0-1)` / `0` | `=1` outside a call reads back 0 (expected: uplink mute of the call) |
| `AT+CLVL=?` / `?` | `(0-7)` / `0` after boot | `=4` reads back 4 |
| `AT+VGR=?` / `?` | `(1-9)` / `4` | not used |
| `AT+CCWA=?` / `?` | `(0-1)` / `1` | `AT+CCWA=1,2,1` (query) gave `+CME ERROR: 65536014` outside a call |
| `AT+CHLD=?` | `(0-4,6,7,8,11-17,21-27,71-77)` | 27.007 0/1/2/3/1x/2x |
| `AT+CSVM?` | `+CME ERROR: 0` | no voicemail number on the SIM; `AT+CPBS="VM"` is refused (21) |
| `AT+CLIR?` | `0,0` | Settings > Calls > Caller ID already sends `AT+CLIR=n` |
| `AT+CCFC=?` | `(0-5)` | |

What `AT+SSAM` means [stock code]: the audio device mode of the stock
audio service, `AUDIO_SetDevMode` = kernel `0x816CD59A` (veneer in the user
image `0x880DA298`) -> `AUDIO_SetDevModeAppType 0x816CD508`, which prints
`AUDIO_SetDevModeAppType new modeAppType:%d, mode:%d` (mocord shows it as a
`stock:` line). The user image's engineering test at `0x88560460` maps its
own choice 0/1/2 to modes 1/0/2 for speaker/receiver/earphone, and the FM
code sets mode 1 for the loudspeaker: **0 = handhold (earpiece),
1 = handfree (loudspeaker), 2 = earphone**. The ATC applies its stored mode
(`[cfg+0x68]`) at call set-up only on the Bluetooth branch (mode 6,
`0x886A7306`, `0x886AF384`, `0x886B0B34`); outside a call `AT+SSAM=0/2`
printed no `AUDIO_SetDevModeAppType` line, so whether `AT+SSAM` switches
the route **live during a call** is the open question. The default after
boot reads 1 (handfree): calls so far may already have used the
loudspeaker path.

### What wtui does

| feature | how |
| --- | --- |
| loudspeaker | right soft key in a call: `AT+SSAM=01` / `AT+SSAM=0`; state read back with `AT+SSAM?` when a call connects; earpiece again when the last call ends |
| mute | left soft key: `AT+CMUT=01` / `AT+CMUT=0` (the `01` form for the parser quirk); chip "Muted" |
| volume | Up/Down in a call: `AT+CLVL=0..7`, kept in `<data>/calls.conf` (`vol=`), sent again at every connect; gauge for 1.5 s |
| contact name | caller's initial big on its colour, name, number; call log, missed-call alert, second-call card; numbers match in +20 / 0020 / 0 forms (`contacts::norm`, tests) |
| call waiting | Settings > Calls > Call waiting (`AT+CCWA=1,n,1`, existed). A second call shows as a card with a buzz; OK answers it and holds this one (`CHLD=2`), right key ends this one and answers (`CHLD=1`), left key turns it away (`CHLD=0`). Green in a call: menu Hold/Resume, Swap, Merge (`CHLD=3`), End the held call, End one of a conference (`CHLD=1x`). Red with two calls ends the active one only. Every call is logged on its own. |
| reject with SMS | ringing: right key "Message" silences and opens the 4 quick replies; picking one sends it (`AT+CMGS`) and rejects. Edit them in Settings > Calls > Quick replies |
| emergency | lock screen: "Emergency" pill, left soft key or green opens a dialler that only calls 112, 122, 123, 180 (and 911, 999), also with the PIN lock on. It dials `ATD112;` like any number; whether this modem places it without a SIM is not checked (no test call to emergency numbers, ever) |
| voicemail | hold 1 in the dialler; the number is set in Settings > Calls > Voicemail (the SIM has none, `AT+CSVM?` errors) |
| speed dial | hold 2-9 in the dialler; Settings > Calls > Speed dial (OK: pick a contact, #: type a number, left: clear) |
| forwarding | Settings > Calls > Call forwarding: always / busy / no answer / unreachable, read with `AT+CCFC=r,2`, set `AT+CCFC=r,3,"num",129/145`, off `AT+CCFC=r,4` |
| barring | Settings > Calls > Call barring: AO / OI / AI / IR, read `AT+CLCK="AO",2`, set with the operator's barring password |
| caller ID | existed (`AT+CLIR`) |

### For apps and agents

- wasm: `dev_call_ctl(op,arg)`, `dev_call_ctl_i32`, `dev_call_at`,
  `dev_call_at_str`, `dev_quickreply_str/_set` (perm `calls`),
  `dev_contact_lookup` (perm `contacts`); SDK `weaver_phone::incall`.
- devlink: `GET /call` now has `speaker`, `muted`, `volume` and each call's
  contact `name`; `POST /call/speaker|mute` `{on}`, `/call/volume`
  `{value}|{step}`, `/call/hold`, `/call/merge`, `/call/end`
  `{which: active|held}|{idx}`, `/call/reject` `{reply}`; `/call/answer`
  takes a waiting call (holds the other). Scope: Settings > Developer >
  Agent: calls & SMS.
- MCP: `call_control` (action speaker, mute, volume, hold, merge, end,
  reject), next to `call_state`, `call_dial`, `call_answer`, `call_hangup`.

### To check on the phone (one call to the test number)

1. Install the wtui from this branch; call +201029914996.
2. When it connects: `grep AUDIO_SetDevMode /tmp/mocord.log` shows the mode
   the call uses. Press the right soft key: a new `AUDIO_SetDevModeAppType
   ... mode:1` line means `AT+SSAM` switches live; the owner hears the
   difference. If no line appears, the fallback is to call
   `AUDIO_SetDevMode` (veneer `0x880DA298`, kernel `0x816CD59A`) from mocord
   through an AT extension — mocord is another agent's area.
3. Left key (mute): the far end should hear nothing; `AT+CMUT?` reads 1.
4. Up/Down: `AT+CLVL?` follows; loudness changes in the earpiece.
5. Have the owner call in while a call is up (call waiting), then Answer,
   Swap, Merge, End.
6. Afterwards `AT+CLVL?` stays at the kept volume, `AT+SSAM?` 0.

<a id="59-call-speech"></a>

## Speech in calls: the phone says its message (2026-11-14)

The owner wants the phone to call them when an agent finishes a task and
**say** the message. `POST /notify` on wtui's devlink (or
`scripts/phone-notify.sh "text"`) now does that: the phone dials the owner,
1 s after the answer it says the text twice (1.2 s apart), then hangs up.

### How stock plays audio to the far end

Stock's user image has an audio codec plug-in **UPLINK_CODEC**
(`uplink_codec_adp.c`, user `0x88688F30..0x886899C4`, registered by
`0x8868982E` from the audio init `0x88B72FBE`, handle stored at
`0x81C23DC4`). Its only stock user is a loopback test (`0x88426E7E`):
DOWNLINK_CODEC → device PCMDEV (`0x81C23E0C`) → UPLINK_CODEC, i.e. the
codec reads PCM from a device and sends it up the call. Under the codec
(its Play `0x886896B4`) sits a small layer-1 interface in the kernel image
(`layer1_audio.c`), which is all we need:

| Kernel | What |
|---|---|
| `0x80FC338E(mode, cb, a, b)` | start: stores `cb` in the L1 audio context `0x81C277A8 + 0x58`, mode at `+0x24`; sends DSP audio command 11 `(a, b, mode)` through the L1 task (signal `0x3DC`), or directly (`0x81556EFC`) when `*(0x81C277AC) == 1`. The codec passes `(0, cb, 0, 1)`; `a`/`b` come from its `SET_UPLINKIFTONET` ext-op (bytes at `0x81C39089`/`0x81C39088`, defaults 0 and 1) |
| DSP response 17 → `0x81180470` → `0x80FC37D0` | every 20 ms the DSP asks for an uplink frame: stock calls `cb()`. `cb` returns 0 after it wrote a frame, nonzero when it had none (mode 3 then writes a 32-byte "no data" frame; mode 0 writes nothing) |
| `0x80FC369E(buf, n)` | write `n` ≤ 320 samples: `0x8147CB4C` copies them into a 3-slot ring (`0x500` bytes each) at DSP shared block B `+0x54B4`, index at `+0x1DA2` |
| `0x80FC36BC()` | stop: clears `cb`, sends the stop command |

The UPLINK_CODEC's own frame callback (`0x886890C0`) hands 160 samples
(`0xA0`, 20 ms at 8 kHz) per call. `DSP_CODEC` has the same path as
`EXT_START_UPLOAD_DATA` / `WRITE_VOICE_DATA` / `EXT_STOP_UPLOAD_DATA`
(user `0x8841E5C0..0x8841E6C8`), which also switches the codec on first
(`0x80FC1C12(1)`, DSP cmd 0); during a call it is already on.

**Mix or replace:** not decoded. The mixing (if any) is inside the GSM DSP
(command 11). With the codec's defaults `a = 0, b = 1` the owner's side
hears the speech (see the tests); whether the microphone is mixed in is
not known.

### What runs where

- **mocord** (`os/linux/rootfs/src/mocord.c`): live command
  `!say:FILE[:REPEAT[:GAPMS[:A:B]]]` on the AT socket (port 4750) loads raw
  8 kHz mono S16LE (or a WAV with such data), builds REPEAT copies with
  GAPMS of silence between, and calls the start function with its own
  frame callback (`say_frame`: 160 samples per DSP request through
  `0x80FC369E`). When the data runs out the serve thread calls the stop
  function. `!say:stop`, `!say:status` (samples played, frames, idle
  requests). Only during a call.
- **wsay** (`os/linux/rootfs/src/wsay.c`, `scripts/build-wsay.sh`): eSpeak NG
  1.52 compiled in statically (1.0 MB), English data (0.9 MB) in
  `/sdcard/.weaveros/tts/espeak-ng-data`; voice en-us, 150 wpm; output
  resampled 22050 → 8000 Hz (windowed sinc, 3.4 kHz cut-off), peak at
  -3 dBFS. `wsay -o /tmp/say.pcm TEXT` prints the length in ms. A 4 s
  sentence takes 1.3 s on the phone. Installed as
  `/sdcard/.weaveros/mocord/wsay`.
- **wtui**: `speech.rs` renders the text while the phone rings
  (`CallScreen::notify`), and `call.rs` plays it 1 s after the answer
  (`!say:/tmp/say.pcm:2:1200`), hangs up 1.5 s after it ends, and sends
  `!say:stop` when the call ends early. Without speech (wsay missing or
  failed) it keeps the old 15 s hang-up.
- **PC fallback:** devlink `PUT /say` (raw 8 kHz S16LE) stores a rendering
  for the next `/notify` (used if under 5 minutes old).
  `PC_TTS=1 scripts/phone-notify.sh "text"` renders with espeak-ng on the
  PC and `scripts/wav-to-8k.py`.

### Tests on the phone (2026-11-14, owner's number, alert before each)

| # | What | Result |
|---|---|---|
| 1 | `ATD` + `!say:/tmp/say.pcm:2:1000` (PC-rendered 4.9 s sentence) | connected after 10 s, voice flag `0x81C277B8 = 1`; 537 frames delivered in ~11.5 s (one per ~21 ms, 0 underruns), stop, `ATH`, normal clearing, no assert |
| 2 | `/notify` | lost: mocord died to `dsp assert 0x1c20` (memory pressure while a second 5 MB wtui started from `/tmp`), the call was never placed |
| 3 | `/notify` | not answered (0 s in calls.txt) |
| 4 | `/notify` with wsay on the phone | answered; `speech: !say:/tmp/say.pcm:2:1200 -> playing 101950 samples (12743 ms)`, 638 frames, wtui hung up 15 s after the answer, no assert |

The logs show the frames reaching the DSP's uplink ring at the call's
frame rate. **Whether the owner heard the speech has to be confirmed by the
owner** (the agent cannot hear the far end).

### Install

```
scripts/build-mocord.sh            # mocord with !say  (stop phoned before copying mocord!)
scripts/build-wsay.sh              # -> /mnt/data/agent-scratch/wsay/{wsay,tts/}
```
Copy `wsay` to `/sdcard/.weaveros/mocord/` and `tts/` to `/sdcard/.weaveros/`.
Copying over a running mocord truncates it on the FAT card and the PMIC
watchdog then reboots the phone: `phoned stop` first.

### Open

- What `a`/`b` of DSP command 11 mean (mix with the microphone, gain).
- Arabic or other voices: add `<lang>_dict` and the `lang/` file to the card.

<a id="56-sim-sms-phonebook"></a>

## SIM SMS and phonebook under mocord

### Problem

Under phoned, calls and GPRS worked but `AT+CSCA?` gave `+CMS ERROR: 313`,
`AT+CPMS?` gave 310, `AT+CPBR` gave `+CME ERROR: 65536014` (SIM busy) and
`AT+CPBF=?` gave `+CPBF: 0,0`.

### Cause

Stock's MNSIM layer reads the SIM files that SMS and the phonebook need (EF SMS,
SMSP, ADN, FDN, MSISDN ...) in a state machine of its own. Messages of type
0x1009 (4105) carry a step number to the MNSIM task (`0x80FB47F8(dual, step)`);
each answer posts the next step; the last one is `0x8101808E`. The chain is
started by `0x8101CFEE(dual)` (posts step 19 for a 2G SIM, 166/399 for a USIM and
sets the status byte to 1). Stock's MMI calls it at boot. mocord does not run the
MMI, and phoned's power-on replay (`sim_and_radio_on`, `attach`) only covers MNC
(SIM power, PIN, registration), so the chain never started:

- `P = word at 0x81C3B3AC` (MNSIM per-SIM state): byte `P+40357` stayed 0 (1 =
  running, 2 = done). `g_phonebook_adn_ptr` (`P+0x1B8` of the list entry) stayed NULL.
- the PB capacity words (`0x82C3BB00+...`) stayed 0, so `0x81044E64` (read entry)
  returned 0x400002 (index out of range) and the ATC mapped it to "SIM busy".
- the SMS state (`0x81C3B3D0 -> +0x354, +0xA2C`) stayed 0, so mnsms never sent
  EV_MN_APP_SMS_READY_IND (event 0xA00, sender `0x811CF208`, called from the
  SIM-info handler `0x81029234`, reached through veneer `0x80FC193C` from the
  mnsms dispatcher `0x80FC17BC`, signal 0xD6A). The ATC gates every SMS command on
  that indication.

### Fix

One call after registration: `!call:0x8101CFEE:0`, then wait until byte
`P+40357` is 2 (about 2 s). It only reads the SIM. The chain itself ends in
`0x8101808E`, mnsms then reads the SIM SMS records and SMSP and sends the ready
indication to the ATC on its own; no hand-made signal is needed (checked on a
clean restart). phoned does this in `sim_files` (`os/linux/modem/phoned`), right
after "ready: <operator>" and before the data attach.

### Proof (phone, read-only queries)

```
AT+CPMS?   +CPMS: "SM",0,30,"SM",0,30,"SM",0,30
AT+CSCA?   +CSCA: "2B3230313035393936353030",145   (hex of "+20105996500")
AT+CPBS?   +CPBS: "SM",53,250
AT+CPBR=?  +CPBR: (1-250),20,18
AT+CPBR=2,4 returns entries 2..4
AT+CPBF=?  +CPBF: 10,18
AT+CMGL=4  OK (SIM holds no messages)
```

phoned log: `sim files read (SMS, phonebook ready)` 2 s after registration, then
`data up`. Without the call the same queries fail as described above.

### Notes

- `AT+CPBR=1` still answers 65536014: entry 1 is empty, the ATC reports that
  as "SIM busy". Entries 2..4 read fine.
- `AT+CMGL="ALL"` in text mode gave `+CMS ERROR: 302` on the empty SIM; the PDU
  form (`AT+CMGL=4`) is OK. Not investigated further.
- Sending SMS (`AT+CMGS`) was not tried (owner tests that).
- Found with the decompiled corpus in agent-scratch/fulldec/modules
  (`mnsim_module.c`, `mnsms_module.c`, `mnphone_event.c`); the ATC trace module
  (m88) only shows AT lines, not the SIM chain.

<a id="29-calls-and-sms"></a>

## Calls and SMS in WeaverOS (2026-11-09)

Static research only. Nothing was run on the phone and nothing was flashed.
Addresses are for the phone's own UserImg (sha256 `efb33902...e8cf`) unless
marked as the stock PAC build. Names in *italics* are guesses from arguments
and call context, not recovered symbols.

### Where the radio software lives

The strings in the stock PAC KernelImg (`EXEC_KERNEL_IMAGE.bin`, 12.7 MB)
show that the **whole protocol stack is inside the AP kernel**, on the same
Cortex-A7 that WeaverOS uses, under ThreadX:

| Source tree in the kernel | What it is |
| --- | --- |
| `PS/stack/las/rrc`, `las/l2` | LTE RRC and layer 2 |
| `PS/stack/was/wrrc`, `wrcc`, `wl2`, `wpdcp` | WCDMA RRC, layer 2, PDCP |
| `PS/stack/gas/rr`, `gas/sndcp` | GSM RR and SNDCP |
| `PS/stack/nas/emm`, `nas/mm`, `nas/sm`, `nas/rabm` | NAS: registration, sessions |
| `PS/stack/mn/mnm`, `mn/mn_al` | MN: calls, SMS (`mnm_sms_storage_*.c`) |
| `PS/stack/ims/*` | IMS (VoLTE) |
| `PS/layer1/glayer1`, `layer1/wlayer1` | Layer 1 control |
| `PS/sdi/osa/threadx` | The OS adaptation the stack is written against |

The GSM DSP and LTE DSP images (`GSMDSPCODE`, `LTEDSPCODE`) only do signal
processing for layer 1. The only SIPC/smsg channel in the kernel serves FM
(`fm_sipc_thread`) and the Wi-Fi/BT core. There is **no separate modem core
with an AT or IPC channel** that another OS could talk to.

Consequences:

- The WeaverOS-only image (docs/boot-flash-recovery.md, PR #10) stops the kernel, so it stops
  the radio software. It can never make calls or send SMS.
- Porting the radio into WeaverOS, or onto Linux (docs/linux.md), would mean
  rewriting a certified 2G/3G/4G stack and the DSP protocol. That is not a
  practical project.
- **Calls and SMS need the stock kernel running**, with WeaverOS as the
  phone's only app on top: the hosted design of docs/boot-flash-recovery.md.

### The stock AT-command handler is in UserImg

UserImg (the partition we already rebuild) links the stock AT-command
interpreter: task `T_P_ATC`, queue `Q_P_ATC`, `atc_gsm.c`,
`atc_gsm_sms.c`, `atc_featurephone.c`, with the standard 3GPP 27.007/27.005
strings (`ATD`, `+CLCC`, `+CMGS`, `+CMTI`, `+CMT:`, `+CPIN`, `+COPS`,
`+CSQ`, `+CREG`, `RING`). The kernel's MN SMS callbacks route events to
`P_ATC` as well as to the MMI. If WeaverOS can feed ATC command lines and
read its replies inside the phone, it gets a documented call/SMS interface
instead of hundreds of undocumented stock structures. See "ATC mapping"
below.

### Radio bring-up, SIM, audio and SMS receive (UserImg)

The radio state machine is UserImg code (`mmiphone.c`), not the kernel. The
SIM, PS and PIN logic hang off one handler,
`MMIPHONE_HandlePsMsg(app, id, sig)` at `0x88387908`, reached through the
phone app struct `0x81CEE328` (docs/boot-flash-recovery.md routing table). The safe design is to
keep this handler receiving its signals and not call raw kernel imports.

#### Power-on chain

- `APP_RegisterPsService` (`0x88A5F8D0`) calls kernel `0x8110DFAD`
  (veneer `0x88B4A8D4`) nine times, e.g. `(7,0,0x72,0)`, `(8,0,0x44,0)`,
  `(0xA,0,0x18,0)`: *SCI_RegisterMsg*, routing PS signal ranges to the MMI
  queue. Without it the MMI task gets no radio signals.
- SIM power-on: `0x883896F0(1, flag)` loops over both SIMs calling kernel
  `0x8150868B(dual_sys, flag)` (veneer `0x8838BC04`, *MNPHONE_PowerOnSimEx*).
- SIM power-on confirm `0xA129` (handler `0x8838A05A`, present at +0x10,
  dual_sys at +0x14) → `HandlePowerOnSimCnf` (`0x88384C8E`).
- `BootPowerOnPs` (`0x88385750`) runs `InitTestMode` (`0x88385920`, RAT and
  PS mode, ~15 kernel calls), then `PowerOnPs` (`0x88384AC6`), whose only
  kernel call is `0x8150B3EF(dual_sys)` (veneer `0x8838BCCC`,
  *MNPHONE_PowerOnPsEx*).

#### Signals handled by `0x88387908`

| Id | Handler | Meaning, payload |
| --- | --- | --- |
| `0xA10D` | `0x88386DCE` | SIM PIN required; dual_sys at +0x18 |
| `0xA10E` | `0x883864FC` | SIM ready; dual_sys at +0x10; calls BootPowerOnPs |
| `0xA10F` | `0x88385EE2` | SIM not ready |
| `0xA111` | `0x88386B2E` | PIN operation result |
| `0xA117` | `0x8838A0D6` | clears ps_ready; dual_sys at +0x10 |
| `0xA127` | `0x88387E36` | PS powered on (`SetIsPsReady(+0x10, 1)`) |
| `0xA128` | `0x88384F98` | PS powered off |
| `0xA129` | `0x8838A05A` | SIM power-on confirm |
| `0xA101` | `0x883875CC` | Network status; plmn_status at +0x10, dual_sys at +0x2C |
| `0xA114` | `0x883851C8` | Signal strength (rxlev, RAT) |
| `0xA137` | `0x88387D96` | Operator name ready (`MNSIM_GetOperatorNameEx`) |

#### SIM PIN

All PIN operations use kernel `0x8150900F` (veneer `0x88604C08`):
`(dual_sys, func, pin_num, MN_BLOCK *pin, MN_BLOCK *pin2_or_NULL)`, where
`MN_BLOCK` is a u16 length and 100 bytes. Verify is at `0x88AAFE7C`, PUK
unblock (`func=4`) at `0x88AAFF42`, change PIN (`func=1`) at `0x88AAE146`.
The result comes back as `0xA111`.

#### Call audio

No raw codec import is called on connect. The CC handlers (`0x880E3B5A`,
`0x880E3F4E`) call UserImg audio glue: `CC_OpenAudioTunnel(1)`
(`0x880E13B8`), `MMICC_ConstructVoiceCodec` (`0x8804BD60`, an MMISRVMGR
audio request), `MMICC_EnableMute` (`0x8804C054`) and
`MMICC_SetCallVolume` (`0x8804BB3E`). The voice band itself is DSP code in
UserImg (DSPVB, `vbc_process`, `AUDIO_VOLTE_EnableVoiceCodec` for VoLTE).
WeaverOS should call these stock functions, not drive the codec itself.
Where the incoming-call ringtone starts is not found yet (ring stop is
`0x880EAF4C`).

#### Incoming SMS

`APP_MN_SMS_IND` (`0xA1C8`, handler `0x88AE99AC`): dcs at +0x1C, sender at
+0xD4 (length +0xDC, digits +0xE4), user data at +0x18C/+0x1A3, dual_sys at
+0x340, storage and record id at +0x18/+0x14. Decoding is UserImg code
`0x88080D14(dual_sys, dcs, +0x18C, +0x1B3, &out)`. No ack is sent on the
normal path.

### ATC mapping

ATC is a complete, independent MN client inside UserImg: its own thread,
queue and PS registration, a raw "AT bytes in" function and one "bytes out"
choke point.

| Item | Address | Notes |
| --- | --- | --- |
| Thread create | `0x88A575F0` (atc_main.c) | id 0x18, stack 0x3000, prio 0xE0, queue 200, entry `0x88B46605`; same create veneer as T_P_APP; no caller in UserImg (kernel static setup, *guess*) |
| Main loop | `0x88B46604`, loop `0x88B467C8` | `ATC_Init` `0x88B4623E`, then `SCI_GetSignal(0x18)`, dispatch `0x88B42780` |
| Raw AT input | **`0x88B3E52E`** (call `0x88B3E52F`) | `(link_id, len, buf)`; takes a mutex, fills the per-link line buffer, posts signal `0x1801` (ATC_MUX_RECV_NEW_AT) to thread 0x18 at the line end. Five stock callers already inject `"AT...\r"` this way |
| Input callback registration | `0x88B466C6` | `0x88B4A240(0xFF, 0x88B3E52F)` (kernel `0x81790211`, MUX/SIO) |
| Output writer | veneer **`0x8838BA9C`** → kernel `0x81790361` | `(buf, len, link)`; all 23 response/URC sites go through it |
| Response formatter | `0x88B3F292` | |
| Command table | `0x881BEF8C`, 711 × 16 bytes | `u16 index; u16 flags; ptr name; u32; ptr params`; handlers in RAM array `0x81C4483C` |
| PS registration | `0x88B45B66` (from ATC_Init) | `SCI_RegisterMsg` modules 7..0xD, like `APP_RegisterPsService` |

Command indices: `AT` 0, `D` 1, `A` 5, `H` 6, `+CPIN` 0x10, `+CREG` 0x16,
`+CLCC` 0x1A, `+COPS` 0x1B, `+CSQ` 0x1F, `+CMGF` 0x4C, `+CMGR` 0x4D,
`+CMGL` 0x4E, `+CMGD` 0x4F, `+CMGS` 0x50, `+CMGW` 0x54, `+CNMI` 0x5A,
`+CFUN` 0x84, `+CHUP` 0xAD, `+CNMA` 0xC0.

URC sources: incoming call `0xA165` → `0x886AF162` (RING/+CLIP), disconnect
`0xA163` → `0x886AE448` (NO CARRIER), connect `0xA161` → `0x88B43714`,
new SMS `0xA1C8` → `0x88B43D22` (+CMTI).

How WeaverOS would use it:

- **In:** call `0x88B3E52F(link, len, "AT...\r")` from the WeaverOS task.
  Links 1 to 6 map to SIM `(link-1)/3` (*guess*); 0x3B is the debug link.
- **Out:** re-point the veneer's target word at `0x8838BAA0` to a WeaverOS
  function `(buf, len, link)` that keeps WeaverOS's own link and passes
  every other link on to the kernel `0x81790361` (so a PC AT session still
  works). This is a one-word image patch.
- **Audio is not handled by ATC.** An AT-dialled call connects with no
  earpiece or mic. `CC_OpenAudioTunnel` (`0x880E13B8`) has six callers, all
  in the stock MMI call app. WeaverOS must open the voice path itself (the
  functions in "Call audio") or place calls through the stock call app.
- ATC skips its PS registration on alarm and charger boots (power-on
  reason 2 or 3).

### Plan

The owner chose this route on 2026-11-09: keep the stock kernel and radio,
WeaverOS is the only app on top. Each step is one UserImg image and a device
test; BOOT0, BOOT1 and KernelImg stay untouched.

0. **A hosted image that shows WeaverOS when flashed.** This is the open
   black-screen problem (docs/boot-flash-recovery.md, docs/boot-flash-recovery.md; the boot thread owns it). A new
   option from docs/boot-flash-recovery.md: the WeaverOS-only image shows WeaverOS's own LCD
   driver works after the stock kernel has set up the hardware. A hosted
   build could draw through that driver from a WeaverOS thread, with the
   stock screen flush switched off, instead of going through the stock
   layer path that kept going black. Nothing below can be tested before this
   step works.
1. **Radio status, read only.** Let the stock phone app keep its signals
   (SIM, network, PS power-on) and copy `0xA10D`, `0xA10E`, `0xA101`,
   `0xA114`, `0xA137` to WeaverOS for the status bar: SIM state, operator,
   signal bars. Add a SIM PIN screen on `0xA10D` using `0x8150900F`.
2. **SMS through ATC.** Install the output hook, then `AT+CMGF=1`,
   `AT+CNMI`, `AT+CMGS` to the test number, and `+CMTI` → `AT+CMGR` for
   incoming messages. The stock SMS app still stores messages; WeaverOS
   stops it opening pop-ups.
3. **Calls.** `ATD`, `ATA`, `ATH` through ATC, `RING`/`+CLIP`/`NO CARRIER`
   from the hook, plus the stock audio glue on connect
   (`CC_OpenAudioTunnel(1)`, `MMICC_ConstructVoiceCodec`, volume, mute).
   If the audio calls prove too tied to the stock call app's state, fall
   back to `MMIAPICC_MakeCall` (`0x880E1D24`) and hide its windows. The
   ringtone start point is still open.
4. **Data (4G)** stays later (docs/modem.md).

Open questions for the first device tests: which link id is free for
WeaverOS; whether both ATC and the stock call app react to the same call
signals (`FilterMsgFromATCmdCall` at `0x880E4604` suggests the call app
knows about AT calls); where the ringtone starts.

<a id="31-hosted-calls-sms"></a>

## Hosted WeaverOS with calls and SMS (2026-11-09)

The owner chose the hosted route (docs/calls-and-sms.md): the stock kernel and its radio
stack stay alive and WeaverOS is the only app, running inside the stock MMI
task `T_P_APP` (os/userimg/src/host.c). This round makes that build usable
on a flashed phone and wires in the radio. Nothing here is device-tested
yet; first image `user-calls-sms-362446bd.bin` (project files,
weaveros-builds/README-calls-sms.md has the owner's test list).

Build: `scripts/build-weaveros-host-cloud.sh` (rustup nightly + clang +
ld.lld, no Nix) or `scripts/build-weaveros-host.sh` (flake toolchain).
Checks: `src/re/fw_map_check.py --userimg user.bin` and
`src/re/userimg_align_check.py --own-lcd [--no-mem-hook]`.

### Own panel path (lcd_own.c)

Every hosted image after the census build went black on the phone while
the WeaverOS-only image (fpdoom's LCD code after the stock kernel) works.
`lcd_own.c` is that fpdoom code cut down to this panel (ST7789 on SPI1,
`--spi_mode 1`, 48 MHz) with all state in the heap (the blob has no
.data/.bss) and every wait bounded:

- At go-live host.c closes the stock gates, allocates a 32-byte aligned DMA
  buffer from the app pool and checks it is identity mapped (ATS1CPR). Then
  panel reset (always, as in the WeaverOS-only fix), SPI1 init, the ST7789
  init sequence and the LCDC set-up. If the buffer is not identity mapped
  the build falls back to the stock flush.
- A present copies the frame into the DMA buffer, re-sends RAMWR, cleans the
  D-cache range and starts the LCDC; the next present waits for it (60 ms
  bound). The LCDC interrupt bit stays off so a stock ISR never sees our
  frames; after 3 late frames in a row it switches to fpdoom's way (bit on).
- While live, both stock paths are dropped: the GUILCD flush and the
  ui_layer blit (the drop that made earlier builds black is now right,
  because the stock path no longer carries our frames).
- Stock's idle timer is held off with KEEP_AWAKE every 5 s. If stock still
  thinks the panel is asleep, host.c calls stock WAKE and then re-runs our
  init, since stock's driver leaves the panel in its own settings.
- WeaverOS's own sleep now switches the backlight off (it was forced on
  every second) and idles at one frame a second.
- Counters on Settings > Signal census: `lcd own: init N frames N to A/B`.

### Radio (stock getters, signals)

| What | Address | Notes |
| --- | --- | --- |
| Signal bars | `0x882ED71B(sim)` | 0..5, what the stock status bar shows |
| plmn_status | `0x883850CD(sim)` | 1, 2, 3 = in service; 4..7 emergency only |
| SIM status | `0x88385729(sim)` | 0 ready, 7 no SIM, 8 not read yet |
| Radio on | `0x88389861(sim)` | s_ps_ready |
| Operator name | `0x883004FD(sim, {u16 *buf; u16 len}*, 0)` | UCS2, len in chars |

The first three are what the stock status-bar builder `0x882EC5E4` calls.
Read once a second (the name every 5 s) in `MocorPhone::refresh_radio`.
Calls still go through the stock call app (`MMIAPICC_MakeCall`,
`MMICC_AnswerCall`, `MMIAPICC_HangUpCall`), which keeps the earpiece, mic
and ringtone; its windows exist but are never drawn.

### SMS

Send: the path stock ATC `+CMGS` uses, without ATC. `sms_submit_pdus`
(sms_codec.rs, unit-tested) builds SMS-SUBMIT TPDUs: GSM 7-bit or UCS2,
concatenated with an 8-bit reference when long (153 septets / 67 units per
part, at most 9). `wos_sms_send_pdu` (glue.c) re-encodes the SIM's cached
SMSC (`0x880D9AA4`) as `{u16 len; toa; bcd}` and calls `0x8838A9F4(sim,
smsc, tpdu256, 0)`. The network result comes back as `0xA1C5` (u32 result
at +0x10), shown as "Message sent." / "Message not sent.".

Receive: on `0xA1C8` WeaverOS reads the sender (`0x88B2D440` BCD to ASCII
from +0xD4/+0xDC/+0xE4) and decodes the user data with stock's decoder
`0x88080D14` (unpacked bytes at out+0x8E, length at out+0x8D; alphabet at
sig+0x1A0: 0 GSM, 1 8-bit, 2 UCS2). The signal is still forwarded: stock
stores the message and plays its tone. No ack is needed (ATC's `+CNMA` is
the only ack path and is never used). WeaverOS keeps this boot's messages
in RAM; reading stock's stored messages back is a later step.

### Power, battery, clock

- Power off / restart (hold the red key, or Settings > Power): radio off for
  both SIMs (`0x88389AB7`), the stock 2 s wait, save the power-off time
  (`0x88362CA9`), stock's pre-shutdown pair (`0x88B2FF99`, `0x88B2F119(0)`),
  then kernel `POWER_PowerOff` (veneer `0x880D9DC8`) or reset
  (`0x8838BAC4`). Stock's power-off window and animation are skipped.
- Battery: kernel charge manager (veneer `0x8838BB44`): percent at +0x10,
  state at +0 (1..5 charging), mV at +0xC.
- Clock: `TM_GetSysDate/Time` (veneers `0x880DA1C0`, `0x880DA1B8`; date
  `{u8 mday; u8 mon; u16 year; u8 wday}`, time `{u8 sec; u8 min; u8 hour}`),
  set through `TM_SetSysDate/Time` (`0x88604CB8`, `0x88604CC0`, by value).

### SIM PIN / PUK

On `0xA10D` (SIM asks for a code; PIN number at +0x10, PUK flag at +0x14,
SIM at +0x18) WeaverOS opens its own PIN screen (4-8 digits, or an 8-digit
PUK then a new PIN). The answer goes through stock's PIN response veneer
`0x88604C08(sim, op, pin_num, MN_BLOCK *pin, MN_BLOCK *new_pin)`, with
`MN_BLOCK = {u16 len; u8 digits[100]}`; op 0 verify (assumed from the MN
enum), 4 unblock. A wrong code brings a new `0xA10D`; `0xA10E` (SIM ready)
closes the screen. "Later" leaves the screen; the phone then works for
emergency calls only. Not device-tested; if it misbehaves, remove the SIM
PIN with another phone.

### Device result 362446bd and the ESD fix (2026-11-09)

Owner: WeaverOS appeared over the stock screen, the picture glitched and the
phone stopped responding. Finding: stock's mainapp.c runs an LCD "ESD" check
from its own task (`esd_TASK`, created at `0x8805FA60`). A 2 s period timer
(`ESD_TIMER`, handle at `0x81C24334`, callback `0x8805F9F8`) posts to it; the
task calls the kernel check (veneer `0x880D9510`) and, on failure, a full MMK
repaint (`0x88B32AA6`). That path reaches the panel outside every gate
(GUILCD, ui_layer, P_APP), and with our SPI/LCDC set-up its read fails, so
its recovery puts stock's panel set-up and picture back.

Fix (image after 35d48afa):
- `esd_hold`: while our panel path is live, the ESD timer is stopped
  (`SCI_IsTimerActive`/`SCI_DeactiveTimer`, every pass because stock's wake
  may restart it); hand-back restarts it.
- Self-repair: our LCDC set-up carries a marker in `bg_color`; if the marker
  or the LCDC→SPI routing is gone, the next frame re-inits the panel path.
- Hand-back restores stock's saved SPI1/LCDC registers (and SPI clock).
- A Rust panic on our panel path paints "WEAVEROS PANIC <file:line>" and
  holds it; any key after 3 s hands back to stock.
- Diag strip at the top-left of every frame:
  `F` frames, `T` timeouts/frame timeouts, `I` inits, `R` repairs, `W` stock
  wakes, `E` ESD timer stops, `K` keys. If K rises when keys are pressed the
  phone is alive; R or W rising means stock still re-programs the panel.

`userimg_align_check.py --own-lcd` now checks that the ESD timer is stopped
and that a re-programmed LCDC is repaired.

### Known gaps

- Stock's start-up UI shows for ~13 s before WeaverOS takes over.
- The SIM PIN op value for verify (0) is not device-confirmed.
- The inbox is this boot's messages only; no call log yet.
- Holding * and # hands back to stock, whose screen may look wrong after our
  panel set-up until a restart.

<a id="23-phase2-continuation"></a>

## Phase 2 continuation: calls and texts

### Calls review (2026-11-07)

The owner reports hosted image `edc9189b` works. This establishes the hosted
shell baseline, not successful modem calls or SMS.

Recovered Claude calls-agent transcript:
`/home/maxmaster/.claude/projects/-mnt-data-proj-itel/c708d997-bc4b-4d2c-bd53-30ad32b05028/subagents/agent-a3218010d032926d6.jsonl`.
The agent performed static disassembly and attempted host tests, but was
interrupted before producing an implementation. Only the helper scripts in
`/mnt/data/agent-scratch/phase2/calls/` survive. Older proposals in
`/mnt/data/agent-scratch/phase/calls/` are evidence to review, not completed work.

Current `host.c` passes modem signals through to stock after WeaverOS observes
them. Preserve this: stock owns call slots, codecs and modem state. The older
notes saying call hooks are unreachable describe the previous glue host.

The continuation stops setting Active immediately on an answer request and
Idle immediately on a hangup request. The incoming screen displays Answering
until an Active indication arrives; elapsed time starts then. A failed hangup
request keeps the screen open. Speaker switching now returns unavailable:
downlink mute is not a loudspeaker route.

Verification: three targeted shell call tests pass, including an incoming
answer that remains pending, connects later, or ends before connecting.
The pending screen was rendered directly and inspected at
`/mnt/data/agent-scratch/calls-answering.png`: Answering and Connecting fit;
there is no running call timer. No phone calls, messages or hardware actions
were performed for this review.

### ABI limits requiring verification

`docs/modem.md` labels several entries verified more strongly than
older audit evidence supports. Fresh disassembly of the phone's backup confirms:

- `0x880e1d24` (Thumb callable address `0x880e1d25`) consumes eight arguments
  and returns a value in r0. The current C signature declares void. Its
  validation path at `0x880e1d64` returns 0, a blocked-state path at
  `0x880e1e36` returns 1, and the normal path returns the result of
  `0x880e07d4`. Exact success semantics and arguments 4–8 remain unverified.
- `0x880e6190` (`...6191` callable) also returns r0; the current void answer
  signature discards it. Its ringing-state branch calls `0x880e1678` and
  then returns through the value-1 path. Returning from this wrapper does
  not establish that the network connected speech.
- `0x880e5506` (`...5507` callable) forwards cause and the selected stock
  call slot to `0x880e184a`. The Rust wrapper currently assumes return 0
  means success; this convention still needs static and device confirmation.
- `0x880e24ba` (`...24bb` callable) returns the selected call slot's state:
  index byte +5, maximum seven slots, stride 880, state u32 +1204.
  It is a promising state query, but its enum and lifecycle must be mapped
  before binding it. `0x880ddba0` instead accepts a state selector and
  returns a boolean; it is not a direct enum getter.
- The stock dispatcher explicitly compares 41317 and reads incoming SIM at
  +116 and call type at +120; call-start handling reads SIM +200 and IP
  flag +208. Confirm every remaining signal-to-handler association and
  payload minimum length from actual branch destinations before treating
  the whole contiguous range as a verified event ABI.

Before claiming reliable calls: finish return/prototype and signal mapping
against the exact backed-up firmware, verify number length/type encoding and
SIM selection, correlate connect/release signals with stock state, then have
the owner exercise incoming/answer, outgoing, rejection and both remote/local
hangup. Keep stock signal dispatch and call-audio handling intact. DTMF and
speaker routing remain unsupported until their APIs are proved. Software tests
establish UI/request behavior only; they cannot prove modem or audio operation.

### SMS recovery and reusable codecs

Claude's SMS worktree `agent-a76cf6efc14c95f48` contains unfinished changes to
`lib.rs` and `services.rs`. Do not merge them wholesale: they reference
`wos_mmi_send_sms` without a production C definition, assume packed GSM7 is
accepted by the high-level MMI sender, and do not wire the Platform sender or
incoming message content. The claimed supporting findings file was absent.
Buffer ownership, native payload encoding, asynchronous success/failure and
stock contacts access still need verification against the phone backup.

Recovered and reviewed the pure text codec independently as
`os/userimg/src/sms_codec.rs`. It provides GSM7 packing/unpacking, the default
extension table and UTF-16BE, with nine passing tests. UTF-16 surrogate support
in this codec is **not** proof of UCS2/stock SMS support. Multipart messages,
UDH fill bits, national shift tables, native sending and delivery confirmation
are not implemented by this module. The GSM table reference is linked in its
source. No new firmware addresses were introduced.

Host-only regression command (no device allocator/imports):

```sh
~/.local/bin/rustc --edition 2021 --test -C linker-features=-lld \
  os/userimg/tests/sms_codec.rs -o /mnt/data/agent-scratch/weaveros-sms-codec-test
/mnt/data/agent-scratch/weaveros-sms-codec-test
```
