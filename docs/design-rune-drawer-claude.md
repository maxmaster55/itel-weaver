# Design: a small resident core, Rune as the UI model, the app drawer, the Claude app

2026-11-20. Design only; nothing here is built. Scope: `os/linux/tui` (wtui) and its
build/launch scripts. Four linked pieces, in build order:

1. [A small resident core and apps loaded on demand](#1-core) (the owner's hard requirement)
2. [Rune fully, not a reskin](#2-rune)
3. [The app drawer](#3-drawer)
4. [The Claude app](#4-claude)

then [module layout](#5-layout), [phases](#6-phases), [acceptance checks](#7-checks),
[open questions](#8-open).

## 0. Decisions in one page

| Question | Decision | Status |
|---|---|---|
| Can wtui run on the real `rune` crate? | **No.** GPU-only renderer, 31 MB for a one-switch app (measured). | decided, evidence in 2.1 |
| What does "Rune fully" mean here? | Rune's model (`view(state) -> El`, keys, roles, focus groups, kit components and tokens, motion tokens on `rune-motion`) as a native layer in wtui on `rune-taffy` + `Scene`, painted by `gfx.rs`. | **confirmed by the owner** |
| `rune-taffy` and `rune-motion::Scene` in that layer? | **Yes (owner, 2026-11-20)**: the layer lays out with `rune-taffy` (`LayoutStore`, plus a direct `taffy` dependency for `LayoutOutput`) and animates with `rune-motion::Scene` (presence, layout animation, matched geometry), +365 KB and +138 KB (x86-64). The ~350-line flex subset is dropped. Core budgets below rise by 0.5 MB. | decided by the owner |
| How do apps load on demand? | Separate native processes from one multi-call binary on the card (`wtui-apps <app>`); the core owns LCD, keys and modem; apps draw into shared memory. | decided |
| wasm for built-in apps? dlopen? | No and no (1.2). wasm stays for third-party apps, its host moves out of the core. | decided |
| Where does the core live? | Uncompressed in the initramfs (`/bin/wtui`), locked in RAM; `wtui.xz` (2.17 MB of RAM today) goes away. | decided; validate on the phone |
| Claude app transport | `net.rs` plus one additive streaming entry point (`net::stream`); SSE parsed in the app. | needs the net.rs owner (4.3) |

Owner decisions (2026-11-20): native Rune layer **with** `rune-taffy` + `Scene`;
phases 0-7 now, phase 8 (the other ~45 screens) decided after the drawer and Claude
run on the phone; **no card apps during a call** (1.5); dock **Phone, Messages,
Claude, Apps** (3.4). Still open: 4.8 (voice input needs a transcription service).

**Budgets with taffy + Scene:** core binary armv7 ceiling **2.1 MB** (target 1.8),
PC gate x86-64 text+data **2.4 MB** (target 2.1), RSS ceiling **3.5 MB**. These
supersede the 1.6/1.3/1.9 MB figures in 1.3.

Measured for this design (host x86-64, this repo at `322dfe5`, Rune at `10a3958`;
armv7 was not measurable on the machine used, the target is not installed there):

| What | Number |
|---|---|
| wtui today, armv7 (docs/ui-and-apps.md) | 6,389,060 B, xz 2,171,776 B |
| wtui today, x86-64 `size` | text 7,109,872 + data 134,624 |
| wtui today, `--host --fake` at Home, hot cache | VmRSS 6.8 MB = 0.8 MB anon + 6.0 MB file, 4 threads |
| of which wasm (wasmi, wasmparser, wast, wat, wasm_encoder, wasmi_ir, wtui::wasm) | ~1.33 MB (`wast`+`wat`+`wasm_encoder` = 0.53 MB is the text-format parser, unused) |
| rustls + ring + webpki | ~0.46 MB |
| devlink (devapi, devsvc, devlink, devrun, serde_json) | ~0.38 MB |
| decoders (jpeg, png, mp3, vorbis, deflate) | ~0.32 MB |
| `wtui::gfx` (code + font atlases + icons) | 0.30 MB |
| Rune `examples/hello`, release, stripped | 30,954,376 B (xz 9,515,720 B) |
| `rune-taffy` LayoutStore (flex + grid + block) | +364,768 B |
| `rune-motion::Scene` vs `Animated` | +138,368 B vs +14,344 B |

<a id="1-core"></a>

## 1. A small resident core, everything else on demand

### 1.1 Why

The main modem killer is `dsp assert 0x1c20`: mocord stalls past the GSM DSP's 4.6 ms
deadline when one of its page faults waits on the SD card (docs/handoff.md). wtui makes
that worse in three ways today:

- It is one 6.4 MB binary run from the card (`rootfs/wtui-launch`) so its pages can be
  dropped; with 3-6 MB available they are dropped, and every re-read is card I/O
  queued in front of mocord's.
- Its fallback copy `wtui.xz` (2.17 MB) sits in the initramfs, which is RAM, for good.
- Everything is in one address space: the TLS stack, wasm interpreter, decoders and
  the devlink server share the process that must answer a call.

Goal: in steady state (idle, ringing, in a call, SMS in or out) the UI **never reads or
writes the card**. Card I/O happens only when the user opens a card app or saves
something, at idle I/O priority, and never during a call.

### 1.2 How apps load: three options

| | wasm (wasmi + weaver-rt) | native process (chosen) | dlopen module |
|---|---|---|---|
| Works for music, TLS, files, terminal | No: interpreted (mp3 and TLS far too slow on a Cortex-A7), no sockets, files or audio in the ABI | Yes: today's Rust code as is | Yes |
| Cost in the core | the interpreter (~0.8 MB after dropping `wat`) would have to be resident | ~15 KB (launcher, IPC, `RemoteScreen`) | loader + glibc dynamic linking; wtui is `crt-static`, where `dlopen` is not supported |
| Memory back on exit | instance heap only; fragmentation stays in the host | all of it, by the kernel | not reliably: heap fragments, TLS, statics stay |
| A crash or leak | host survives (fuel, traps) | app dies, core and calls unaffected | takes the core down |
| Pre-emption by a call | host must cooperate | core just stops showing it; `SIGSTOP`/`SIGKILL` always work | same thread, must cooperate |
| Effort | rewrite every app against a new ABI | mechanical: `Screen`s keep their code | Rust has no stable ABI; a C shim per call |

Decision: **native processes**. wasm remains what it is good at (small third-party and
agent-built apps, sandboxed); its host becomes one more on-demand process
(`wtui-apps wasm FILE`), so wasmi leaves the core.

One multi-call binary `wtui-apps` (on the card, ~5 MB) rather than one binary per app:
demand paging already loads only the pages an app touches, a single file shares page
cache between two running apps (music in the background plus another), in-process
hand-offs keep working (Files opening a picture or a song), and the build stays one
crate. Split it by dependency group later only if the cold-start measurement (7) says so.

### 1.3 What is in the core

| In the core (`wtui`, in RAM) | On demand (`wtui-apps`, on the card) |
|---|---|
| frame loop, LCD, keypad, status bar, soft-key bar, screen stack and transitions | Music, Audiobooks, FM radio, Recorder, Reader, media/pcm decoders |
| lock, home, **app drawer**, dialer, incoming/in-call (`call.rs`, `incall.rs`), call log, contacts, messages (`msgs.rs`, `smspdu.rs`), notifications, power | Files and viewers (`fview`), Browser, Terminal |
| modem worker (`modem.rs`), `notif.rs`, alarm/timer state and the ringing sheet, battery, headset, RTC | Agent, **Claude**, `net.rs`, rustls |
| synth tones and the audio thread (`sound.rs`, `audio.rs`), T9/multi-tap, Arabic shaping, fonts, core icons, theme, `rune-motion`, the Rune layer (2.3), mascot | Settings and all its pages, Appearance, SIM tools, Call settings, Wi-Fi, Data, USB, OS select |
| launcher: spawn, IPC, `RemoteScreen`, low-memory and call policy | Calculator, Calendar, Notes, Clock/World clock UI, Converter, Games, Torch |
| settings load (`weaver-settings`) | wasm host (`wasm.rs`, wasmi, weaver-rt), devlink server (`devlink`, `devsvc`, `devapi`, `devrun`, serde_json) |

Rules for the core: no TLS, no wasm, no decoders, no serde_json, no HTTP; at most three
threads (main, modem, audio while a tone plays).

**Budgets**

| | Today | Ceiling | Target |
|---|---|---|---|
| core binary, armv7 static stripped | 6.39 MB (all in one) | 1.6 MB | 1.3 MB |
| PC gate: x86-64 `size` text+data of `wtui` | 7.24 MB | 1.9 MB | 1.6 MB |
| core RSS on the phone at Home | not measured | 3.0 MB (binary all resident + <= 1.2 MB anon) | 2.6 MB |
| PC gate: `--host` RssAnon at Home / after a fake call | 0.8 MB | 1.2 MB | 0.9 MB |
| RAM pinned by the UI in the initramfs | 2.17 MB (`wtui.xz`) | the core itself, nothing else | |
| card reads/writes by the core while idle, ringing or in a call | unbounded | 0 | 0 |

Estimate behind the ceiling, from the x86-64 symbol table: std/core/alloc ~0.65 MB,
gfx with fonts 0.30, main loop + modem 0.19, core screens ~0.25, mascot 0.07,
settings (toml, weaver-settings) 0.12, the rest (theme, ui, motion, audio, sound,
notif, input, t9, arabic) ~0.15, new launcher + Rune layer + drawer ~0.10: about
1.8 MB on x86-64, where the whole program is 0.88 of that on armv7.

**Where it lives.** `scripts/build-linux.sh` puts the core uncompressed at `/bin/wtui`
in the initramfs (it is executed in place: the rootfs pages are the page cache, no
second copy) and stops making `wtui.xz`; `wtui-launch` goes away. At start (not
`--host`) the core calls `mlockall(MCL_CURRENT | MCL_FUTURE)` so its pages can never go
to the card swap file, and sets its own `oom_score_adj` to -500. `wtui-apps` goes to
`/sdcard/.weaveros/bin/`. Without a card the core still does calls and SMS; card apps
show greyed in the drawer ("needs the memory card").

Quick wins that need no redesign (phase 0): build wasmi without its text-format
support (`wast`, `wat`, `wasm_encoder`: ~0.53 MB, validate the feature name against
wasmi 0.47), and audit `initramfs.list` for other large files held in RAM (the bundled
wasm apps move to the card).

### 1.4 Hand-off protocol: how an app gets keys and the screen

The core stays the only owner of `/dev/fb0`, the keypad and mocord's single AT client
slot. An app never opens them.

- **Spawn:** `wtui-apps <app-id> [args]` (found beside the core's own binary in
  `--host` mode), with two inherited descriptors: fd 3 a `socketpair` (SOCK_SEQPACKET),
  fd 4 a `memfd` of 240 x 320 x 2 bytes (RGB565, the same layout as `Canvas`).
  Children run at `nice 5`, idle I/O class, `oom_score_adj` +500.
- **In the core** an app is one ordinary entry on the screen stack: `RemoteScreen`
  implements `Screen`; `key` forwards, `draw` blits the shared buffer, `keys`/`title`
  return what the app last reported. Push/pop transitions, the status bar and the
  soft-key bar are drawn by the core, so a card app looks and moves like a core
  screen. Until the first frame arrives it draws a placeholder (the app's tile and
  name), so OK-to-visible is one frame whatever the card does.
- **In the app** `apphost::run(root: Box<dyn Screen>)` runs the same `Screen` stack
  code as the core against a `Cx` whose modem is a proxy over the socket. Existing
  screens keep their code; only `Cx` construction differs.
- **Frames are lock-step, the core is the clock:** core sends `Draw{dt_ms}`; the app
  advances, draws into the memfd and answers `Frame{y0, y1, more}`; the core copies
  rows `y0..y1` to the LCD and asks again next frame only while `more`. No tearing, no
  timer in an idle app. The core never blocks on the socket (it is one more fd in its
  poll); a late frame just means the last one stays up. No answer for 5 s with a key
  pending: "App not responding", End closes it.

Messages (hand-rolled framing `u16 len, u8 tag, payload`, no serde; one round-trip
test per message):

| core -> app | app -> core |
|---|---|
| `Hello{proto, body_y, body_h, host}` | `Ready{title, soft_l, soft_c, soft_r, bare, kind}` |
| `Key(Ev)` (press, repeat, long, release; End is never sent) | `Frame{y0, y1, more}` |
| `Draw{dt_ms}` | `Chrome{title, soft_l, soft_c, soft_r}` |
| `Status{modem snapshot x2, calls, batt}` on change | `Modem(Req)` (every `modem::Req` variant) |
| `ModemEvent(Event)` (answers to this app's requests, SMS list) | `Toast(text)`, `Notify{kind, title, body, arg}`, `Mascot(Ev)` |
| `PrefsChanged`, `LookChanged` (the app re-reads the files) | `PrefsChanged`, `LookChanged`, `Clock{alarm, timer}` (the app wrote; core reloads) |
| `Pause`, `Resume` | `Open{target, args}` (a core screen such as Dial(number), or another app) |
| `CallAudio{on}` (release the PCM now) | `AudioReleased` |
| `Quit` (save and exit within 500 ms) | `Background{on, label}`, `KeepAwake(bool)`, `Exit` |

The old blocking `run_external` / `Cx::ext` path is removed (nothing sets it).

### 1.5 Life cycle

- **Start-up.** Cold: the kernel reads the touched pages of `wtui-apps` from the card.
  Target on the phone: first frame within 700 ms cold and 200 ms warm; placeholder at
  once. PC proxy: file-backed RSS of the app at its first frame <= 600 KB for a simple
  app (7).
- **Exit.** Back from the root screen, or End (Home): the core sends `Quit`, waits
  500 ms, then `SIGKILL`. The process is gone, with all its memory. There is no
  "resume from memory"; apps persist where they were. Recents in the drawer are launch
  history only.
- **Background.** An app that still has work says `Background{on, label}`: music or an
  audiobook playing, FM on, an Agent request waiting, a Claude reply streaming. It
  keeps running without the screen, the drawer and Home show its label, opening the
  app again re-attaches the same process. When the work ends it posts a `Notify` and
  exits. One instance per app id.
- **A call pre-empts.** The core pushes the call screen itself; no app is asked for
  anything first. Then: `Pause` to every app; `CallAudio{on}` to any app holding the
  playback PCM, which must answer `AudioReleased` within 250 ms or is killed (closing
  the fd is what frees the codec, `audio.rs`); then `SIGSTOP` to every app until the
  last call ends (`SIGCONT`, `Resume`). A stopped process faults no pages, so apps
  cause zero card I/O during a call.
- **In a call, card apps do not open** (drawer shows "after the call"); core screens
  (contacts, messages, dial pad) do. **Owner decision**: the alternative is to allow
  it and accept card reads during voice.
- **Low memory.** The core reads `/proc/meminfo` every 5 s (procfs, not the card).
  MemAvailable under 2 MB: `Quit` to background apps, oldest first, with a toast.
- **Notifications** from an app (`Notify`) land in the core's store and open the app
  with `arg` when chosen (for example the Claude conversation id).
- **devlink** becomes `wtui-apps devlink`, started at boot only while Settings >
  Developer has it on. Keys, screenshots, Home and `/notify` go to the core over a
  Unix socket `/run/wtui.sock` (tmpfs) speaking the same framing.

### 1.6 Card I/O that is not the UI

| Source today | Change |
|---|---|
| Agent voice takes: raw PCM to the card at 32 KB/s (`voice.rs`, 45 s max) | encode IMA ADPCM while recording (8 KB/s, the format already uploaded), keep it in RAM (<= 360 KB), write the file once at Stop |
| Recorder (long takes) | ADPCM on the fly, written in 64 KB blocks (one write per 8 s) |
| `flush` on the FAT mount (`rootfs/init`) | remove it; important saves already write-then-rename, add `fsync` to that one helper; `sync` on power-off, on screen-off and when a call ends |
| `phoned` log on the card (`PLOG`) | write to `/tmp`, copy to the card every 10 min and never while a call is up |
| wtui state saves (recents, drafts, wasm app data every 2 s) | one helper `cardq`: queue in RAM, write at most once a minute per file, at exit, and never during a call (messages and call log excepted: small, and losing them is worse) |
| music/audiobook reads | read 256 KB at a time (about once a minute at 40 kbit/s) instead of trickling; paused in calls anyway |
| card swap file as overflow after zram | not changed here; the measure of success for this whole section is that it stays unused (`cat /proc/swaps` during a soak) |

To validate: the kernel config names no I/O scheduler; the idle I/O class only has an
effect under BFQ (`CONFIG_IOSCHED_BFQ`), so either enable it or rely on `SIGSTOP` in
calls plus `nice`.

<a id="2-rune"></a>

## 2. Rune fully, not a reskin

### 2.1 Option A, wtui on the real Rune crates: not possible on this phone

Evidence from Rune's source (`maxmaster55/rune` at `10a3958`):

- **The renderer is wgpu.** `crates/rune/Cargo.toml` depends unconditionally on `wgpu`,
  `winit`, `parley`, `swash`, `skrifa`, `fontique`, `icu_properties`/`icu_segmenter`
  (compiled data), `image`, `blake3`, `arboard`; 96 of the crate's 902 source files
  name `wgpu::` types. The platforms are macOS, Win32, X11, Wayland and the web
  (`src/platform/`); there is no fbdev or DRM one.
- **Headless is GPU too.** `tooling/headless.rs` renders into `render::Offscreen`, a
  wgpu texture with buffer read-back, from a real adapter. On a PC without a GPU that
  adapter is lavapipe (LLVM). The phone has no GPU driver and no room for Mesa.
- **There is a CPU painter, `render/cpu_boot/`** (14 files, ~150 KB of source): it paints
  a frame's instance list into a BGRA8 buffer in 64 x 32 tiles, mirroring the shader,
  and refuses frames with blur, layers or effects (`NeedsGpu`). It exists to show a
  first frame before a GPU device is up (Win32, web). It is the one hook a framebuffer
  backend could use, but it lives inside the `rune` crate and takes that crate's
  instance stream, text atlases and runtime: it cannot be used without all of the above.
- **Size.** `examples/hello` (one switch): 30,954,376 B stripped on x86-64, xz
  9,515,720 B (release, default features, no LTO). LTO and trimmed features might
  halve it. The core ceiling is 1.6 MB; the card image and RAM cannot take 15 MB.
- **RAM.** Not measured (the release build has no `--snap`). By construction: 32-bit
  frame buffers, glyph and image atlas pages, shaping caches, ICU tables, TTF fonts
  shaped at run time. wtui's whole anonymous memory is 0.8 MB.
- **Fork cost.** A framebuffer backend means carrying a fork that feature-gates wgpu
  out of 96 files, adds a platform, and replaces the text stack; upstream takes no
  pull requests. `rune` pins toolchain 1.99.1; a clean build took 8 minutes.
- **`rune-kit`, `rune-fx`, `rune-light`** depend on `rune` or on wgpu directly:
  unusable for the same reason. `rune-fx`/`rune-light` effects (glow, lighting,
  blur) have no CPU form at 33 ms on a Cortex-A7.
- **Keypad focus.** Rune's focus (`runtime/input/focus.rs`) is Tab between groups and
  arrows inside a group, by role (`list`, `menu`, `grid`, ...). Usable as a model,
  but there is no Tab key here: it would need d-pad rules either way.

What is usable as real code: `rune-motion` (no dependencies; wtui already links it)
and `rune-taffy` (depends only on taffy).

### 2.2 Option B and the hybrids

| | A: real `rune` | Hybrid: B + `rune-taffy` + `rune-motion::Scene` | **B: native Rune layer (chosen)** |
|---|---|---|---|
| Size | ~31 MB per binary | +0.5 MB (measured: 365 KB + 138 KB, x86-64) in the core and in every app's touched pages | ~60 KB estimated; +14 KB for `Animated`, already paid |
| RAM | tens of MB | +~50 KB tables | negligible |
| Speed | CPU painter untested on ARM, 32-bit target | taffy re-layout per change, f32 | integer layout, today's 3 ms draw |
| Effort | fork + backend + text stack: months | layer + an adapter to `LayoutStore`'s commit API (needs a direct `taffy` dependency too: the prelude does not export `LayoutOutput`) | layer: ~1,500 lines |
| Fidelity to Rune | exact, minus blur/fx | same as B, CSS-grade layout | Rune's structure, tokens, kit specs and springs; no blur, no sub-pixel text, fixed font sizes |

`rune-taffy`'s extra power (CSS grid, block layout, intrinsic sizing, baselines) buys
nothing on a 240 x 320 keypad screen whose layouts are stacks, rows, an equal-column
grid and wrapped text. `Scene` (presence, layout animation, matched geometry) is the
part worth having; the layer implements the three behaviours the phone uses (enter,
exit, glide-to-new-frame) on `Animated` for a tenth of the code. Under the owner's rule
"reuse before building", this is the stated exception: the dependency costs more than
it is worth, by measurement, against a resident-core budget.

### 2.3 The native Rune layer (`src/rune/`)

"Fully Rune" then means screens are **written as Rune views**, not hand-drawn:

```rust
// a screen is state + a view; no draw code, no Anim fields, no focus arithmetic
impl View for Power {
    fn view(&self, cx: &Cx) -> El {
        let k = cx.kit();
        col().w_full().h_full().padding(k.pad).gap(k.gap).fill(k.c.bg_base)
            .child(kit::card(k).role("list").focus_group()
                .child(kit::row(k, ICON_POWER, "Power off").key("off").on_press(act(OFF, 0)))
                .child(kit::row(k, ICON_RESTART, "Restart").key("restart").on_press(act(RESTART, 0))))
    }
    fn on(&mut self, a: Act, cx: &mut Cx) -> Nav { /* state changes only */ }
    fn keys(&self, cx: &Cx) -> SoftKeys { /* labels */ }
}
```

Names follow Rune (`el`, `row`, `col`, `text`, `icon`, `spacer`, `grid`, `.key`,
`.role`, `.label`, `.focusable`, `.focus_group`, `.size`, `.w_full`, `.grow`, `.gap`,
`.padding`, `.items_center`, `.justify_between`, `.absolute`, `.fill`, `.radius`,
`.motion`, `.transition`, `.animate_layout`, `.on_press`, `.checked`), so a view reads
like one in Rune's README and a Rune example ports by hand almost line for line.

| File | Contract |
|---|---|
| `rune/el.rs` | `El`: a plain struct (kind, style, key, role, action, children). **Not generic**: handlers are `Act` values (`u32`: tag << 16 or argument), delivered to `View::on`. Rune uses closures over the state type; here that would compile the runtime once per screen (the `List::draw` lesson in docs/ui-and-apps.md, 2.8 KB x 40 screens). `canvas(id)` is a leaf the view paints itself (clock digits, mascot, a wasm app). |
| `rune/layout.rs` | Flex subset in integer pixels: row/col, gap, padding, fixed/auto/grow, min/max, align, justify, `grid(cols)` with equal columns, absolute children, one scrolling axis, text measured with `gfx::tw`/`ui::wrap_px`. `virtual_list(count, row_h, f)` builds only visible rows; `virtual_rows` for variable heights (chat). |
| `rune/tree.rs` | Retained nodes keyed like Rune (parent path + key, or index). Reconciles a new `El` tree: new key = enter, missing key = exit (stays drawn until its exit settles), same key = retarget. Per node only what it asked for: frame tracks (`Animated<f32>` x 4) for `.animate_layout`, opacity/scale for `.transition`, fill for `.motion` (OKLab, as `theme::Fade` does). `advance(dt) -> bool` so the loop still sleeps when nothing moves. Reduce-motion makes all of it jump. |
| `rune/focus.rs` | Focus is a key. D-pad moves spatially among focusables inside the innermost `focus_group`; the group's role sets the rule, taken from Rune's tables: `list`/`tree` Up/Down only and clamped, `menu` wraps, `grid` four-way clamped; leaving a group's edge moves to the nearest focusable outside. OK presses. The focused node is revealed (scroll glides on GLIDE). One shared highlight node glides between targets on SNAP (Rune's `focus_highlight`). |
| `rune/paint.rs` | Walks the laid-out tree into `gfx::Canvas` calls. No allocation per frame. |
| `rune/kit.rs`, `rune/kit/*.rs` | rune-kit's components by name, as functions returning `El`: `button`, `switch`, `segmented`, `card`, `list`/`row`, `badge`, `toast`, `dialog`, `menu` (the options sheet), `text_input`, `search`, `checkbox`, `radio`; phone-only: `app_tile`, `msg_bubble`, `keycap`, `key_button`. `Kit` carries rune-kit's token names (`c.bg_base`, `c.layer`, `c.border_base`, `c.text_base`, `c.text_muted`, `c.accent`, `c.border_focus`, `radius.xs..xl`, `motion.control/overlay/disclosure`), built from `Theme`. Sizes are the halved mock-up values already in `ui.rs`. `ui.rs` drawing functions become the paint routines behind these; nothing is drawn twice. |
| `rune/host.rs` | `ViewScreen(Box<dyn View>)` implements today's `Screen`, so views and legacy screens share one stack and migrate one at a time. `view()` runs after a key, tick or event that changed state, not per frame. |

Motion table (Rune's tokens, unchanged): focus highlight and controls SNAP; scroll and
page push GLIDE / GLIDE_EXIT; layout reflow SETTLE; entering nodes POP, leaving
SNAP_EXIT; sheets and toasts POP / POP_EXIT; theme change SETTLE.

Budget: the layer adds <= 60 KB to the armv7 core and keeps draw + layout under 6 ms
on the phone for a 12-tile grid mid-animation (today ~3 ms).

### 2.4 What the owner should decide

- **Accept B as the meaning of "Rune fully".** A is not a cost question; it does not
  fit the device. The loss against real Rune is blur, lighting and effects, sub-pixel
  and any-size text, and CSS grid.
- **How far to migrate.** New work (drawer, home, Claude) is written as views from
  the start (phases 4-7). Rewriting the other ~45 screens (~20,000 lines) as views is
  phase 8: mechanical for lists and settings pages, real work for call, terminal,
  files, media. It can stop at any batch; old and new screens coexist. Recommended:
  approve phases 0-7 now, decide phase 8 after seeing the drawer and Claude on the
  phone.

<a id="3-drawer"></a>

## 3. The app drawer

One screen, `apps/drawer.rs` (core), replaces `menu.rs` (grid), `allapps.rs` (list) and
the list half of `wapps.rs`. It is the first screen built as a Rune view.

### 3.1 Registry (`apps/registry.rs`, core)

One table replaces `home::ITEMS`, `home::open`, `allapps::APPS` and `menu`'s merging.

```rust
pub struct AppDef { pub id: &'static str, pub name: &'static str, pub keywords: &'static str,
                    pub icon: &'static [u8], pub section: Section, pub launch: Launch }
pub enum Launch { Core(fn(&Cx) -> Box<dyn Screen>), Card(&'static str /* wtui-apps id */) }
pub enum Section { Phone, Media, Tools, Apps, System }
pub struct Entry { pub id: String, pub name: String, pub icon: Icon, pub section: Section,
                   pub t9: Vec<u8> /* digit string per word of name + keywords */, pub how: How }
pub enum Icon { Mask(&'static [u8]), Letter(char, u8 /* TILE_HUES index from the id's hash */) }
pub enum How { Core(fn(&Cx) -> Box<dyn Screen>), Card(&'static str), Wasm(PathBuf) }
pub fn entries(cx: &Cx) -> Vec<Entry>   // built-ins + wasm index, built when the drawer opens
```

wasm apps appear beside built-ins (section Apps, letter icon, id `wasm:<stem>`). The
core has no wasmi, so names come from `<data>/wapps/index.tsv` (`path, mtime, size, id,
name`), written by `wtui-apps wasm --index`. A file missing from the index, or changed,
shows under its file name and triggers one background index run (not in a call).

State in `<data>/drawer.conf` (KEY=value, through `cardq`): `pinned=` ordered ids,
`recent=` last 6 launched, `view=grid|list`.

### 3.2 Layout at 240 x 320 (body 240 x 274)

```
 status bar (18)                         core chrome
 ┌──────────────────────────────────┐
 │ [abc] cla_            3 apps     │  search strip, 24 px: mode chip, typed letters, count
 │ Recent                           │  section label, 16 px (11 SemiBold, dim)
 │  [tile]    [tile]    [tile]      │  one row, the 3 latest
 │ Pinned                           │
 │  [tile]    [tile]    [tile]      │  3 columns, cell 76 x 62: 40 px squircle + 11 px label
 │ Phone                            │
 │  ...                             │  then Media, Tools, Apps, System
 └──────────────────────────────────┘
 Options        Open           Back    soft keys (26)
```

Four tile rows are visible. List view (`#`): 28 px rows, 20 px icon, name and keywords
line, 9 rows. Badges: unread on Messages, count on Alerts, a dot with the label on an
app running in the background (`Background{label}`), "card" greyed when the card is out.

### 3.3 Keys

| Key | Does |
|---|---|
| d-pad | spatial focus in the grid (`role("grid")`, clamped; Down past a section's last row enters the next section, same column); repeats while held |
| OK | open |
| 2-9 | T9 filter: each press adds a digit; an app matches when a word of its name or keywords starts with letters on those keys (`t9::key_of`). Names first, then keywords, recents first within each. Sections collapse to one "Results" grid; focus goes to the first; OK opens |
| right soft | clear the last digit while filtering, else Back |
| left soft, or long OK | Options sheet: Pin / Unpin, Move left / right (pinned), Jump to section, Grid / List, Remove (wasm apps on the card) |
| `*` | focus jumps to the next section |
| `#` | grid / list |
| 0, 1 | 0 clears the filter; 1 is unused (no letters) |
| green | call log (as on Home) |

From Home: Up, Down or the right soft key open the drawer; digits on Home still dial.

### 3.4 Home and the dock

Home keeps the clock, mascot and status card. The dock is the first three pinned apps
plus "Apps"; default pins Phone, Messages, Claude (Agent moves into Tools; **owner's
call**). Soft keys: Lock / Open / Apps.

### 3.5 Motion

- Open: the drawer rises 24 px and fades in on GLIDE over Home; close on GLIDE_EXIT.
- Focus: the shared highlight glides on SNAP; the focused tile's icon takes the accent.
- Scroll: GLIDE, driven by reveal-focused.
- Filter: tiles are keyed by app id, so those that stay glide to their new cells
  (SETTLE), new ones scale in from 0.9 (POP), dropped ones fade (SNAP_EXIT). At most
  the 12 visible tiles animate.
- Launch: the tile dips to 0.94 (SNAP), then the page pushes on GLIDE; a card app's
  placeholder is that same tile, centred, until its first frame.

<a id="4-claude"></a>

## 4. The Claude app

A chat with Claude over the Messages API, separate from Agent (which stays). It is a
card app: `wtui-apps claude [conversation-id]`, section Tools, pinned by default.

### 4.1 Modules (in `wtui-apps` only)

| File | Contract |
|---|---|
| `apps/claude.rs` | conversation list screen; setup card when there is no key |
| `apps/claude/conf.rs` | `<data>/claude.conf`, KEY=value like `agent.conf` |
| `apps/claude/api.rs` | pure: `body(&Conf, &[Msg]) -> String`, `Sse` parser, `Ev`, error mapping. No I/O |
| `apps/claude/store.rs` | conversations on the card, trimming |
| `apps/claude/worker.rs` | the one request thread and its state, retries |
| `apps/claude/chat.rs` | the chat view |

### 4.2 Configuration and the key

`claude.conf`: `api_key=` (required), `model=claude-opus-5-5`, `effort=low`,
`max_tokens=4096`, `history_kb=12`, `api_url=https://api.anthropic.com` (tests; plain
http accepted only for 127.0.0.1). The file is copied to the card or pushed over
devlink, as `agent.conf` is; a 100-character key is not typed on a keypad.

The key is never logged or shown: `Conf` has no `Debug`; error text is built from the
status and the API's `error.message` only; devlink's file service refuses
`claude.conf` and `agent.conf` as it already refuses `devlink.token` (`devsvc.rs`).
Options > Model offers Opus 5.5 (default), Sonnet 5.5, Haiku 5.5 and rewrites only the
`model=` line. The KEY=value read/modify/write now in `Cx::modem_conf` moves to one
shared helper used by all three files.

### 4.3 Request and stream

```
POST {api_url}/v1/messages
x-api-key: ...            anthropic-version: 2023-06-01
content-type: application/json
anthropic-beta: server-side-fallback-2026-07-01

{"model":"claude-opus-5-5","max_tokens":4096,"stream":true,
 "output_config":{"effort":"low"},"fallbacks":"default",
 "cache_control":{"type":"ephemeral"},
 "system":"You are Claude on a small keypad phone (240x320 screen, slow mobile data). Answer briefly, in plain text, in the user's language. No tables; code only when asked.",
 "messages":[{"role":"user","content":"..."},{"role":"assistant","content":"..."}, ...]}
```

No `thinking` field (adaptive, cannot be turned off on Opus 5.5; `effort` bounds it),
no assistant prefill, the last message is always the user's. Consecutive user turns
(after a failed reply) are joined into one. The body is built with `serde_json`.

**`net.rs` today cannot stream**: `exchange` reads to end of stream into one `Vec`
(4 MB cap) and only then parses. With `"stream": false` nothing arrives until the
whole answer is done, which can pass the 45 s read timeout. So the app needs one
additive entry point, to be added by whoever owns `net.rs` after the GPRS work lands:

```rust
pub struct Head { pub code: u16, pub retry_after: Option<u64> }
pub struct StreamErr { pub msg: String, pub head: Option<Head>, pub got: usize }
/// One request; the de-chunked body goes to `sink` as it arrives. `sink` returns
/// false to stop. Idle timeout 60 s (the API sends pings); the socket read timeout is
/// 5 s so a cancel is seen quickly. A non-2xx body is delivered the same way.
pub fn stream(method: &str, url: &str, headers: &[(&str, String)], body: &[u8],
              sink: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<Head, StreamErr>
```

Until it exists, `worker.rs` runs behind the same interface on `net::request` with
`"stream": false` (whole reply at once); the UI is identical apart from the typing.

`api::Sse::feed(&[u8]) -> Vec<Ev>` buffers to blank lines, reads `event:`/`data:`,
decodes with serde:

| SSE event | `Ev` | The app does |
|---|---|---|
| `message_start` | `Start{model}` | note the answering model (shown if the fallback changed it) |
| `content_block_start` | `Block{thinking: bool}` | |
| `content_block_delta` `thinking_delta` | `Thinking` | status "Thinking..."; the text is neither shown nor stored |
| `content_block_delta` `text_delta` | `Text(String)` | append to the live bubble |
| `message_delta` | `Stop{reason}` | see below |
| `message_stop` | `End` | finish the turn |
| `error` | `Error{kind, message}` | fail the turn (`overloaded_error` is retryable) |
| `ping`, unknown | none | ignored |

`stop_reason`: `end_turn` done. `max_tokens`: kept, marked "cut short", Options >
Continue sends the user turn "Please continue." `refusal`: the partial text is dropped,
a note bubble says "Claude declined to answer that.", and that exchange is left out of
later requests. Anything else: kept, with the reason under it. Stream ended without
`message_delta`: interrupted (4.5).

### 4.4 Worker state

```rust
pub enum Phase { Idle, Waiting /* no route */, Sending { kb: u32, try_n: u8 }, Thinking,
                 Writing, Done, Interrupted, Failed(Fail) }
pub struct Live { pub conv: String, pub phase: Phase, pub text: String, pub model: String, pub gen: u64 }
pub fn snapshot() -> Live;   pub fn generation() -> u64;
pub fn send(conv: &str, text: &str) -> Result<(), String>;   pub fn retry();   pub fn stop();
```

Same shape as `agent/store.rs` (one worker thread with a 256 KB stack, a mutex, a
generation counter the screen polls); the worker also wakes the app loop so new text is
drawn promptly, at most five redraws a second while writing. `Fail` and its wording
come from `agent/fail.rs`, reused.

While a reply is in flight the app holds `Background{on, "Claude is answering"}`: End
does not lose it; when it finishes off-screen the app posts `Notify{"Claude replied",
arg: conv}` and exits.

### 4.5 Flaky GPRS

| Situation | Behaviour |
|---|---|
| no default route (`net::data_route`) | `Waiting`; sends when the route watch (`net::link`) sees one; after 2 min `Failed("No data connection")` with Retry |
| failed before any response head (DNS, connect, TLS, write) | automatic: 3 more tries after 3, 10, 30 s |
| 429 / 529 / 5xx | automatic: wait `retry-after` or 5, 15, 45 s; then Retry by hand |
| 401, 403 | "The API key was not accepted: check claude.conf"; no retry |
| 400, 404 | the API's message; no retry. 413: halve the history once, resend |
| dropped mid-reply (head received) | keep what arrived, mark "Connection lost"; **no automatic retry** (it would pay for the prompt and answer again): Retry resends, Keep stores the part as the answer |
| user presses Stop | the sink returns false; the part is kept as cut short |

The Messages API cannot resume a reply; Retry always asks again from the last user turn.

### 4.6 Storage and limits

`<data>/claude/` on the card:

- `index.tsv`: `id, updated, model, n, title` (the first 40 characters of the first
  user turn); rewritten whole, write-then-rename.
- `<id>.jsonl`, id `YYYYMMDD-HHMMSS`: one line per message,
  `{"r":"u"|"a"|"n","t":"...","ts":1,"stop":"end_turn","model":"..."}` (`n` is the
  phone's own note). The user line is appended when sent, the assistant line once per
  finished turn: two small appends per exchange, none while text streams.

Limits: 50 conversations (the oldest is removed when the 51st starts, after a
confirm); a conversation file is compacted to its last 64 KB when it passes 96 KB;
only the open conversation is in memory; one reply is at most ~16 KB (4096 tokens);
wrapped lines are cached for the visible rows and the growing paragraph only.

What is sent: the newest turns within `history_kb` (default 12 KB, about 3,000
tokens; the uplink, not the model, is the limit: the status shows "Sending 9 KB").
When the history passes the budget the oldest turns are dropped down to half of it,
not one at a time, so the prefix stays byte-identical for several turns and the prompt
cache can hit. At this size the cache will often be under the model's minimum; it costs
nothing to ask. Options > "Long memory" sets 48 KB for Wi-Fi.

### 4.7 Screens

- **Conversations**: a kit card list, 30 px rows (title, then time and the last line,
  dim), "New chat" first. Soft keys Options / Open / Back. Options: New chat, Model,
  Delete, Delete all.
- **Chat**: `kit::msg_bubble` rows in a `virtual_rows` list (mine on the accent at
  the right, Claude's on a surface at the left, up to 200 px wide), a status chip
  under the last bubble ("Waiting for network", "Sending 9 KB", "Thinking...",
  "Writing..."), and the compose strip at the bottom (one line, grows to three).
  Digits type at once, as in Messages: multi-tap, `#` changes mode (abc / Abc / 123 /
  Arabic), `*` symbols. Up/Down scroll the transcript; it follows the reply unless
  the user scrolled up (then a "new text" pill). OK sends, or stops a reply in
  flight. Left soft: Options (Retry, Continue, Copy to Notes, New chat, Model). Right
  soft: delete a character, Back when empty.
- Text is plain: paragraphs, `- ` bullets, fenced blocks in the mono face; other
  Markdown is shown as written. Right-to-left paragraphs use the existing
  `tx_para`/`tx_dir` paths.
- The compose strip is one component, `kit::composer`, taken out of `msgs.rs` so
  Messages, Agent and Claude share it.

### 4.8 Voice

Not in this version, and not faked. Agent's voice path records and uploads audio to
GitHub for the cloud agent to transcribe (`agent/voice.rs`); the phone has no
speech-to-text and the Messages API does not take audio. Voice input needs a
transcription service the phone can POST a 8 KB/s ADPCM take to (for example an
endpoint on the owner's hub). **Owner decision** whether to add one; the recorder
(`voice::Rec`, with the RAM change in 1.6) is ready for it.

<a id="5-layout"></a>

## 5. Module layout

One Cargo package, a library and two binaries; the boundary is a feature, so a core
build fails to compile if it reaches into an app module.

```
os/linux/tui/Cargo.toml     [lib] wtui;  [[bin]] wtui (core);  [[bin]] wtui-apps (required-features = ["apps"])
                            features: apps = [rustls, webpki-roots, wasmi, weaver-rt, serde_json, png, jpeg-decoder,
                                              gif, flate2, miniz_oxide, nanomp3, lewton, libsonic]  (all optional deps)
src/lib.rs                  module list; app-side modules are #[cfg(feature = "apps")]
src/bin/wtui.rs             today's main.rs: the core loop
src/bin/wtui-apps.rs        argv[1] -> root Screen -> apphost::run
src/ipc.rs                  messages and framing (1.4), shared
src/launcher.rs             core: spawn, RemoteScreen, background set, call and memory policy
src/apphost.rs              apps: the Screen stack over ipc, Cx with the modem proxy
src/cardq.rs                batched card writes (1.6)
src/conf.rs                 KEY=value read / set-one-line (from Cx::modem_conf)
src/rune/{el,layout,tree,focus,paint,host}.rs, src/rune/kit.rs, src/rune/kit/*.rs
src/apps/registry.rs        core: the app table (3.1)
src/apps/drawer.rs          core: the drawer
src/apps/claude.rs, src/apps/claude/{conf,api,store,worker,chat}.rs      apps
removed: src/apps/menu.rs, src/apps/allapps.rs, rootfs/wtui-launch, the list in wapps.rs
scripts/wtui-size.sh        size and RSS report with the gates of section 7
scripts/claude-mock.py      a local Messages API for tests (normal, slow, drop, 529, refusal, max_tokens)
```

Build: `cargo build --release --bin wtui` (no default features) and
`cargo build --release --features apps --bin wtui-apps`. Note: the build script targets
`armv7-unknown-linux-gnueabihf` with `crt-static`.

<a id="6-phases"></a>

## 6. Phases

Each phase builds and passes its checks on its own. Suggested agent in brackets.

**0. Measure and guard** [implementer]
`scripts/wtui-size.sh`: per-crate and per-module size from an unstripped build (`nm -S
--size-sort`, grouped by path prefix), x86-64 and armv7; `--host` RSS at Home. Record
the baseline here. wasmi without the text format. List `initramfs.list` by size.
No behaviour change.

*Done (2026-11-20).* `scripts/wtui-size.sh [--check]` prints the table and gates the PC
number (`PC_GATE_BYTES`, now today's 6.51 MB; set it to 2400000 when phase 2 lands);
`--initramfs [LIST]` lists a list by size. wasmi now builds with `default-features =
false, features = ["std"]` in both `os/linux/tui/Cargo.toml` and the vendored
`weaver-rt` (features unify, so weaver-rt must not turn `wat` back on); nothing in wtui
parses `.wat` (grep: only a weaver-rt dev-test does).

**Baseline (2026-11-20, base `claude/drivers-takeover`)**

| What | Before | After wasmi without `wat` |
|---|---|---|
| x86-64 `size` text+data | 7,244,399 B | 6,501,679 B (-742,720) |
| armv7 text+data (*object file, see below*) | 5,641,900 B | 5,063,082 B (-578,818) |
| `wast` / `wasm_encoder` (x86-64 nm) | 438 / 60 KB | gone (0 symbols) |
| `wasmparser` / `wasmi` / `wasmi_ir` (x86-64 nm) | 260 / 450 / 56 KB | 260 / 449 / 56 KB |
| `--host --fake` at Home | VmRSS 6600 kB (anon 812, file 5788), 5 threads | VmRSS 6548 kB (anon 804, file 5744), 5 threads |

x86-64 by crate (KB, `nm -S`, after): wtui 1917, core 491, wasmi 449, rustls 319, std
287, wasmparser 260, alloc 146, jpeg_decoder 113, ring 89, serde_json 78, mascot_core
69, lewton 56, wasmi_ir 56, toml 56, nanomp3_core 53, webpki 42 (wast/wat gone; other/C
408). wtui by module: apps 861, gfx 290, devapi 126, devsvc 125, root 109, modem 77,
wasm 66, media 56, net 35, devlink 25, devrun 22. The armv7 table has the same shape
(wtui 1715, wasmi 471, core 452, std 300, rustls 293, wasmparser 232).

Not measured: **armv7 linked binary**. No `arm-linux-gnueabihf-gcc` on this machine, so
the script builds only the object (`--emit=obj`, ring's C/asm stubbed out, about 70 KB
of ring is missing and the object's `size` text includes `.ARM.exidx`); the linked
stripped file (6,389,060 B today per `docs/ui-and-apps.md`) and the real phone RSS are
still the owner's to take. Also, the x86 RSS file part is the whole mapped binary, not
the phone's resident set.

**`initramfs.list` by size.** The list is generated by `scripts/build-linux.sh` (not in
the repo), and this machine has no armhf cross compiler or card files, so the built
artefacts are missing; sizes of what could be seen:

| Size | File |
|---|---|
| 2,171,776 B | `/bin/wtui.xz` (RAM, from `docs/ui-and-apps.md`; goes away in phase 2) |
| 1,291,780 B | `/bin/busybox` (`tools/busybox-armhf`) |
| 592,896 B | `/lib/firmware/itel/wcn.bin` (only when `WCN_FW` is set; default `none`) |
| not built here | `/bin/t9keys` (small C), `/usr/share/weaveros/apps/*.wasm` (`os/linux/wapps`, none checked in), `/bin/wtui-launch` (849 B) |
| 6,718 / 4,836 / 3,148 / 1,826 B | `usbmode`, `init`, `net`, `getty-loop` |
| about 4.9 KB total | sample files under `/sdcard` (`os/sim/sdcard`) |
| 21 KB total | all of `os/linux/rootfs` scripts and configs (applets.txt 1,751 B; the applets are symlinks) |

So the RAM disk is about 3.5 MB of binaries (wtui.xz plus busybox) plus the wasm apps,
and `wtui.xz` is the only large item the design moves. Run `scripts/wtui-size.sh
--initramfs $OUT/initramfs.list` after a `build-linux.sh` for exact numbers.

**1. Split and hand-off** [deep-implementer]
lib + two bins + the `apps` feature; `ipc.rs`, `launcher.rs`, `apphost.rs`,
`RemoteScreen`; `Cx` built in both processes (modem proxy, status mirror). Move one
app end to end (Calculator). Everything else still compiles into the core for now.
Risks: `Cx` is a god object (list what each moved screen touches first); the lock-step
frame exchange must never block the core loop.

*As built (2026-11-20, branch `phase1-split`).* `src/lib.rs` (every module) with
`src/bin/wtui.rs` (the old `main.rs`) and `src/bin/wtui-apps.rs`; feature `apps` is on
by default so `cargo build`/`cargo test` make and test both, and the core is built
`--no-default-features --bin wtui` (`build-linux.sh`, `wtui-size.sh`), where
`apps::calc` does not exist. `build-linux.sh` puts `wtui-apps` on the card beside
`wtui`; the core finds it as `$WTUI_APPS_BIN`, beside its own binary, or
`/sdcard/.weaveros/bin/wtui-apps`. `ipc.rs`: the 1.4 messages except `Mascot`, `Open`,
`Background`, `KeepAwake`, `Clock` (left for their first users in phase 2); `Exit`
carries `home`; the length is `u32` (an SMS list can pass 64 KB), capped at 192 KB.
`launcher.rs`: the rules are a pure `Machine` (unit-tested), `Proc` runs them on a
process, `RemoteScreen` is the stack entry; `Screen` gained `poll` (top screen, every
turn) so an app's `Exit` or death acts within a frame. While visible, an app gets a
`Draw` per key, per animation frame, and every 250 ms (the tick core screens get), never
two outstanding; its rows are copied out of the memfd on `Frame` into the screen's own
buffer (no tearing). Limits: no `Ready` in 5 s, or no `Frame` 5 s after a `Draw` ->
`SIGKILL`, Home, toast; socket closed without `Exit` -> same ("stopped"); `Quit` ->
500 ms -> `SIGKILL`. Calls: `Pause` + `SIGSTOP` to every app; one holding the playback
PCM (seen in `/proc/PID/fd`) gets `CallAudio{on}` first, counts as a holder of
`audio::CALL_GATE` (so ATA/ATD waits for it) and is killed if `AudioReleased` is not
back in 250 ms; at the end `SIGCONT` + `Resume`; card apps do not open in a call. Apps
run at nice 5, idle I/O class, `oom_score_adj` 500, `PR_SET_PDEATHSIG`. `apphost.rs`
builds `Cx` with `Cx::new` (now shared) on a proxy `Modem` (requests to the core, whose
ids the core remaps; the snapshot mirrored from `Status`), a memory-only notification
store and, on the PC, no sound device; its header lists what each `Cx` field means in
an app (Calculator uses `t` only). `Cx::ext`/`run_external` are gone. Calculator is the
one app moved; it opens from Menu/All apps through `launcher::open`.
Checks: ipc round trip of every message and key, truncation/corruption, a close with
unread messages; `Machine` spawn/frame/key/pause-resume/audio/crash/hang/quit;
`tests/launch.rs` runs the core with `--host --fake`, opens Calculator, types `12*3o` and
compares the body with Calculator drawn in process, then End, Back, `SIGSTOP` + End
(Home at once, killed at 500 ms, reaped), `SIGKILL` (Home, "stopped"), and a fake call
(`SIGSTOP`, `SIGCONT`, typing again). PNGs of Menu, Calculator, `12+3=` and Back equal
the pre-split ones in the body. x86-64 text+data: core 7,195,285 B (was 7,075,879; the
launcher and ipc are ~23 KB, the rest is LTO inlining that moved with the lib/bin split;
gate raised to 7,200,000), `wtui-apps` 902,932 B. Not done: transitions inside an app's
own stack (it switches screens without the slide), low-memory policy, a `Pause` hook in
`Screen`.

*Moving the next app (checklist for phase 2).* (1) List the `Cx` fields the screen and
everything it pushes touch against the table in `apphost.rs`; anything in the "NOT
shared" rows needs its message first. (2) `#[cfg(feature = "apps")]` on its module in
`apps/mod.rs`; fix what the core build (`cargo build --no-default-features --bin
wtui`) then reports. (3) An `AppInfo` and a `make` arm in `apps/card.rs`. (4) Its
launcher entry calls `launcher::open(cx, &card::X)`. (5) If it plays sound, it must
answer `CallAudio` (apphost does it for the in-process player; check streams). (6) If it
keeps running without the screen (music), implement `Background` first. (7) A step in
`tests/launch.rs` or a `wtui-pc.sh` run, PNGs before and after.

**2. Empty the core** [implementer, deep-implementer for 2c-2d]
Move apps in batches, each batch a commit: (a) tools: calendar, notes, units, world
clock, games, torch, clock UI, reader; (b) settings and its pages (prefs/look/clock
messages); (c) media: music, audiobooks, radio, recorder, files and viewers
(`Background`, `CallAudio`); (d) network: browser, agent (its store becomes the app's
background work), terminal; (e) the wasm host and the index; (f) devlink as a service
with `/run/wtui.sock`. Then turn the feature boundary on for the core, switch
`build-linux.sh` to the initramfs core + card `wtui-apps`, add `mlockall`, delete
`wtui-launch`. Risk: the codec hand-over on answering a call (250 ms rule).

*As built (2026-11-20, branch `phase2-core`; commits 2a, 2b, 2c, 2d, 2f, 2e in that
order, then settings and the image).* Every app in `apps::card` runs as `wtui-apps <id>
[arg]`: Calculator, Calendar, Notes, Converter, World clock, Games, Torch, Clock,
Reader, Settings (all its pages), SIM tools, Network, Music, Audiobooks, FM radio,
Recorder, Files (and viewers), Browser, Agent, Terminal, Claude, the wasm list
(`wapps`) and one wasm file (`wasm FILE`, a process per file). The core keeps lock,
Home and dock, Menu/All apps (the launcher until the drawer), dialler, call and in-call,
call log, contacts, messages, Alerts, Power, emergency dialler (`apps/emergency.rs`),
the SIM choice (`apps/sims.rs`, a Rune view), the alarm/timer ringing
(`apps/alarm.rs`), modem, notifications, sound, the Rune layer, mascot. Protocol 2
(`ipc.rs`): `Status` carries the clock (CLOCK_MONOTONIC ms, `app::mono_ms`) and apps
answer `Clock`; `Mascot`; `Open{target,arg}` (`apps/route.rs`, `Cx::open`: dial, call,
sms, calllog, contacts, alerts, power, lock, app); `Background{on,label,playing}` with
`Shown(bool)` to detach and re-attach (Home keeps the process, opening the app again
re-attaches it, an app whose work ends exits by itself; Home's status card and the
status bar's note show it); `Media` for the headset button; `Dev`/`DevAnswer` for
services. `KeepAwake` was not added: no screen asks to keep the screen on. Background
work: Music/Audiobooks/Files while a track or book is playing or paused, FM while on
air (Back stops it, Home keeps it), Claude while a reply is in flight, Agent while
requests are with the cloud agent (its store starts with the app: pending requests
resume when Agent or Terminal opens, no longer at boot). Calls: the media player's PCM
counts in `audio::CALL_GATE` from before it opens until it is drained and closed
(`media::Gated`, counted before the call check), so `AudioReleased` means the PCM is
closed; a capture PCM also gets `CallAudio`; `Pause` pauses players and stops
recordings. The Terminal keeps red (`Kind::Term` from `Ready`). devlink is `wtui-apps
devlink KEYS`, started by the core while Settings > Developer > Agent link (new pref
`devlink`, default on) is on and the card is there, connected to `/run/wtui.sock`;
what only the core can do it asks with `Dev` (Home, the owner call, the screen, Run,
in-call controls and state, tone, buzz; `devreq.rs` answers in hand-written JSON).
`wtui play` is `wtui-apps play`. The wasm index is `apps/wasmidx.rs`
(`<data>/wapps/index.tsv`), written by `wtui-apps wasm --index [DATA]` and after each
scan of the Apps list. The core reads settings.toml with `prefs.rs` (toml + serde, same
file rules) instead of weaver-settings, which merges through serde_json. App-only
crates are optional deps of the `apps` feature. Image: `/bin/wtui` uncompressed in the
initramfs (`wtui.xz`, `wtui-launch` gone; `MALLOC_ARENA_MAX=1` moved to getty-loop;
usbmode restarts the core by its `--data`), `wtui-apps` on the card; the core calls
`mlockall(MCL_CURRENT|MCL_FUTURE|MCL_ONFAULT)` (plain flags, then unlocked, as
fallbacks, logged) and sets `oom_score_adj` -500. Measured on the PC: core x86-64
text+data 2,346,789 B (gate now 2,400,000), no `serde_json`/`rustls`/`ring`/`wasmi`/
`jpeg_decoder`/`nanomp3` symbols; wtui-apps 7,046,591 B; core `--host` at Home RssAnon
700 kB, 4 threads (main, modem, sound, and the one-off mascot bench for its first ~25 s
on a fresh data dir), with Calculator open 844 kB; armv7 core object 1,980,327 B
text+data, its code and data linked without libc 1,980,088 B, xz `--arm` 747,316 B
(glibc static not included: no cross linker here). strace, 30 s idle then a fake call:
idle writes only `mascot-bench.txt` (once per binary); the call writes `calls.txt` and
`notifs.txt` (phase 3's `cardq`). Tests: launch.rs opens one app of each batch (Clock's
stopwatch kept in the core, Settings, Music playing through Home and a call and
re-attached, Claude from the dock, devlink's routes through the core, a wasm app from
devlink and the index). Not done: the low-memory policy, `KeepAwake`, transitions
inside an app's own stack; the wasm list (`wapps`) is not reachable from the Menu (it
never was: Menu leaves out the "Apps" item; the drawer will list the index).

**3. Card I/O policy** [implementer]
`cardq`; voice takes and Recorder in ADPCM from RAM; `flush` off with `fsync` in the
save helper and the three `sync` points; phoned log to `/tmp` with batched copies;
`SIGSTOP` in calls; "after the call" in the launcher.

*As built (2026-11-20, branch `claude/phase3-cardio`).* `src/cardq.rs`: one queue per process
(the core and each `wtui-apps`), `put` (temp file `NAME.cq~`, `sync_all`, rename) /
`append` (`sync_all`) / `remove` / `read_to_string` (reads see what is queued), with
`When::Now` (written at once when no call is up, else at the first `tick` after it) and
`When::Lazy` (first write goes through, later ones at most once a minute per file).
Writes to one file coalesce; the queue holds at most 256 KB (a full queue drops the
oldest lazy entry first, else refuses the write). The core calls `set_call(!calls.is_empty())`
and `tick()` every loop turn (ringing counts as a call), so a held write goes out the turn
after the call ends, followed by one `sync(2)`; apps get the same from `Status`/`Pause`/`Resume`,
wake at least every 5 s while something waits, and flush on the way out. The core also
flushes+syncs at screen-off, on SIGTERM/SIGINT (`usbmode`'s `killall wtui`) and before
Restart/Power off (whose shell already syncs). Routed through it: calls.txt, notifs.txt,
the message store `sms.txt` (`store_add`: while a call holds it the append is only in RAM,
so it answers `WouldBlock` and the SIM copy is not deleted until a later poll finds it on the
card), sms_drafts, the mascot bench, settings.toml (`prefs.rs`), theme.conf, calls.conf
(`incall.rs`), modem.conf, the Wi-Fi flag, alarm.txt, events.txt, radio.txt, reader
positions. Not routed: what only runs in apps that a call stops (notes, files, wasm app
data, Claude and Agent stores, devlink uploads, the wasm `mic`), which keep their own
atomic writes. `flush` is gone from the `/sdcard` mount in `rootfs/init` and `rootfs/usbmode`
(`scripts/fixcard.sh` and modem/README.md still name it for a rescue mount). The three sync
points are call end, screen off and power off/exit, plus the per-file fsync in the helper.
Voice takes and the Recorder are encoded while recording (`src/adpcm.rs`, a streaming
encoder byte-identical to the old `adpcm_wav`; `apps/mic.rs` `TakeSink`): an Agent/Terminal
take stays in RAM (<= 360 KB for 45 s, a 1 MB cap) and is levelled (`normalize`, re-encoded only
when the gain is over 1.2x) and written once through cardq at Stop; Recorder files go out in
64 KB pieces (one write per 8 s) with the header fixed at the end. Takes are IMA ADPCM WAV on
the card now (Recorder lists their length from the fact chunk), the Agent uploads the take as
it is, and the media player decodes format 0x11 (also fixing the WAV reader's start offset after
the header parse). `SIGSTOP`/`Pause`/`Resume` and "<app> opens after the call" were checked in
the launcher and its tests, unchanged. Checks: `cardq` unit tests (held in a call, flushed
after, once a minute for lazy files, temp+rename and a failed write, the 256 KB bound,
remove/append order, retry); ADPCM stream encoder equal to `adpcm_wav` for any cut, equal to
the old encoder's bytes, SNR > 20 dB, the player's decode and seek; `tests/cardcall.rs` runs the
core under strace with a fake incoming call (`data/fake-ring`), rejects it with the call log and
the missed-call notification made while it is up, and finds no file call under `--data` between
the "call up" and "call over" lines (WTUI_DEBUG=1 prints them to the same trace) and the two
files written right after. Not done: phoned's log (that script is changed elsewhere; it should
write to /tmp and copy to the card every 10 min, never while a call is up, and on `stop`);
`devapi/mic.rs` (wasm apps) still streams PCM; no BFQ/ionice work; the music/audiobook 256 KB
read-ahead is not changed; the on-phone `dsp assert` soak is the owner's.

**4. The Rune layer** [deep-implementer]
`src/rune/*` with unit tests; `ViewScreen`; `ui.rs` functions become kit paint
routines. Port Power and Alerts as the proof.

*As built (2026-11-20, branch `phase4-rune-layer`).* `src/rune/{el,layout,tree,focus,paint,kit,host}.rs`
as in 2.3, with the owner's choice of section 0: `layout.rs` commits the flattened
tree to `rune-taffy`'s `LayoutStore` (keyed by path id, so unchanged subtrees keep
their cache) and measures leaves through a direct `taffy` 0.15 dependency, then
snaps each edge to whole pixels; `tree.rs` reconciles keyed nodes into
`rune-motion::Scene` (enter, exit drawn as a "ghost" subtree until the scene
reports it gone, `set_frame` retarget, `match_geometry`, the focus highlight as one
more node, switch/segment values as a custom prop). Colours stay token names until
paint, so a theme glide needs no new view. Kit components paint with the `ui.rs`
routines (`surface_c`, `label`, `switch`, `segmented`, `gauge`, `badge`, `pill`,
`button`, `key_button`, `keycap`, `tile`, `msg_bubble`, `bubble`, `avatar`,
`focus_row`, `tile_ring`); `toast`, `dialog`, `menu`, `text_input`, `search`,
`checkbox`, `radio` and `virtual_list` are left for the phases that need them.
Power and Alerts are views (`apps/power.rs`, `apps/notifs.rs`); their PNGs equal the
old ones in Rune dark and light (only the empty state's animated mascot differs).
Not as designed: focus is known by the element's key (unique per view), not its
path; reveal-on-focus works in pixels (a focused row's height of context), so a
scrolled list can stop up to one partial row away from where `ui::List` stopped.
x86-64 `size`: text+data +575 KB (7,244,183 -> 7,818,847).

**5. Drawer and Home** [ui-engineer]
`registry.rs`, `drawer.rs`, the dock from pins, the wasm index in the list; remove
`menu.rs`, `allapps.rs`.

*As built (2026-11-21, branch `claude/phase5-drawer`).* `apps/registry.rs` is the one
table (3.1): core screens (Phone, Messages, Contacts, History = the call log, Alerts,
Power) and every card app of `apps::card` (name and icon from its `AppInfo`), each with
search words and a section, plus the wasm apps: the index's names, and files in the app
folders it does not know (or that changed) under their file names, which starts one
`wtui-apps wasm --index` run (not in a call, once per set of files; the drawer reloads
when it ends). `Entry::open` pushes a core screen or calls `launcher::open`/`open_with`.
`apps/drawer.rs` is a Rune view: a search strip, then Recent (3 latest), Pinned, Phone,
Media, Tools, Apps (wasm, letter tiles on the theme's tile hues), System as 3-column
`grid` focus groups (tiles 40 px in 76 x 62 cells, the ring glides on SNAP, Down past a
group's last row enters the next by geometry), or as grouped lists (`#`, 30 px rows,
icon square, name, search words). T9 as designed: `252` leaves Claude, `225` Calculator
and Calendar with the one opened last first (unit-tested); the strip shows the letters
of the first hit ("Cla"), the keys and the count; the groups become one "Results" grid
whose cells pop in (scale 0.9 + fade, POP/SNAP_EXIT) and glide to new cells (SETTLE);
focus goes to the first; right soft deletes a key, 0 (or holding right soft) clears, `*`
jumps to the next group, green opens the call log. OK opens on release, so holding OK
(or the left soft key) opens Options: Pin / Unpin (with "on the Home dock" / "from the
dock" when it changes the dock), Move left / right among the pins, Jump to group, Show as
list / grid, Remove from card (wasm files outside the image, behind a dialog; the index
line goes stale with the file). Closing a sheet gives the focus back to its tile. A
launch puts the app first in Recent and clears the search. Badges: unread SMS on
Messages, unread alerts on Alerts, a dot on a card app working in the background (its
label in list view). Card apps are greyed with "No memory card: card apps are off" when
`wtui-apps` is not found (`WTUI_APPS_BIN` naming a missing file now means that on a PC),
and during a call ("In a call: card apps open after it", the owner's rule); OK says why.
`drawer.conf` (`pinned=`, `recent=` 6, `view=`) is read once into a cache and written
(write-then-rename) when it changes, never in a call (written by the next tick after
it). Home is now a view too (same look, the clock canvas-free, the mascot a `canvas`):
its dock is the first three pins plus Apps (`menubar`, Left/Right wrap), so pinning or
moving an app changes the dock; Up, Down and right soft open the drawer. The drawer
rises 24 px and fades in over Home on the shell's GLIDE (`Screen::rises`, the riser drawn
into a canvas kept only while it moves, opacity ahead of its travel; reduce motion jumps).
`menu.rs` and `allapps.rs` are gone; `tests/launch.rs` opens apps from Home's drawer with
`drawer::keys_for(name)` (the shortest T9 keys that put the app first).

Size: the first build put the core at 2,468,661 B, over the PC gate. Fixed in the layer
and the drawer: the element constructors, `child`/`maybe` and the text setters are not
inlined (each inlined call copied a whole default element; the drawer's view was 29 KB),
the drawer state is one non-generic cache with a `dyn` update, short lists use an
insertion sort (`registry::small_sort`) instead of a `slice::sort` per type, the two
sheets share one `menu` instantiation, `Inbox`/`Contacts`/`CallLog::new` are built in one
place. Now core x86-64 text+data **2,392,889 B** (base 2,346,789: **+46,100 B**, gate
2,400,000 ok), `wtui-apps` 7,000,039 B; `--host` at Home RssAnon 792 kB, 4 threads. PC
frames while filtering: draw 0.2-0.8 ms, the drawer's view build + layout 0.1-0.75 ms
(107 nodes for the whole drawer, 15-27 for results). Tests: 211 lib (registry, T9 order,
pins/recents persistence and the in-call hold, grid focus, the dock) + 10 launch;
`--no-default-features --lib` 121.

Screens (PC, `wtui-pc.sh`; dark, then Rune light):

| | |
|---|---|
| Home, drawer, `252`, `225` after opening Calendar | ![](img/phase5/home.png) ![](img/phase5/drawer.png) ![](img/phase5/search-252.png) ![](img/phase5/search-225.png) |
| list, Options, pinned Music, the dock after moving it | ![](img/phase5/list.png) ![](img/phase5/options.png) ![](img/phase5/pinned.png) ![](img/phase5/home-pinned.png) |
| no memory card (grid, list), wasm apps, remove, mid-rise | ![](img/phase5/nocard.png) ![](img/phase5/nocard-list.png) ![](img/phase5/wasm.png) ![](img/phase5/remove.png) ![](img/phase5/rise.png) |
| light | ![](img/phase5/home-light.png) ![](img/phase5/drawer-light.png) ![](img/phase5/search-252-light.png) ![](img/phase5/search-225-light.png) ![](img/phase5/list-light.png) ![](img/phase5/options-light.png) |
| light | ![](img/phase5/pinned-light.png) ![](img/phase5/home-pinned-light.png) ![](img/phase5/nocard-light.png) ![](img/phase5/nocard-list-light.png) ![](img/phase5/wasm-light.png) ![](img/phase5/remove-light.png) |

Not as designed: the launch dip (tile to 0.94 before the push) is not there (the push
starts at once); the focus ring glides to a results tile's new cell, not along with it;
no `cardq` yet (phase 3), so the conf is written per change; the call log is named
"History" and no search word starts with "call" or "alarm" (`225` and `252` would find
more); the wasm list app (`wapps`) stays a card app but is not in the drawer (the drawer
lists the wasm apps itself); the phone was not run.

*Core trim (2026-11-21, branch `core-trim`).* Phases 3 and 5 left the core over the
PC gate; three cuts, no feature or behaviour lost:

| | before (`ad786fe`) | after |
|---|---|---|
| x86-64 core `size` text+data | 2,409,963 B | **2,049,115 B** (gate now 2,050,000) |
| settings: `settings.conf` (`key=value`, `prefs.rs`), no toml or serde in the core | | -219,552 B |
| one shared index sort (`sort.rs`) instead of a `slice::sort` per element type | | -27,096 B |
| font atlases deflated by `build.rs`, a face inflated on first draw (`gfx::Atlas`) | | -114,200 B |
| armv7 core object (`wtui-size.sh`, no cross linker) | 2,040,083 B | 1,724,397 B (-315,686) |
| armv7 static binary, estimate (image 2,714,392 B minus the object's drop) | 2,714,392 B | ~2.40 MB |
| `--host` at Home: VmRSS / RssAnon | 5,252 / 796 kB | 4,932 / 808 kB |

`settings.toml` (weaver-settings, toml + serde) is read once when `settings.conf` is
missing, written as `settings.conf` and removed; strings escape `\` and line breaks.
serde stays for the card apps (devlink's `/settings`, the Claude store). PC screenshots
of Home, the drawer, `252`, Messages (Arabic) and the call screens match the old ones
pixel for pixel but for the clock and the mascot's phase; frame times are unchanged
(draw 0.4-1.1 ms either way). Left: std's backtrace symbolizer (gimli, addr2line,
rustc-demangle, std's miniz: ~170 KB x86-64) is linked by the default panic hook and
goes only with `-Zbuild-std` (nightly or `RUSTC_BOOTSTRAP`); `opt-level = "s"` for the
core would take ~310 KB more but drew frames ~25 % slower on the PC; the armv7 estimate
is still over the 2.1 MB ceiling because static glibc and the unwinder add ~0.67 MB
(measure with the cross linker).

**6. Claude, no UI** [implementer]
`conf`, `api` (body, SSE, errors), `store`, `worker` on the interface of 4.3;
`scripts/claude-mock.py`; `net::stream` if the net.rs work has landed, else the
non-streaming path.

**7. Claude screens** [ui-engineer]
List, chat, options, setup card; `kit::composer` out of `msgs.rs`; registry entry,
icon (`sparkles` in `build.rs`), default pin.

*As built (2026-11-20, branch `phase7-claude-ui`).* Both screens are Rune views.
`apps/claude.rs`: the setup card while `Conf::load` fails (the `api_key=sk-ant-…`
line's shape, the file's path, "never shown here"; a file that is there but wrong
shows its error, never the key; OK checks again), else a `kit::list` with "New
chat" first and the conversations newest first (title, time, model · count, "Claude
is answering…" on the live one), the mascot empty state when there are none, and
Options (New chat, Model, Delete chat, Delete all, the last two behind a dialog and
refused while that chat is answering). `apps/claude/chat.rs`: bubbles in a scroll
box held from its end (`El::scroll_from_end`, a new layer feature: 0 follows the
reply as it grows, Up/Down move it, `Vx::scroll_room` clamps), the live reply keyed
as the stored one will be so it does not blink when it lands, a status chip
(`tail()`: waiting for data, "Sending 9 KB…", "<why> · again in 8 s" from the new
`Live::again`, Thinking, Writing), notes for refusal and failures, Keep/Retry after
an interruption, "New text ↓" when scrolled up, reply meta (cut short, stopped,
connection lost, a fallback model), fenced code in an inset and `- ` bullets as
dots. OK sends or stops; Options: Retry, Continue, Copy reply to Notes, Model, New
chat, Delete; a 51st chat, which would remove the oldest, asks first. Kit
additions: `kit::composer` (state, keys, look and paint in one place; Messages
paints it from its legacy `draw`, one line as before, Claude grows it to three),
`kit::menu`/`menu_item` (options sheet rising over a fading scrim), `kit::dialog`/
`dialog_button`, `kit::radio`, `button_with`, `El::inert` (what is under an
overlay), right-to-left wrapped text in `paint`, comps get their opacity. The
dock is Phone, Messages, Claude, Apps; Claude is in the Menu grid too (no drawer
yet). A reply that ends while its chat is not open posts an Alerts entry that opens
it. Not as designed: no `virtual_rows` (the last 40 messages are laid out); the
view polls the worker on the 4 Hz tick instead of a waker; "Long memory" and
voice are not there. `scripts/claude-mock.py` also takes "mock NAME" (a keypad
cannot type ':').

**8. Migrate the remaining screens to views** [implementer, in batches; owner go-ahead]
Core first (lock, dial, call log, contacts, messages, call), then the apps.

Order rationale: 0-3 are the modem-stability work and come first; 4 is needed by 5 and
7; 6 is independent of 4-5 and can run beside them.

<a id="7-checks"></a>

## 7. Acceptance checks on the PC

Run from `os/linux/tui`. Host tests: `cargo test` (the owner's NixOS machine needs
`RUSTFLAGS="-Clinker-features=-lld"`), and `cargo test --features apps` once the split
exists. Screens: `scripts/wtui-pc.sh target/release/wtui OUT steps.txt` (it runs
`wtui --fbout --keys --fake --host`); look at the PNGs.

| Phase | Check |
|---|---|
| 0 | `scripts/wtui-size.sh` prints the table; no `wast::`, `wat::` symbols in the binary; tests still pass |
| 1 | ipc round-trip test for every message; `wtui-pc.sh` opens Calculator, types `12+3=`, PNG equals the pre-split one; `kill -STOP` the app: Home key still returns Home within a frame and the app is reaped; after exit `pgrep wtui-apps` is empty |
| 2 | gate in `wtui-size.sh`: core x86-64 text+data <= 1.9 MB, and `nm` finds no `rustls`, `ring`, `wasmi`, `serde_json`, `jpeg_decoder`, `nanomp3` symbols in `wtui`; `--host` at Home: RssAnon <= 1.2 MB, threads <= 3; `strace -f -e trace=openat,write,fsync -p <core>` for 60 s idle plus a fake incoming call (`--fake`) shows no path under `--data`; every app in the drawer opens and closes (scripted steps), fake call during Music: the app answers `AudioReleased` or is killed within 250 ms (test with a stub app that ignores it) |
| 2, cold start | drop the file from cache (`dd of=wtui-apps oflag=nocache conv=notrunc,fdatasync count=0`), launch an app, read the binary's `Rss` in `/proc/<pid>/smaps` at first frame: <= 600 KB for Calculator, recorded for the others |
| 3 | unit tests: `cardq` coalesces and holds writes while "in call"; ADPCM stream encoder equals `adpcm_wav` on the same samples; strace during a fake call shows no write under `--data` from any wtui process |
| 4 | unit tests: layout (row/col/grid/absolute/grow/wrap), reconcile (enter, exit kept until settled, retarget), focus tables per role, reveal-on-focus, "nothing animating -> `advance` false"; Power and Alerts PNGs equal the old ones within the highlight |
| 5 | steps: Home `d` opens the drawer; `252` (c-l-a) leaves Claude, `225` (c-a-l) leaves Calculator and Calendar with the more recent first; `o` opens; `]` clears; pin/unpin survives a restart; a `.wasm` in `WTUI_APPS` appears after one index run; PNGs in dark and light; `every_combination_reads` still passes; frame log (`WTUI_DEBUG=1`) shows draw <= 1 ms on the PC during a filter |
| 6 | SSE parser fed a recorded stream split at every byte offset gives the same events; body golden test (headers and JSON exactly as 4.3, no `thinking`, last role user); trimming keeps a stable prefix across 5 turns; `stop_reason` table; 401 error text and the log never contain the key; against `claude-mock.py`: normal, 529-then-ok, drop mid-stream (Interrupted, no second request seen by the mock), refusal, max_tokens |
| 7 | steps with `api_url` on the mock: setup card without a key; new chat, type, send, PNGs at "Sending", "Writing", done; End during a reply then a notification arrives and opens the conversation; restart shows the stored chat |
| 8 | per batch: PNGs before/after, tests, the size gate |

On the phone (owner, after 2 and 3): `cat /proc/<wtui>/status` (VmRSS, VmSwap 0),
`cat /proc/swaps` (card swap unused) and the `dsp assert` count over a `scripts/soak.sh`
night against the 11-15 log; cold and warm start times of three apps; a call arriving
while Music plays.

<a id="8-open"></a>

## 8. Open questions and things to validate

- armv7 sizes: every size here is x86-64 except today's totals. Phase 0 measures the
  real ones; the 1.6 MB ceiling is the gate, the split of it is an estimate.
- Is the initramfs rootfs tmpfs or ramfs on this kernel, and does `mlockall` of a
  ~3 MB process hold with mocord running (it was fatal for mocord at 35 MB)?
- I/O priority: enable BFQ or not (1.6).
- Which `modem::Event` variants app-side screens need (Settings pages, SIM tools);
  whether SIM tools and Call settings are small enough to stay in the core instead.
- wasmi 0.47's feature for the text format, and whether weaver-rt needs it.
- The mascot is 70 KB of code and the main draw cost; it stays in the core as the
  face of the phone. If the core misses its budget it is the first candidate to trim
  (flat renderer only).
- Model minimum for prompt caching on Opus 5.5, and the `retry-after` header on 429.
- Owner decisions: 2.4, 1.5 (card apps during a call), 3.4 (dock), 4.8 (voice).
