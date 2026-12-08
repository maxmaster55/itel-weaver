# The phone agent

Ask for an app on the phone, get it built in the cloud; devlink and the MCP server.

<a id="57-phone-agent"></a>

## The phone agent: ask for an app, get it on the phone

Two ways to have an agent make and run apps on the phone:

1. **From the phone**: the **Agent** screen (home grid, last item). Type
   what you want in multi-tap, press Send. A Claude cloud agent builds a
   WeaverOS app and the phone fetches it; the screen shows the status and
   opens the app.
2. **From a computer**: the **devlink MCP server** lets Claude Code (or any
   MCP client) push apps, press keys and take screenshots on the phone over
   the USB link or the tailnet.

Both use the same app format and template.

### How a request travels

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

### Owner setup (once)

Nothing here is done by the agent that wrote this; no token, routine or
issue was created.

#### A. GitHub token for the phone (both modes)

GitHub > Settings > Developer settings > Fine-grained tokens > Generate:
repository access **only `maxmaster55/itel-weaver`**, permissions
**Contents: Read** (issue mode: also **Issues: Read and write**; voice
requests: **Contents: Read and write**, to put the recording on its own
branch). Expiry as you like.

#### B1. Routine mode (recommended)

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

#### B2. Issue mode with the GitHub Action (alternative)

Copy `os/tools/phone-agent/phone-agent.yml` to `.github/workflows/`, add the
repo secret `CLAUDE_CODE_OAUTH_TOKEN` (from `claude setup-token`) or
`ANTHROPIC_API_KEY`. Uses GitHub Actions minutes. Only people who can open
issues in the private repo can start it.

#### C. The phone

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

### Using it on the phone

Home > **Agent**. Type with the keypad (multi-tap; `#` or OK changes
abc/ABC/123, right soft key deletes, hold to clear). **Send** (left soft
key or green). With the box empty, green starts listening and **Options**
(left soft key) has Speak a request, Retry for the chat in focus, and
**What I can do**: the 27 example requests of `os/tools/agent-examples.json`
(baked into wtui, so it works offline) in grouped cards, 1-9 jumping to a
group. OK copies an example into the request box to edit or send; it never
sends by itself. With no chats yet, OK on the Agent screen opens the same
page ("Ideas"). The list shows each chat: an icon (typed, voice, app), what
was asked (or what the agent understood), a status chip, when it was made
and the latest word in a line:

| chip | means |
| --- | --- |
| `sending` (blue) | going out now: "Uploading voice · 104 KB", "Asking the agent" |
| `sending` (amber) | not sent yet, kept on the phone: "No data connection · again in 0:25" |
| `waiting` | GitHub has it; nothing from the agent yet |
| `building` | the agent's progress note |
| `done` | the app is in `/sdcard/apps` (the Apps screen lists it too) |
| `failed` | the phone could not send it, or the app did not install, with the reason |
| `declined` | the agent answered that it can't build it, and why |

The Terminal asks the same backend for **one shell command** (green on an
empty line; docs/linux.md): such a chat starts with `Shell command:`, shows a
terminal icon, and ends `done` with the command as its message (status
`command` on the reply branch, PROMPT.md "Shell command requests").

**OK** opens the chat: the request as a bubble on the right, the agent's
answer (what it understood, in English and Arabic, then its message) next
to the mascot, the phone's note when sending is stuck or failed (the reason
in words, what the network said under it, what to do), the app card (OK
opens it) and the issue number. **Options** (left soft key): Retry / Try
now, Play the recording, Delete this chat, Delete all chats.

**Reliability** (2026-11-18). A request stays in `requests.tsv` as
`sending` until GitHub confirms it, and the agent worker (one thread for
the whole run of wtui, `apps/agent/store.rs`) keeps trying while the
network is out: 5 s, 15 s, 30 s, 1, 2, then every 5 min (longer when GitHub
asks to slow down), and at once when mobile data comes back. Errors that
won't pass by themselves (token refused, repo not found, the app does not
load) stop at `failed`; Retry sends the same request id again. A retry
first asks GitHub for a labelled issue with that `request-id:`, and the
voice branch is only uploaded when it is not there yet, so a lost answer
never makes a second issue or a second upload. Leaving the screen no longer
loses anything: replies arrive in the background (every 90 s for 3 h after
the last change; every `poll_s` while the screen is open) and post a
notification. A broken app download keeps the chat `building` and tries
again. DNS answers are cached for 10 min, and the last address is used when
a lookup fails (EDGE loses UDP answers, mostly in the minute after a cell
reselection).

