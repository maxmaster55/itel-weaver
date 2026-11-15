# WeaverOS wasm apps

The old watch-era apps that used to ship here (notes, files, music, sysinfo,
terminal, diag, face, hello) were removed on 2026-11-14: wtui has native
versions of all of them, and the RAM disk keeps every bundled file in RAM.

Apps now come from the SD card (`/sdcard/apps`): built with the template in
`src/template` (`scripts/wapp-new.sh`, `scripts/wapp-build.sh`), pushed with
`scripts/wapp-push.sh` or devlink, or delivered by the phone agent
(docs/57-phone-agent.md). Drop a `.wasm` here and the image build bundles it
again.

## Phone hardware and services

`weaver-phone/` is the app side of wtui's device API (`os/linux/tui/src/devapi`):
torch, screen/keypad light, vibration, music files, tones and PCM, live
sound analysis (level, 16 bands, beat, bpm — computed natively, ~0.3 ms),
the microphone, calls, SMS, contacts, the call log, network and mobile
data, FM radio, the alarm and timer, notifications and HTTP. The template
depends on it. Apps declare what they use in the manifest
(`"perms":["torch","audio"]`); calls, SMS, mic, internet and contacts also
ask the owner once (Settings > Apps shows and revokes the answers).
Reference and examples: `os/tools/phone-agent/PROMPT.md`; design and
measurements: `docs/57-phone-agent.md`.

Examples here: `src/torchbeat` (plays a song from the card or listens to the
mic and flashes the torch on the beat / loud bass, with 16 bars) and
`src/devcheck` (calls most of the API once and writes `report.txt`).
