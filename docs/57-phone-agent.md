# 57. The phone agent: ask for an app, get it on the phone

Two ways to have an agent make and run apps on the phone:

1. **From the phone**: the **Agent** screen (home grid, last item). Type
   what you want in multi-tap, press Send. A Claude cloud agent builds a
   WeaverOS app and the phone fetches it; the screen shows the status and
   opens the app.
2. **From a computer**: the **devlink MCP server** lets Claude Code (or any
   MCP client) push apps, press keys and take screenshots on the phone over
   the USB link or the tailnet.

Both use the same app format and template.

## How a request travels

```
phone (Agent screen)                         cloud                         GitHub (private repo)
  type request, Send
  POST Fire URL  {"text": request+id}  -->  Claude Code routine session
     (or POST /repos/R/issues, label         (repo checked out)
      phone-agent --> routine "Issue
      opened" trigger or the Action)         scripts/wapp-new.sh, edit,
                                             scripts/wapp-build.sh
                                             scripts/phone-agent-deliver.sh --> branch claude/phone-agent-<id>
                                                                                  phone-agent/<id>/status.json
                                                                                  phone-agent/<id>/<app>.wasm
  every 20 s while the screen is open:
  GET contents/phone-agent/<id>/status.json?ref=claude/phone-agent-<id>  <------------------
  state done: GET the .wasm, check it compiles, save to /sdcard/apps, "App ready"
  OK on the request opens the app
```

Why this design:

- **Only outgoing HTTPS from the phone.** It works over GPRS with no
  inbound connection, no tailnet and no PC. The phone talks to
  `api.anthropic.com` (routine mode) and `api.github.com`.
- **Routines start a full Claude Code cloud session** with the repo checked
  out, billed to the claude.ai plan, from one HTTP POST
  (`POST https://api.anthropic.com/v1/claude_code/routines/<trig_id>/fire`,
  `Authorization: Bearer <routine token>`, `anthropic-version`, body
  `{"text": ...}`; docs: code.claude.com/docs/en/routines and
  platform.claude.com/docs/en/api/claude-code/routines-fire, experimental).
  The fire call only returns the session URL; there is no status API, so
  results come back through GitHub.
- **A branch per request** (`claude/phone-agent-<id>`): cloud sessions may
  push branches (the default `claude/` prefix) but not tags, so no releases;
  one branch per request means parallel requests never conflict, and the
  app's source sits next to the .wasm for review.
- **The SDK is vendored** (`os/vendor/weaver-sdk`, from the owner's private
  weaver-sdk repo), so an app builds with no network and no extra GitHub
  access in the cloud.
- **Direct push is optional.** If the cloud session can reach devlink
  (Tailscale Funnel on the phone and Full network access, or an ephemeral
  tailscale node), `phone-agent-deliver.sh` also PUTs the app to the phone.
  Not needed: the branch is the delivery path.

## Owner setup (once)

Nothing here is done by the agent that wrote this; no token, routine or
issue was created.

### A. GitHub token for the phone (both modes)

GitHub > Settings > Developer settings > Fine-grained tokens > Generate:
repository access **only `maxmaster55/itel-weaver`**, permissions
**Contents: Read** (issue mode: also **Issues: Read and write**; voice
requests: **Contents: Read and write**, to put the recording on its own
branch). Expiry as you like.

### B1. Routine mode (recommended)

1. Merge this work into the repo's default branch: the routine checks out
   the default branch, and the agent needs `os/tools/phone-agent/`,
   `scripts/wapp-*.sh`, `scripts/phone-agent-deliver.sh` and
   `os/vendor/weaver-sdk` there.
2. claude.ai/code > Environments: an environment for the repo with
   network access **Limited** (default allowlist is enough: GitHub,
   rustup) and this **setup script**:
   ```sh
   command -v rustup >/dev/null || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
   ~/.cargo/bin/rustup target add wasm32-unknown-unknown || rustup target add wasm32-unknown-unknown
   # voice requests: Whisper and its model, kept in the environment's cached snapshot
   pip install -q faster-whisper || true
   HF_HUB_DISABLE_XET=1 python3 -c "from faster_whisper import WhisperModel; WhisperModel('mobiuslabsgmbh/faster-whisper-large-v3-turbo', device='cpu', compute_type='int8')" || true
   ```
   For voice requests, also add to **Allowed domains** (one per line):
   `huggingface.co` and `*.hf.co` (the Whisper models; they are not on the
   default allowlist, PyPI is). Without them the agent answers voice
   requests with "Can't transcribe".