**Deleting** a chat removes it and its recording from the phone and closes
its GitHub issue (`completed` when the app was delivered, else `not
planned`), only for an issue of the repo in agent.conf, which this phone
opened with the owner's token; routine-mode chats are only removed
locally. The confirm says which issue closes. Closes wait in
`agent/closes.txt` while the network is out. Voice branches stay.

devlink has the same: `GET /agent`, `POST /agent/ask {text}`,
`POST /agent/retry {id}`, `POST /agent/delete {id | all:true}`; MCP tools
`agent_chats`, `agent_ask`, `agent_retry`, `agent_delete`. Apps do not get
these (they would spend the owner's GitHub token).

### Voice requests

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

While uploading, the chat's line says `Uploading voice · N KB`, then
`Asking the agent`. When the agent's `status.json` has `understood_en`, the
chat is titled with it, and the chat view starts with **"I understood"**,
the English and the Arabic reading (`understood_ar`, shaped and
right-aligned). The raw transcript is in `status.json` and on the issue.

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
  its packed audio, and the left soft key becomes **Retry**. (Until
  2026-11-18 Retry sent it under a new id each time: the card held five
  copies of one 107 KB take from five Retry presses in four minutes, all
  failed at DNS. Now it is the same id and the same file.)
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

### devlink MCP server (agent on a computer)

`os/tools/devlink-mcp/devlink_mcp.py`: Python 3 standard library only,
stdio MCP. Two groups of tools:

- **Apps and screen**: `phone_info`, `list_apps`, `push_app` (path,
  run=true), `run_app`, `delete_app`, `press_keys` (key letters; optional
  screenshot after), `screenshot` (PNG image content), `read_log`,
  `go_home`.
- **Phone services** (added 2026-11-15; JSON answers from
  `os/linux/tui/src/devsvc.rs`): `device_info`, `battery`, `network`,
  `set_mobile_data`, `call_state`, `call_dial`, `call_answer`,
  `call_hangup`, `sms_list`, `sms_read`, `sms_send`, `contacts_list`,
  `contact_add`, `call_log`, `notifications_list`, `notification_post`,
  `audio_status`, `audio_play`, `audio_stop`, `audio_tone`, `audio_volume`,
  `torch`, `lights`, `vibrate`, `clock_get`, `clock_set`, `alarm_set`,
  `timer_start`, `files_list`, `file_read`, `file_write`, `app_log`,
  `settings_get`, `settings_set`, `shell`, `run`, `run_list`.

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
Developer > Agent link); `DEVLINK_TOKEN` can hold it directly. devlink
accepts `X-Token: <token>` or `Authorization: Bearer <token>` (the latter
lets a cloud environment's network secret inject it).

Key letters: `0-9 * #`, `o` OK, `u d l r` arrows, `[` `]` soft keys, `g`
green, `e` red; a capital is a long press; `_` waits a second.

#### Phone services over devlink

Every route needs the token. Arguments go in the query string or a JSON
object body; answers are JSON (`{"error": ...}` with a 4xx/5xx code on
failure). devlink serves each request on its own thread, so
a 90 s SMS send or a shell command does not hold up keys or screenshots.
Routes that need wtui's state (call screen, settings, notifications,
clock, speaker) are handed to the main loop (`Dev::Svc`) and answered
within the same frame; the rest run on the request thread.

