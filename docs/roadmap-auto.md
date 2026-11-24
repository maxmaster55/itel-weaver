# WeaverOS Self-Improvement Roadmap

Autonomous improvement cycles pick the highest-value item below, implement it,
run the full test/clippy/size/ARM-build gates, commit & push with `docs/handoff.md`,
and stage the verified update onto `/sdcard/.weaveros/ota/pending.conf` so the
phone displays **"Update ready — Update now / Later"** (never force-rebooting
without the owner's tap on the phone!).

## Completed
- [x] Full HTTPS/gzip/cookies/forms/inline-images/tabs/RTL **Browser** (`7ee9290`)
- [x] **YouTube** app (direct InnerTube + encrypted `yt-relay.py` tunnel, PTS-interleaved WYT1 video+audio, EDGE audio streaming, offline MP3 download) (`7ee9290`)
- [x] On-phone **Update now / Later** OTA system (`apps/ota.rs`, `Settings > System update`, `scripts/ota-stage-edge.py`) + resilient `yt-relay.py` (`--upstream` residential relay, zero cookies needed) + `phoned` safe GSM fallback when LTE asserts on warm boot

## Next Autonomous Cycles (Priority Order)
1. **Weather & Prayer Times App (Cairo/Egypt + configurable city):**
   - Lightweight HTTPS (`open-meteo.com` / `aladhan.com`, ~2 KB gzipped JSON, cached offline in `<data>/weather.json`) showing current temp, 3-day forecast, and daily prayer times with next-prayer countdown!
2. **RSS / News Reader App:**
   - Fast offline-cached RSS/Atom reader (`cardq` persistence, Arabic RTL support, Reader Mode article fetch via Browser's HTML parser, 1-click "Open in Browser").
3. **Browser & YouTube Polish:**
   - Browser download manager (save PDF/MP3/ZIP/APK/WASM links straight to `/sdcard/Downloads/`), YouTube playlist/channel view + autoplay "Up Next" queue, Wi-Fi auto-detect quality switching.
4. **4G/LTE Bring-Up (requires USB session + cold power cycle):**
   - Once the phone is next plugged into USB, run cold-boot `scripts/phone-lte-run.sh t1` and `t2` with the updated `mocord` (`e69011fc...`, `lte_lock()` + per-job `secbounce` + `MOCORD_ADXDROP=2`), diagnose the 8..52 ms bus stall if still present, and verify end-to-end LTE data on `mdm0`.
5. **Voice Recorder + Quick Notes Polish & Battery/Standby Telemetry:**
   - Add battery discharge history graph (mV/% over time) in Settings > Battery and quick voice-memo share to Claude/Agent.