3. claude.ai/code/routines > New: repository `maxmaster55/itel-weaver`, the
   environment above, prompt = the text of
   `os/tools/phone-agent/routine-prompt.txt`. No schedule needed.
4. In the routine: Trigger row > **+** > **API** > copy the Fire URL >
   **Generate token** (shown once).
5. Optional: add a second trigger **GitHub > Issue opened** (needs the
   Claude GitHub App on the repo) so issue mode works with the same routine.

Limits: 30 fires per hour per routine; every fire is a new session.

### B2. Issue mode with the GitHub Action (alternative)

Copy `os/tools/phone-agent/phone-agent.yml` to `.github/workflows/`, add the
repo secret `CLAUDE_CODE_OAUTH_TOKEN` (from `claude setup-token`) or
`ANTHROPIC_API_KEY`. Uses GitHub Actions minutes. Only people who can open
issues in the private repo can start it.

### C. The phone

Write `/sdcard/.weaveros/agent.conf` (template:
`os/tools/phone-agent/agent.conf.example`), e.g. over the USB link:

```
mode=routine
routine_url=https://api.anthropic.com/v1/claude_code/routines/trig_.../fire
routine_token=sk-ant-oat01-...
repo=maxmaster55/itel-weaver
github_token=github_pat_...
```

The file stays on the card, never in the image or the repo. The phone's
clock must be roughly right (TLS checks certificate dates); `net` sets it
at boot.

## Using it on the phone

Home > **Agent**. Type with the keypad (multi-tap; `#` or OK changes
abc/ABC/123, right soft key deletes, hold to clear). **Send** (left soft
key or green). The list shows each request: `sending`, `sent` (waiting for
the agent), `working` (the agent's progress note), `ready` (the app was
fetched to `/sdcard/apps`; OK opens it; the Apps screen lists it too) or
`failed` (with the reason). **Check** polls now; otherwise it polls every
`poll_s` seconds (20) while the screen is open, and when it opens. On a
request that is not ready, OK shows the full text, the agent's message and
the session or issue link. Requests are kept in
`/sdcard/.weaveros/agent/requests.tsv`.

## Voice requests

The owner can say the request instead of typing it, in any language;
Egyptian Arabic is expected. Claude takes text, images and PDFs, not audio,
so the cloud session transcribes the recording itself with Whisper and then
reads the transcript, fixing misheard words from the context.

**On the phone** (Agent screen, nothing typed): **green** starts listening.
The mascot listens, and the card shows a live level meter and the seconds,
up to 45 s. **OK** (or green) stops and **Cancel** drops the take. Then
**Send** (left soft key or green), **Play** (OK, through the speaker) or
**Drop**. On Send the worker:

1. normalises the take (DC out, peak to -3 dBFS, at most 8x gain) and packs
   it as an **IMA ADPCM WAV**, 16 kHz mono, 4 bits per sample (about
   8 KB/s, so 18 s is 140 KB). The format is `0x11` with 512-byte blocks;
   ffmpeg, PyAV and faster-whisper decode it. The copy is kept as
   `<data>/agent/voice-<id>.wav`;
2. puts it on an **orphan branch** `claude/phone-voice-<id>` (one file,
   `voice.wav`) with four GitHub REST calls: blob (base64), tree, commit
   with no parent, ref. A separate branch keeps the audio out of the reply
   branch, so the agent's deliver script never switches into it. The token
   needs Contents: write;
3. opens the request as before (issue or routine). The text has
   `voice-branch:`/`voice-file:` lines and a note: "Voice request ... likely
   Egyptian Arabic: transcribe it first". The issue title is
   `Phone: voice request (N s)`.

