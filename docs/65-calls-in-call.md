# Calls like a real phone: in-call controls, call waiting, emergency, voicemail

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

## The AT commands this modem has

The stock ATC table (user image) lists `+SSAM +SSAP +SADM +SPEAKER +CMUT
+CLVL +VGR +VGT +CRSL +SPAUDVOLTYPE +ECHO +CCWA +CHLD +CCFC +CLIR +CLCK
+CSVM`. Answers on the phone [phone]:

| command | answer | notes |
| --- | --- | --- |
| `AT+SSAM=?` / `?` | `(0-128)` / `1` after boot | set 0 and 2 read back; **a bare `1` does not take** (reads back the old value), `AT+SSAM=01` does — the same parser quirk as `AT+CMGD=1` vs `01` (docs/56). **`AT+SSAM=3` was followed by a phone reset** (cause not proven: another agent may have restarted it; uptime was 0 min afterwards). wtui never sends values above 2. |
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

## What wtui does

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

## For apps and agents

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

## To check on the phone (one call to the test number)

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
