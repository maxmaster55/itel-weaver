# WeaverOS apps and the voice app builder

As of 2026-11-10. The owner asked for a phone where you say what app you
want and an agent builds and installs it. This is the first working form.

## How it fits together

```
 you speak/type ──> itel hub /build (Render) ──> Claude writes a .wapp
                                │                       │
                                │   weave.py compiles + test-runs it,
                                │   errors go back to Claude (≤4 tries)
                                ▼
                     Download name.wapp ──> SD card /apps ──> Apps on the phone
```

- **Apps are data, not firmware.** An app is one Weave source file
  (`.wapp`): a small JavaScript-like language made for this phone and for
  an agent to write in one go. Installing is copying a file; no reflash.
- **Two implementations of one spec.** The phone runs apps with a
  tree-walking interpreter in `os/shell/src/script/` (no_std, bounded:
  step budget per call, 32-deep calls, nesting limit, list/text caps).
  The hub checks apps with `apps/itel-hub/weave.py`. Both test suites run
  `apps/weave/tests/conformance.wapp` (expected output in
  `conformance.txt`), the 20 cases in `errors.txt`, and the example apps,
  so a change to one implementation that is not made in the other fails a
  test.
- **The spec is the agent's prompt.** `apps/itel-hub/weave_spec.md` is
  both the language reference and what the builder sends Claude. A Sonnet
  agent given only that file wrote six apps (quiz, tasks, breakout,
  calculator, pomodoro, habits; in `apps/weave/more/`) that all passed the
  checker first time and run in the simulator.

## On the phone

- Launcher tile **Apps** (replaced Battery, which is in Settings). It lists
  `/sdcard/apps/*.wapp` (`Platform::apps_dir`; the simulator uses `/apps`
  under its card folder) and six built-ins (`apps/weave/*.wapp`: tip
  calculator, snake, notes, stopwatch, dice, converter). An installed file
  with a built-in's name replaces it. `*` rescans the card.
- `screens/apps.rs`: `AppRun` compiles the app, runs its setup, then calls
  `draw()` every frame, `key(k)` per key, `tick(dt)` if defined, and
  `on_text` after a `prompt`. Errors show an "App stopped" screen with the
  line number and are logged.
- Saved data: `<apps dir>/.data/<file name>.json`, written at most every
  2 s and when leaving the app.
- Agent screen (`screens/agent.rs`): type the app you want, Build. With a
  data link (hosted build, docs/35) it asks the hub's password once
  (`POST /api/login`, the key it gets back is kept as `hub_key` in
  settings), sends the request (`POST /api/build`), asks every 4 s
  (`GET /api/app`), and writes the finished app to the apps folder as
  `<slug>.wapp` (`-2`, `-3` ... next to an app of the same name; nothing is
  overwritten). OK then opens it. A 401 asks for the password again; a
  certificate the phone cannot check needs a second OK ("Trust"). Without
  a data link it says so and points to the hub's web page and the SD card.
  `*` opens Apps.
- Simulator: `WOS_SIM_NET=1 WOS_SIM_HUB=http://127.0.0.1:PORT` points the
  Agent at a local hub.

## What is missing

- **Install from the phone itself** works only in the hosted build (stock
  kernel kept as radio firmware, docs/35). WeaverOS-only has no data link.
  Not device-tested yet. "Change it" for an installed app is not on the
  phone yet (the hub has it at `/build`).
- **Dictation on the phone** needs a microphone driver (same thread) and
  then speech-to-text on the server (the hub would accept audio and use a
  speech API). Until then, dictate on any browser with a mic.
- Apps cannot use the network, files, camera or radio; only what
  `weave_spec.md` lists.