While uploading, the request row says `uploading voice, N KB`, then `voice
up (N KB, T s)`. When the agent's `status.json` has `understood_en`, the row
shows it in quotes, and the request view starts with **"I understood: ..."**.
wtui has no Arabic glyphs or shaping (its atlases are Latin Lexend), so the
Arabic reading and the raw transcript are only in `status.json` and on the
issue. TODO: a small Noto Sans Arabic atlas with presentation-form shaping
and RTL.

**In the cloud session** (PROMPT.md, "Voice requests"): `git fetch --depth 1
origin <voice-branch>` and `git show FETCH_HEAD:voice.wav` (or `gh api
.../contents/voice.wav?ref=...` raw). Then `pip install faster-whisper` (PyPI
is on the default allowlist) and `os/tools/phone-agent/transcribe.py` with
`--lang ar --models large-v3-turbo,medium,small`. The script runs int8 on the
CPU with an Egyptian-dialect prompt hint and VAD. It decodes the audio
itself with PyAV, because faster-whisper 1.2.1's own decoder breaks with
PyAV 16+. A model that cannot download or load, or that runs past
`--budget` seconds, gives way to the next one. The agent writes
`phone-agent/<id>/heard.json` (`transcript`, `understood_ar`,
`understood_en`, `stt_model`). `phone-agent-deliver.sh` merges it into every
`status.json` and commits it. The agent comments the transcript and its
understanding on the issue, then builds the app. No outside STT API is used.
If the model cannot be downloaded (huggingface.co not allowed), the agent
fails the request with "Can't transcribe ..." and the reason.

Measured (2026-11-15):

- **Phone UI** (on the phone): green, listening card with meter and
  mascot, OK, review card (Send/Play/Drop), Send. The request row shows
  `uploading voice, 141 KB` for an 18 s take. A failed voice request keeps
  its packed audio, and the left soft key becomes **Retry**, which sends it
  again under a new id.
- **Upload** (the same Rust code, `voice::tests::upload_live`, from the PC):
  143 KB in 6.6 s, then `git fetch --depth 1` plus `git show` in a fresh
  repo gave back the identical file in 4 s. The `gh api ... contents` raw
  fallback matched too. **Over EDGE it is not measured yet.** The first
  tries failed at DNS, and on the last one (DNS fine, `uploading voice,
  141 KB`) the phone reset mid-upload. It also resets with no upload
  running: phoned.log shows mocord stopping on `dspintisr.c` DSP asserts,
  and the PMIC freeze watchdog (10 s) resets the phone. The modem work going
  on now causes these, not this code. Expected: 191 KB of JSON (base64) at
  50-100 kbit/s up is about 15-30 s, plus four TLS round trips.
- **Transcription** (`transcribe.py`, fresh venv, faster-whisper 1.2.1 and
  CTranslate2 4.9, int8, 4 threads of an i7-10750H). The clip is a 17.8 s
  Egyptian Arabic request: edge-tts `ar-EG-ShakirNeural`, then made phone-like
  (quiet, high-passed, noise) and passed through the phone's
  normaliser/ADPCM encoder. The original text:
  "عايز تطبيق بسيط يعدّ كام كوباية مية شربت النهارده. لما أدوس على الزرار
  الأخضر يزوّد واحدة، والزرار التاني يمسح العداد. وكمان اعرضلي الرقم كبير في
  نص الشاشة، ولو عدّيت تمن كوبايات قولّي برافو."
  - large-v3-turbo (1.6 GB): 37 s load + 10 s run. "عايز تطبيق بسيط يعد
    كمكوباين يشرف في النهى أرض، لما أدوس على الزرار الأخضر يزود واحدة،
    والزرار الثاني يمسح العبدال، وكمين إعرض للرقم كبير في نص الشاشة، ولو
    عدّي 8 كوبايات كل ذراته."
  - medium (1.5 GB): 33 s load + 13 s run. "عايز طبيق بسيط يعد كم كوباين من
    يشرفنها أرض، لما أدوس على زرار الأخضر يزود واحدة، والزرار الثاني يمسح
    العداد، وكمين إعرضل الرقم كبير في نص الشاشة، ولو عدى 8 كوباين قلي برقه."
  - Both get the structure (counter app, green button adds one, the other
    clears, big number in the middle, a goal of 8 cups). Both garble the
    dialect phrase "كام كوباية مية شربت النهارده" and the "برافو" at the end.
    This is the case the agent's context step fixes. Downloads ran at
    ~1.8 MB/s here (about 15 min a model). A cloud VM is faster, and the
    environment snapshot keeps the model once the setup script fetched it.
  - huggingface_hub's Xet transfer stalled at 0 bytes here.
    `transcribe.py` sets `HF_HUB_DISABLE_XET=1` (plain HTTPS from
    huggingface.co and its `*.hf.co` CDN).