| Route | Does | Limits |
| --- | --- | --- |
| `GET /device` | model, wtui version, kernel, uptime, memory, card space, interfaces, battery, network, the agent scopes | |
| `GET /battery` | percent, status, charging, voltage, current, temperature, charger | |
| `GET /net`, `POST /net/data {on}` | registration, operator, radio, signal, SIM, GPRS, APN; mobile data on/off (saved like Settings > Network) | |
| `GET /call`, `POST /call/dial {number}`, `POST /call/answer`, `POST /call/hangup` | dialling opens the phone's own call screen | calls & SMS scope; 3 dials / 10 min; not over a call |
| `GET /sms?limit&number`, `GET /sms/read?i`, `POST /sms/send {to, text}` | newest first; asks the modem for the list (a few seconds); send waits for the network's answer (90 s) | calls & SMS scope; 640 chars; 5 / hour |
| `GET /contacts?q`, `POST /contacts {name, number}` | phone and SIM contacts; adds to `<data>/contacts.vcf` | 20 adds / hour, no duplicates |
| `GET /calllog?limit` | in / out / missed with contact names | |
| `GET /notifications`, `POST /notifications {title, body}` | the notification list; posting shows the banner | 20 posts / 10 min |
| `GET /audio`, `POST /audio/play {path}`, `/audio/stop`, `/audio/volume {level 0..10}`, `/audio/tone {hz, ms}` | the music engine; the tone uses the speaker thread | files on the card only |
| `POST /torch {on}`, `POST /lights {screen 0..100, keypad}`, `POST /vibrate {ms}` | lights stay until the screen sleeps or Settings change them; the screen never goes fully dark | vibration max 5 s |
| `GET /clock`, `POST /clock {tz_min, auto_time, clock24, unix}`, `POST /alarm {hour, minute, on}`, `POST /timer {secs}` | the Clock's own alarm and timer; setting the time needs `auto_time=false` | |
| `GET /files?path`, `GET /files/read?path&offset&max`, `PUT /files?path&append` (body = content) | only under `/sdcard`; text or base64 | read 1 MB per call; write 4 MB, files scope, never into `/sdcard/.weaveros`, never the token |
| `GET /log?app&lines` | wtui's log lines that mention the app | |
| `GET /settings?key`, `POST /settings {key, value}` | every `settings.conf` key (was `settings.toml` before the 2026-11-21 core trim) and the look (`theme`, `accent`, `mascot_follows_accent`) with their choices; side effects run as in Settings (brightness, data, airplane, time zone, call options) | the scopes and the lock PIN are read-only |
| `POST /run {cmd or argv, timeout}`, `GET /run/list` | run ONE allowed tool (no shell line), exit code, stdout, stderr (64 KB each) | **off by default**: Settings > Developer > Agent: run tools; 1-120 s (20); see "Command-line tools" |
| `POST /shell {cmd, timeout}` | `/bin/sh -c` as root; exit code, stdout, stderr (64 KB each) | **off by default**: Settings > Developer > Agent: Linux shell; 1-120 s |

**Scopes (Settings > Developer).** The token is the owner's, so reading is
open. Four switches say what an agent holding it may change: *Agent:
calls & SMS* (on by default), *Agent: files* (writing; on), *Agent: run
tools* (off) and *Agent: Linux shell* (off). While the shell is allowed the status bar shows a `$`
(amber for 10 s after a command). Every command goes to
`<data>/devlink-shell.log` and every change (dial, SMS, contact, file,
setting, alarm, data) to `<data>/devlink.log`; both open from Settings >
Developer. devlink cannot change the scopes or the lock PIN.

#### Command-line tools on the card

The UserImg is full, so the tools are static armv7 (musl) binaries on the
SD card in `/sdcard/.weaveros/tools/bin`, built by `scripts/build-tools.sh`
(pinned nixpkgs, `pkgsCross.armv7l-hf-multiplatform.pkgsStatic`) and
installed by `scripts/with-phone.sh scripts/phone-tools-push.sh`. Idle cost
is zero: nothing runs in the background and nothing is loaded until a tool
starts.

