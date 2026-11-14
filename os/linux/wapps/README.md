# WeaverOS wasm apps

The old watch-era apps that used to ship here (notes, files, music, sysinfo,
terminal, diag, face, hello) were removed on 2026-11-14: wtui has native
versions of all of them, and the RAM disk keeps every bundled file in RAM.

Apps now come from the SD card (`/sdcard/apps`): built with the template in
`src/template` (`scripts/wapp-new.sh`, `scripts/wapp-build.sh`), pushed with
`scripts/wapp-push.sh` or devlink, or delivered by the phone agent
(docs/57-phone-agent.md). Drop a `.wasm` here and the image build bundles it
again.