## devlink MCP server (agent on a computer)

`os/tools/devlink-mcp/devlink_mcp.py`: Python 3 standard library only,
stdio MCP. Tools: `phone_info`, `list_apps`, `push_app` (path, run=true),
`run_app`, `delete_app`, `press_keys` (key letters; optional screenshot
after), `screenshot` (PNG image content), `read_log`, `go_home`.

Add to a project `.mcp.json` (example; the repo's own `.mcp.json` is the
owner's and untracked):

```json
{
  "mcpServers": {
    "phone": {
      "command": "python3",
      "args": ["os/tools/devlink-mcp/devlink_mcp.py"],
      "env": {
        "DEVLINK_URL": "http://192.168.7.2:4760",
        "DEVLINK_TOKEN_FILE": "/path/to/devlink.token"
      }
    }
  }
}
```

Use the tailnet IP in `DEVLINK_URL` when the phone is on Tailscale. The
token is on the phone in `/sdcard/.weaveros/devlink.token` (Settings >
About); `DEVLINK_TOKEN` can hold it directly. devlink accepts
`X-Token: <token>` or `Authorization: Bearer <token>` (the latter lets a
cloud environment's network secret inject it).

Key letters: `0-9 * #`, `o` OK, `u d l r` arrows, `[` `]` soft keys, `g`
green, `e` red; a capital is a long press; `_` waits a second.

## Making an app by hand

```sh
scripts/wapp-new.sh stopwatch "Stopwatch"     # os/linux/wapps/src/stopwatch from the template
$EDITOR os/linux/wapps/src/stopwatch/src/lib.rs
scripts/wapp-build.sh stopwatch               # -> os/linux/wapps/build/stopwatch.wasm
DEVLINK_TOKEN=... scripts/wapp-push.sh os/linux/wapps/build/stopwatch.wasm
```

The template (`os/linux/wapps/src/template`) is a counter that keeps its
count in prefs: grid text, a pixel-canvas number, soft keys, keys, prefs.
It builds to about 7 KB.

## The app ABI (wtui's wasm host)

Host: `os/linux/tui/src/wasm.rs` (wasmi). SDK: `os/vendor/weaver-sdk`
(crate `loom-app-sdk`, used as `weaver_sdk`). The import module is named
`loom`: a historic ABI name kept for compatibility with the owner's SDK.

| | |
| --- | --- |
| Exports | `memory`, `loom_manifest_ptr`/`_len` (JSON with `id`, `name`), `loom_render(t_ms)`, `loom_on_key(code) -> i32`, optional `loom_init` (all from the SDK's `app!`) |
| Grid | 40x26 cells of 6x11 px: `put`, `text`, `bar` (SDK `draw_char`, `draw_text`, `draw_bar`, `Column`) |
| Canvas | 480x480 units drawn at half size under the grid: `px_rect`, `px_frame`, `px_line`, `px_circle`, `px_ring`, `px_text` (+ `_w`, `_h`), `px_clear`; chamfers draw as rectangles |
| Colours | ink channels 0-15 (`ink::*`) mapped to the theme |
| Keys | UP 1, DOWN 2, LEFT 3, RIGHT 4, OK 5, CALL 7, SOFT_L 8, SOFT_R 9, STAR 10, HASH 11, digits 16-25; red closes the app, SOFT_R too when unused |
| Soft keys | `softkeys(l, c, r)` each frame |
| Prefs | `prefs_get`, `prefs_set_str`, `prefs_set_i64`: `<data>/wapps/<id>/prefs.txt` |
| Files | `fs_read`, `fs_write` inside `<data>/wapps/<id>/` |
| Text entry | `text_begin`, `text_key`, `text_insert`, `text_edit`, `text_get`, `text_i32` (multi-tap) |
| Services | `svc_i32` (battery %, current, signal, USB, uptime, RAM, swap, CPU MHz, charging), `svc_str` (operator, modem, USB mode, kernel, governor, battery status), `clock_i32`, `platform_i32`/`_str` |
| Toast | `notify_post(title, body, urgency)` |
| Phone | `dev_*` and `http_*` (`os/linux/tui/src/devapi/`, SDK crate `weaver-phone`): see "The phone's hardware and services" below |
| Stubs | every other `loom` import links and returns 0 (Wi-Fi, Bluetooth, weaver-sdk's own audio/alarm/background/voice, `log`) |
| Limits | 10 M wasm instructions per call (render, key, init); a trap or a loop stops the app with its error on screen |

## The phone's hardware and services

Added 2026-11-15 so an app the agent writes can use the phone itself ("flash
the torch with a song's beat" and the like). Host: `os/linux/tui/src/devapi/`
(`mod.rs` imports, permission gate, queue run by the app screen; `dsp.rs`
analysis; `mic.rs` capture; `perms.rs` the store). App side: the in-tree
crate `os/linux/wapps/weaver-phone` (a dependency of the template). The full
reference for app authors, with examples, is in
`os/tools/phone-agent/PROMPT.md` ("The phone's hardware and services").

| Area | Imports (module `loom`) | Backend in wtui |
| --- | --- | --- |
| Lights | `dev_torch`, `dev_keylight`, `dev_backlight` | `/sys/class/leds/white:flash` (on/off), `white:kbd_backlight` (0-15), `/sys/class/backlight/ums9117-bl` (min 4 %) |
| Vibration | `dev_vibrate`, `dev_vibrate_pattern` | speaker buzz at 175 Hz (`cx.snd.buzz`) + `leds/vibrator`, re-armed in 250 ms pieces |
| Sound | `dev_audio_play/ctl/i32/str/song/tone/pcm` | the music engine (`media.rs`) for files; tones/PCM as a stream on the sound thread (`audio.rs`) |
| Analysis | `dev_audio_analyze(src, out, cap)` | taps in `media.rs` and `audio.rs` (only while an app analyses) and the mic thread fill 4096-sample rings; one 512-point FFT per poll: level, peak, bass/mid/treble, 16 log bands, beat (bass energy > 1.45 x its 1 s average and > -39 dBFS, 250 ms apart), bpm; the speaker ring is read 1920 samples (87 ms) behind the writer, the device's buffer |
| Microphone | `dev_mic_start/stop/record/i32` | `/dev/snd/pcmC0D0c`, 16 kHz, 20 ms periods, WAV into the app's folder |
| Calls | `dev_call_dial/answer/hangup/i32/str`, `dev_calllog_*` | `dial` pushes the system call screen; `modem::Req::Answer/Hangup`; `<data>/calls.txt` |
| SMS | `dev_sms_send/refresh/i32/str` | `modem::Req::SmsSend/SmsList`, answers from the app screen's modem events |
| Network | `dev_net_i32/str`, `dev_data_set` | the modem snapshot each frame; `phoned data on/off` |
| Contacts | `dev_contacts_count`, `dev_contact_str`, `dev_contact_add` | `<data>/contacts.vcf` + `sim.vcf`; add appends a vCard |
| FM | `dev_fm_play/stop/i32` | `apps::radio::Wcn` (wcnctl) |
| Alarm | `dev_alarm_set`, `dev_timer_start` | `cx.clock` (the Clock app's alarm/timer, `alarm.txt`) |
| Notify | `dev_notify` | `cx.notifs` |
| HTTP | `http_start/poll/status/read/error` (weaver-sdk names), `dev_http_read_at`, `dev_http_len` | `net::request` on a worker thread; body <= 64 KB, response <= 256 KB |
| Platform | `dev_has(cap)`, `platform_i32` 5 and 20-35 | real presence checks (no notification LED, no sensors) |
| Permissions | `dev_perm`, `dev_perm_request`, `dev_keep_awake` | manifest `"perms"`; owner prompt over the app; `<data>/wapps/perms.txt`; Settings > Apps |

Permissions: `torch`, `lights`, `vibrate`, `audio`, `fm`, `alarm`,
`notify`, `awake` are granted by the manifest alone; `calls`, `sms`, `mic`,
`net`, `contacts` also need the owner's yes, asked over the app the first
time (the call returns `ASKING` -3 meanwhile). Rate limits: 3 dials per
10 min (20 s apart), 5 SMS per hour (10 s apart), data on/off 4 per 10 min,
20 contact adds per hour, 10 notifications per 10 min. When the app screen
goes away (closed, crashed, replaced) `Dev::shutdown` turns the torch,
vibration, app sound, music it started, mic and FM off and restores both
lights. Nothing runs while an app is closed except an alarm/timer it set.

Measured on the phone (2026-11-15): one analysis 0.27-0.55 ms (Torch
beat's smoothed `fft .. us`; the higher figure while mocord ran an LTE
test), so 30 polls a second cost about 1-1.7 % of the CPU. wtui as a whole
used 15.5 % CPU (155 ticks in 10 s) with Torch beat open playing an mp3
(decode + analysis + 30 fps drawing), against 10.7 % on the idle home
screen. The torch followed the beat (15 of 60 samples lit at 100 ms
intervals); a 440 Hz tone from `audio::tone` landed in band 6 (377-530 Hz)
at level 780. Device check
(`os/linux/wapps/src/devcheck`) went through torch, lights, vibration,
tone, network, battery, contacts (52), call log, SMS inbox, HTTP 200 over
EDGE, the permission prompts and an undeclared perm (-2).

## Files

| Path | What |
| --- | --- |
| `os/linux/tui/src/apps/agent.rs` | the Agent screen, request worker, status polling |
| `os/linux/tui/src/net.rs` | HTTPS client: rustls (ring) + webpki-roots, own DNS resolver (static binary) |
| `os/linux/tui/src/devlink.rs` | devlink HTTP server (also takes `Authorization: Bearer`) |
| `os/tools/devlink-mcp/devlink_mcp.py` | the MCP server |
| `os/tools/phone-agent/PROMPT.md` | the cloud agent's instructions (ABI, steps, delivery) |
| `os/tools/phone-agent/routine-prompt.txt` | the routine's saved prompt |
| `os/tools/phone-agent/phone-agent.yml` | optional GitHub Action workflow |
| `os/tools/phone-agent/transcribe.py` | the cloud agent's Whisper step for voice requests |
| `os/linux/tui/src/apps/agent/voice.rs` | recording, IMA ADPCM packing, the voice-branch upload |
| `os/tools/phone-agent/agent.conf.example` | the phone's config template |
| `os/linux/wapps/src/template/` | app template |
| `os/vendor/weaver-sdk/` | the SDK, vendored |
| `os/linux/wapps/weaver-phone/` | phone hardware/services for apps (host: `os/linux/tui/src/devapi/`) |
| `os/linux/wapps/src/torchbeat/`, `devcheck/` | examples: torch on the beat; a walk through the API |
| `scripts/wapp-new.sh`, `wapp-build.sh`, `wapp-push.sh` | make, build, push an app |
| `scripts/phone-agent-deliver.sh` | the cloud agent's status/delivery step |

## Cost on the phone

The ARM wtui grows from 3.59 MB to 4.38 MB (rustls, ring, the Mozilla root
list). Network work runs on one short-lived thread (256 KB stack) only
while sending or polling; nothing runs when the Agent screen is closed.

## Not done / open

- Voice: no end-to-end run through a cloud session yet. The routine or
  Action is not set up, and master does not have os/tools/phone-agent yet.
  The EDGE upload time is not measured (see Voice requests). wtui cannot
  show Arabic.
- Polling only happens while the Agent screen is open (or when it is
  opened); there is no background notification when an app is ready.
- Not yet tested on the phone itself (GPRS DNS, TLS, clock). Tested on the
  PC against a mock trigger and a mock GitHub API, and a live TLS/DNS test
  against api.github.com (`cargo test --release net::tests::live -- --ignored`).
- The routine fire endpoint is marked experimental by Anthropic.
