# WeaverOS Self-Improvement Roadmap

Autonomous improvement cycles pick the highest-value item below, implement it,
run the full test/clippy/size/ARM-build gates, commit & push with `docs/handoff.md`,
and publish the update (`scripts/ota-publish.py`, `scripts/ota-push-relay.sh`). The
relay stages it on the phone, which shows **"Update ready: Update now / Later"**, or
installs it at night on the charger when Settings > Auto update is on (trial boot
and rollback: `os/linux/rootfs/otactl`).

## Completed
- [x] Full HTTPS/gzip/cookies/forms/inline-images/tabs/RTL **Browser** (`7ee9290`)
- [x] **YouTube** app (direct InnerTube + encrypted `yt-relay.py` tunnel, PTS-interleaved WYT1 video+audio, EDGE audio streaming, offline MP3 download) (`7ee9290`)
- [x] On-phone **Update now / Later** OTA system (`apps/ota.rs`, `Settings > System update`, `scripts/ota-stage-edge.py`) + resilient `yt-relay.py` (`--upstream` residential relay, zero cookies needed) + `phoned` safe GSM fallback when LTE asserts on warm boot (`08dd1ce`)
- [x] **Weather & Prayer Times** app (`apps/weather.rs`, Cairo/Egypt + cities + search + offline cache + next-prayer countdown) + **Browser** spring scroll, `/sdcard/Downloads/` download manager & link preview + **YouTube** video keep-awake, Autoplay "Up Next" & recent searches + cross-process `Screen::keeps_awake`

## Next Autonomous Cycles (Priority Order)
1. **RSS / News Reader App:**
   - Fast offline-cached RSS/Atom reader (`cardq` persistence, Arabic RTL support, Reader Mode article fetch via Browser's HTML parser, 1-click "Open in Browser").
2. **4G/LTE Bring-Up (requires USB session + cold power cycle):**
   - Once the phone is next plugged into USB, run cold-boot `scripts/phone-lte-run.sh t1` and `t2` with the updated `mocord` (`e69011fc...`, `lte_lock()` + per-job `secbounce` + `MOCORD_ADXDROP=2`), diagnose the 8..52 ms bus stall if still present, and verify end-to-end LTE data on `mdm0`.
3. **Voice Recorder + Quick Notes Polish & Battery/Standby Telemetry:**
   - Add battery discharge history graph (mV/% over time) in Settings > Battery and quick voice-memo share to Claude/Agent.