**PATH.** wtui appends the tools directory (after the image's own dirs) to
its own `PATH` at start (`devrun::tools_env`), so the Terminal app, `/shell`
and anything wtui starts find them. It also links `/root/.profile` to
`/sdcard/.weaveros/tools/env`, which login shells (the serial one) read; the
file sets PATH, the CA bundle for curl, and aliases for the busybox applets
the image lacks (FAT has no symlinks). In the next image, `os/linux/rootfs/init`
and `profile` put the directory on PATH and set `ENV` to that file, so
telnet and every interactive shell get the same. Until then, a telnet shell types `. /sdcard/.weaveros/tools/env`.

**`run` (devlink `POST /run`, MCP `run` and `run_list`).** The request is a
program and arguments (`cmd` as a line with quotes, or `argv` as an array);
there is no shell, so no pipes, redirects, globbing or `;`. Default 20 s,
at most 120 s (the process group is killed), 64 KB per stream, working
directory `/sdcard`. Allowed: the card tools (jq sqlite3 curl rsync
file bc sox lame unzip xz) and a list of busybox applets
(`devrun.rs`: `APPLETS`). Refused, with a 403 and a line in `devlink.log`,
for any program and also when named as an argument of another:

- flash and raw memory: anything with `mtd`, `ubi`, `/dev/mem`, `kmem`,
  `nandwrite`, `flash_`; every `/dev` path except null, zero, urandom,
  random, stdin, stdout, stderr;
- the radio side and power: `mocord`, `phoned`, `wota`, `reboot`,
  `poweroff`, `halt`, `shutdown`;
- programs that can run other programs: sh, awk, lua, env, xargs, timeout,
  and options such as `find -exec`, `tar --to-command`, `rsync -e`,
  sqlite3 `.shell`, `-init` and `-cmd` (sqlite3 always runs with `-safe`),
  `find -delete`;
- curl and wget aimed at this phone: localhost, 127.x, ::1, 0.0.0.0,
  192.168.7.2, ports 4750 and 4760, `--connect-to`, `--resolve`;
- programs that write may not name /proc, /sys, /etc, /bin, /sbin, /lib,
  /usr, /root or `/sdcard/.weaveros`; they may name only /sdcard (relative
  paths mean /sdcard), `tar -C` stays there too, `rm` of /sdcard itself is
  refused; `..` is refused everywhere;
- limits: 64 MB address space and 64 MB file size per child, nice 19, one
  `/run` at a time (a second gets 429).

The rules are unit-tested (`cargo test devrun`). They are a filter on a
list, not a sandbox: it is the list that keeps it safe, which is why
interpreters are not on it. Anything bigger goes through `/shell`.

| Tool | For | Example (`run` cmd) |
| --- | --- | --- |
| `busybox-full` | every busybox applet (the card is FAT: no links; in a shell the missing applets are aliases, elsewhere write `busybox-full NAME`) | `busybox-full hexdump -C /sdcard/a.bin` |
| `jq` | read, filter and build JSON | `jq -r .name /sdcard/data.json` |
| `sqlite3` | SQL databases for apps and notes | `sqlite3 /sdcard/notes.db "select count(*) from notes"` |
| `curl` | HTTPS requests (TLS, CA bundle in `tools/etc`) | `curl -s https://wttr.in/Cairo?format=3` |
| `rsync` | copy a folder tree, local only (remote shells refused) | `rsync -a /sdcard/Music/ /sdcard/backup/` |
| `lua` | tiny scripts (shell and terminal only; `run` refuses interpreters) | `lua -e "print(os.date())"` |
| `nano`, `tmux`, `htop` | editor, sessions, process view (Terminal app or telnet; they need a terminal, so not `run`) | `htop` |
| `file` | what kind of file is this | `file /sdcard/Recordings/*` |
| `bc` | calculator with decimals | `echo "scale=4; 22/7" \| bc` |
| `sox` | convert, trim, mix and play audio | `sox rec.wav -r 22050 small.wav trim 0 30` |
| `lame` | WAV to MP3 | `lame -V5 rec.wav rec.mp3` |
| `unzip`, `xz` | read zip files, xz compression (zip itself did not build: use `tar czf`) | `unzip -l /sdcard/a.zip` |

`lua`, `nano`, `tmux` and `htop` need a terminal or are interpreters, so
they work in the Terminal app, serial and telnet only. Example requests a
phone user can send are in `os/tools/agent-examples.json`.

#### One list of features for every surface

`os/tools/capabilities.json` names each feature once with its app imports
(`dev_*`), SDK functions (`weaver_phone`), permission, PROMPT.md words,
devlink routes and MCP tools (or why an agent has no use for one).
`os/tools/check_capabilities.py` checks every surface against it and
against the sources: each host import belongs to a feature, is declared
and wrapped in the SDK and described in PROMPT.md; each SDK function,
permission, route and MCP tool exists; each MCP tool belongs to a feature.
`cargo test` in `os/linux/tui` runs it
(`devsvc::tests::capabilities_consistent`), so a new `dev_*` import that
misses a surface fails the tests. `--write` regenerates this table:

<!-- capabilities:begin (os/tools/check_capabilities.py --write) -->
| Feature | App imports (`loom`) | SDK (`weaver_phone`) | Perm | devlink | MCP tools |
| --- | --- | --- | --- | --- | --- |
| permissions: ask for and read app permissions, what hardware the phone has | `dev_perm`, `dev_perm_request`, `dev_has` | `permission`, `request`, `has` | - | - | - (app side only: an agent on devlink holds the owner's token, its scopes are in Settings > Developer) |
| keep_awake: keep the screen on while the app is open | `dev_keep_awake` | `keep_awake` | awake | - | `settings_set` |
| torch: the torch LED | `dev_torch` | `torch::*` | torch | `POST /torch` | `torch` |
| lights: screen backlight and keypad light | `dev_keylight`, `dev_backlight` | `lights::*` | lights | `POST /lights` | `lights` |
| vibrate: vibration (speaker buzz + PMIC output) | `dev_vibrate`, `dev_vibrate_pattern` | `vibrate::*` | vibrate | `POST /vibrate` | `vibrate` |
| music: play audio files from the card, pause, seek, volume, what is playing | `dev_audio_play`, `dev_audio_ctl`, `dev_audio_i32`, `dev_audio_str`, `dev_audio_song` | `audio::*` | audio | `GET /audio`, `POST /audio/play`, `POST /audio/stop`, `POST /audio/volume` | `audio_status`, `audio_play`, `audio_stop`, `audio_volume` |
| tones: tones and the app's own PCM on the speaker | `dev_audio_tone`, `dev_audio_pcm` | `audio::*` | audio | `POST /audio/tone` | `audio_tone` |
| sound_analysis: live level, 16 bands, beat and bpm of the speaker or the mic | `dev_audio_analyze` | `audio::*` | audio | - | - (made to be polled 30 times a second inside an app; an agent pushes an app that shows it (push_app, screenshot)) |
| mic: the microphone: level, record to a WAV in the app's folder | `dev_mic_start`, `dev_mic_stop`, `dev_mic_record`, `dev_mic_i32` | `mic::*` | mic | - | - (privacy: recording stays inside apps the owner allowed on the phone (owner prompt); not offered to remote agents) |
| calls: dial (through the phone's own call screen), answer, hang up, call state | `dev_call_dial`, `dev_call_answer`, `dev_call_hangup`, `dev_call_i32`, `dev_call_str` | `call::*` | calls | `GET /call`, `POST /call/dial`, `POST /call/answer`, `POST /call/hangup` | `call_state`, `call_dial`, `call_answer`, `call_hangup` |
| calllog: the call log | `dev_calllog_count`, `dev_calllog_i32`, `dev_calllog_str` | `calllog::*` | calls | `GET /calllog` | `call_log` |
| incall: in-call controls: loudspeaker, mute, call volume (kept), hold / swap / merge / end one call, answer a waiting call, reject a ringing call with a quick reply SMS, each call one by one, the quick replies | `dev_call_ctl`, `dev_call_ctl_i32`, `dev_call_at`, `dev_call_at_str`, `dev_quickreply_str`, `dev_quickreply_set` | `incall::*` | calls | `POST /call/speaker`, `POST /call/mute`, `POST /call/volume`, `POST /call/hold`, `POST /call/merge`, `POST /call/end`, `POST /call/reject` | `call_control` |
| contact_lookup: the contact name for a number in any form (+20..., 0020..., 0...) | `dev_contact_lookup` | `incall::*` | contacts | - | - (call_state already gives each call's contact name, and contacts_list searches the book) |
| sms: send SMS, read the inbox and sent messages | `dev_sms_send`, `dev_sms_refresh`, `dev_sms_i32`, `dev_sms_str` | `sms::*` | sms | `GET /sms`, `GET /sms/read`, `POST /sms/send` | `sms_list`, `sms_read`, `sms_send` |
| network: signal, operator, radio, registration, roaming, SIM; mobile data on/off | `dev_net_i32`, `dev_net_str`, `dev_data_set` | `net::*` | net | `GET /net`, `POST /net/data` | `network`, `set_mobile_data` |
| contacts: list and add contacts | `dev_contacts_count`, `dev_contact_str`, `dev_contact_add` | `contacts::*` | contacts | `GET /contacts`, `POST /contacts` | `contacts_list`, `contact_add` |
| fm: FM radio (the headset is the antenna) | `dev_fm_play`, `dev_fm_stop`, `dev_fm_i32` | `fm::*` | fm | - | - (not wired to devlink yet: the FM chip is owned by the Radio screen or an app while it plays; use push_app or press_keys) |
| headset: the headset jack and its button (docs/device.md); sound and the FM radio follow the jack | `dev_headset_i32` | `headset::*` | audio | `GET /headset` | `headset` |
| alarm: the Clock's alarm and timer | `dev_alarm_set`, `dev_timer_start` | `alarm::*` | alarm | `POST /alarm`, `POST /timer` | `alarm_set`, `timer_start`, `clock_get` |
| notify: post to the notification list (and read it from devlink) | `dev_notify` | `notify` | notify | `GET /notifications`, `POST /notifications` | `notifications_list`, `notification_post` |
| http: HTTP(S) over mobile data | `http_start`, `http_poll`, `http_status`, `http_read`, `http_error`, `dev_http_read_at`, `dev_http_len` | `http::*` | net | - | - (the computer has its own internet; to test the phone's own data path use the shell tool (wget) when the owner allows it) |
| battery: battery percent, charging, current, voltage, temperature | - | `battery::*` | - | `GET /battery` | `battery` |
| clock: the time, the time zone, 12/24 h, setting the time | - | `time::*` | - | `GET /clock`, `POST /clock` | `clock_get`, `clock_set` |
| device: model, versions, uptime, memory, card space, interfaces, the agent scopes | - | - | - | `GET /device` | `device_info` |
| files: list, read and write files on the SD card (apps: their own folder through weaver-sdk fs) | - | - | - | `GET /files`, `GET /files/read`, `PUT /files` | `files_list`, `file_read`, `file_write` |
| settings: wtui settings and the look (theme, accent); apps keep their own prefs through weaver-sdk prefs | - | - | - | `GET /settings`, `POST /settings` | `settings_get`, `settings_set` |
| shell: the Linux shell, only when the owner turned it on (Settings > Developer), logged | - | - | - | `POST /shell` | `shell` |
| agent_chats: the Agent screen's chats (app requests to the cloud agent): list with state and reason, ask, retry, delete one or all (closes the GitHub issue the phone opened); not for apps: they would spend the owner's GitHub token | - | - | - | `GET /agent`, `POST /agent/ask`, `POST /agent/retry`, `POST /agent/delete` | `agent_chats`, `agent_ask`, `agent_retry`, `agent_delete` |
| run: run one allowed command-line tool (jq, sqlite3, curl, sox, lame, ...) with a time limit; never flash, radio or power; gated by Settings > Developer > Agent: run tools | - | - | - | `POST /run`, `GET /run/list` | `run`, `run_list` |
| logs: wtui's log, filtered by app | - | - | - | `GET /log` | `read_log`, `app_log` |
| apps_and_screen: install, open and remove apps; keys; screenshots; home | - | - | - | `GET /`, `GET /apps`, `PUT /apps/NAME.wasm`, `PUT /run/NAME.wasm`, `POST /run/NAME`, `DELETE /apps/NAME.wasm`, `POST /keys`, `GET /screen`, `POST /home` | `phone_info`, `list_apps`, `push_app`, `run_app`, `delete_app`, `press_keys`, `screenshot`, `go_home` |
| arabic: Arabic text: shaped, bidi-ordered drawing in every text call; the text field's Arabic keypad; right-to-left layout helpers | `dev_text_lang`, `dev_text_rtl`, `dev_text_fit` | `arabic::*` | - | - | - (drawing and typing happen on the phone; an agent sends and reads Arabic SMS with sms_send/sms_read (UTF-8, sent as UCS-2)) |
| wifi: Wi-Fi: state, signal, scan, join a network (wcnd, docs/connectivity.md) | `dev_wifi_state`, `dev_wifi_rssi`, `dev_wifi_info`, `dev_wifi_scan`, `dev_wifi_results`, `dev_wifi_connect` | `wifi::*` | wifi | - | - (not wired yet: devsvc routes would be thin wrappers over crate::wifi (status, scan, connect); Wi-Fi itself is not yet tested on the phone (docs/connectivity.md)) |
| bluetooth: Bluetooth: reserved, no stack yet (every call NONE) | `dev_bt_state`, `dev_bt_scan`, `dev_bt_results`, `dev_bt_paired` | `bt::*` | bluetooth | - | - (no Bluetooth stack yet (docs/connectivity.md section 6)) |
<!-- capabilities:end -->

### Making an app by hand

```sh
scripts/wapp-new.sh stopwatch "Stopwatch"     # os/linux/wapps/src/stopwatch from the template
$EDITOR os/linux/wapps/src/stopwatch/src/lib.rs
scripts/wapp-build.sh stopwatch               # -> os/linux/wapps/build/stopwatch.wasm
DEVLINK_TOKEN=... scripts/wapp-push.sh os/linux/wapps/build/stopwatch.wasm
```

The template (`os/linux/wapps/src/template`) is a counter that keeps its
count in prefs: grid text, a pixel-canvas number, soft keys, keys, prefs.
It builds to about 7 KB.

### The app ABI (wtui's wasm host)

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

### The phone's hardware and services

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
| Headset | `dev_headset_i32(which)` (perm `audio`): 0 bits, 1 plugged, 2 button presses, 3 sound on the headset | `crate::headset` (sysfs `40600000.pmic/headset`, route `40020000.audio/route`; docs/device.md); devlink `GET /headset` |
| Wi-Fi | `dev_wifi_state/rssi/info/scan/results/connect` | `crate::wifi`: the `wcnd` socket `/run/wcnd.sock` (scan, connect on a thread) and its state file `/run/wcnd.state` (docs/connectivity.md) |
| Bluetooth | `dev_bt_state/scan/results/paired` | none yet: permission checked, then `NONE` |
| Platform | `dev_has(cap)`, `platform_i32` 5 and 20-39 | real presence checks (no notification LED, no sensors; 36 headset jack, 37 camera = no, 38 Wi-Fi (wcnd installed), 39 Bluetooth = no) |
| Permissions | `dev_perm`, `dev_perm_request`, `dev_keep_awake` | manifest `"perms"`; owner prompt over the app; `<data>/wapps/perms.txt`; Settings > Apps |

Permissions: `torch`, `lights`, `vibrate`, `audio`, `fm`, `alarm`,
`notify`, `awake` are granted by the manifest alone; `calls`, `sms`, `mic`,
`net`, `contacts`, `wifi`, `bluetooth` also need the owner's yes, asked over the app the first
time (the call returns `ASKING` -3 meanwhile). Rate limits: 3 dials per
10 min (20 s apart), 5 SMS per hour (10 s apart), data on/off 4 per 10 min,
20 contact adds per hour, 10 notifications per 10 min, 6 Wi-Fi scans and
3 Wi-Fi joins a minute. When the app screen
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

### Files

| Path | What |
| --- | --- |
| `os/linux/tui/src/apps/agent.rs` | the Agent screen, request worker, status polling |
| `os/linux/tui/src/net.rs` | HTTPS client: rustls (ring) + webpki-roots, own DNS resolver (static binary) |
| `os/linux/tui/src/devlink.rs` | devlink HTTP server (also takes `Authorization: Bearer`) |
| `os/tools/devlink-mcp/devlink_mcp.py` | the MCP server |
| `os/linux/tui/src/devsvc.rs` | devlink's phone services (JSON routes, scopes, audit log) |
| `os/tools/capabilities.json`, `os/tools/check_capabilities.py` | the feature list for every surface and its check |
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

### Cost on the phone

The ARM wtui grows from 3.59 MB to 4.38 MB (rustls, ring, the Mozilla root
list). Network work runs on one short-lived thread (256 KB stack) only
while sending or polling; nothing runs when the Agent screen is closed.

### Not done / open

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
