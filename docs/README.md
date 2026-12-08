# Docs

Start with [../AGENTS.md](../AGENTS.md) (rules, setup, build), then
[../os/linux/README.md](../os/linux/README.md) (Linux quick start, logs, health checks).
Linux is the current path; the RAM-mode and hosted UserImg work is in history.md.

| File | What |
| --- | --- |
| [handoff.md](handoff.md) | Latest state first. Older entries are in [history.md](history.md#handoff-log). |
| [linux.md](linux.md) | The current path: Linux 6.12 started from the UserImg launcher. Drivers, audio, FM, terminal. |
| [modem.md](modem.md) | The stock modem stack running as a Linux process: interfaces, scheduler, timers, SIM, registration, dual SIM. |
| [calls-and-sms.md](calls-and-sms.md) | Call routes, in-call features, call speech, SMS and the SIM phonebook. |
| [connectivity.md](connectivity.md) | Getting the phone online: GPRS data through mocord, the Marlin2 Wi-Fi/BT chip, HTTP(S). |
| [phone-agent.md](phone-agent.md) | Ask for an app on the phone, get it built in the cloud; devlink and the MCP server. |
| [ui-and-apps.md](ui-and-apps.md) | wtui and its Rune design, apps written in Weave, media, sounds. |
| [gsm-dsp.md](gsm-dsp.md) | The GSM DSP under Linux: what drives it, and the hardware interface spec. |
| [lte.md](lte.md) | The LTE power-on path in stock MOCOR and what mocord must provide. |
| [device.md](device.md) | Facts about the itel IT9220 / UMS9117 and the stock MOCOR firmware that every route depends on. |
| [boot-flash-recovery.md](boot-flash-recovery.md) | How images get onto the phone, how to always get back, and how WeaverOS boots. |
| [design-rune-drawer-claude.md](design-rune-drawer-claude.md) | Plan (2026-11-20): small RAM-resident core with apps loaded on demand, a native Rune layer, the app drawer, the Claude app. |
| [history.md](history.md) | Superseded by Linux. Kept for the evidence and the reasoning behind today's design. |

Research notes without a home are in [research/](research/).

## Old doc numbers

The docs used to be 76 numbered files (`docs/NN-name.md`). Code comments and old
commits still say `docs/55` or `docs/47 §7`: find the number below. Each old doc
is a section of the new file with an anchor named after its old file name
(`lte.md#55-lte-path`), and its own section numbers (§7) are unchanged.

| Old | Now in |
| --- | --- |
| 01-device-facts | [device.md](device.md#01-device-facts) |
| 02-flashing-runbook | [boot-flash-recovery.md](boot-flash-recovery.md#02-flashing-runbook) |
| 03-modification-plan | [history.md](history.md#03-modification-plan) |
| 04-hardware-map | [device.md](device.md#04-hardware-map) |
| 05-mocor-interface | [device.md](device.md#05-mocor-interface) |
| 06-weaveros-missing-features | [history.md](history.md#06-weaveros-missing-features) |
| 07-sound-design | [ui-and-apps.md](ui-and-apps.md#07-sound-design) |
| 08-files-and-media | [ui-and-apps.md](ui-and-apps.md#08-files-and-media) |
| 09-native-storage | [history.md](history.md#09-native-storage) |
| 10-torch | [device.md](device.md#10-torch) |
| 11-mocor-modem | [modem.md](modem.md#11-mocor-modem) |
| 12-library-plan | [history.md](history.md#12-library-plan) |
| 13-phone-test-checklist | [history.md](history.md#13-phone-test-checklist) |
| 14-userimg-recovery | [boot-flash-recovery.md](boot-flash-recovery.md#14-userimg-recovery) |
| 15-userimg-integration | [history.md](history.md#15-userimg-integration) |
| 16-weaveros-standalone | [history.md](history.md#16-weaveros-standalone) |
| 17-mocor-services | [modem.md](modem.md#17-mocor-services) |
| 18-handoff | [handoff.md](handoff.md#18-handoff) |
| 19-heap-evidence | [history.md](history.md#19-heap-evidence) |
| 19-userimg-bootloop | [history.md](history.md#19-userimg-bootloop) |
| 20-boot-animation | [history.md](history.md#20-boot-animation) |
| 21-startup-and-addresses | [device.md](device.md#21-startup-and-addresses) |
| 22-hosted-reboot-findings | [history.md](history.md#22-hosted-reboot-findings) |
| 23-phase2-continuation | [calls-and-sms.md](calls-and-sms.md#23-phase2-continuation) |
| 24-flicker-and-stock-removal | [history.md](history.md#24-flicker-and-stock-removal) |
| 25-porting | [device.md](device.md#25-porting) |
| 26-linux-feasibility | [linux.md](linux.md#26-linux-feasibility) |
| 27-stock-free-boot | [boot-flash-recovery.md](boot-flash-recovery.md#27-stock-free-boot) |
| 28-weaveros-only-boot | [boot-flash-recovery.md](boot-flash-recovery.md#28-weaveros-only-boot) |
| 29-calls-and-sms | [calls-and-sms.md](calls-and-sms.md#29-calls-and-sms) |
| 30-pmic-rtc-battery-sd | [device.md](device.md#30-pmic-rtc-battery-sd) |
| 31-hosted-calls-sms | [calls-and-sms.md](calls-and-sms.md#31-hosted-calls-sms) |
| 32-internet-and-browser | [connectivity.md](connectivity.md#32-internet-and-browser) |
| 33-glowgrid-design | [ui-and-apps.md](ui-and-apps.md#33-glowgrid-design) |
| 33-stock-cloud-phone-and-hub | [history.md](history.md#33-stock-cloud-phone-and-hub) |
| 34-weave-apps | [ui-and-apps.md](ui-and-apps.md#34-weave-apps) |
| 35-mobile-data-http | [connectivity.md](connectivity.md#35-mobile-data-http) |
| 36-vibration-keypad-light | [device.md](device.md#36-vibration-keypad-light) |
| 37-hosted-sd-card-and-flashlight | [history.md](history.md#37-hosted-sd-card-and-flashlight) |
| 38-usb-debug | [boot-flash-recovery.md](boot-flash-recovery.md#38-usb-debug) |
| 39-hosted-sound-and-microphone | [history.md](history.md#39-hosted-sound-and-microphone) |
| 40-linux | [linux.md](linux.md#40-linux) |
| 41-linux-missing | [linux.md](linux.md#41-linux-missing) |
| 42-linux-audio | [linux.md](linux.md#42-linux-audio) |
| 43-calls | [calls-and-sms.md](calls-and-sms.md#43-calls) |
| 44-linux-gsm | [gsm-dsp.md](gsm-dsp.md#44-linux-gsm) |
| 45-linux-wifi-and-data | [connectivity.md](connectivity.md#45-linux-wifi-and-data) |
| 46-gsm-dsp-spec | [gsm-dsp.md](gsm-dsp.md#46-gsm-dsp-spec) |
| 47-linux-readiness | [linux.md](linux.md#47-linux-readiness) |
| 47-mocor-compat-layer | [modem.md](modem.md#47-mocor-compat-layer) |
| 48-threadx-user-port | [modem.md](modem.md#48-threadx-user-port) |
| 49-stock-trace-decoding | [modem.md](modem.md#49-stock-trace-decoding) |
| 50-control-interface | [modem.md](modem.md#50-control-interface) |
| 51-modem-timers | [modem.md](modem.md#51-modem-timers) |
| 52-sim-poweron | [modem.md](modem.md#52-sim-poweron) |
| 53-gsm-only-mode | [modem.md](modem.md#53-gsm-only-mode) |
| 54-data-and-audio | [connectivity.md](connectivity.md#54-data-and-audio) |
| 55-lte-path | [lte.md](lte.md#55-lte-path) |
| 56-gsm-registration | [modem.md](modem.md#56-gsm-registration) |
| 56-sim-sms-phonebook | [calls-and-sms.md](calls-and-sms.md#56-sim-sms-phonebook) |
| 57-phone-agent | [phone-agent.md](phone-agent.md#57-phone-agent) |
| 58-fm-radio | [linux.md](linux.md#58-fm-radio) |
| 59-call-speech | [calls-and-sms.md](calls-and-sms.md#59-call-speech) |
| 60-sim-toolkit | [modem.md](modem.md#60-sim-toolkit) |
| 61-wcn-protocol | [connectivity.md](connectivity.md#61-wcn-protocol) |
| 62-nand-ota | [boot-flash-recovery.md](boot-flash-recovery.md#62-nand-ota) |
| 63-wifi-bt | [connectivity.md](connectivity.md#63-wifi-bt) |
| 64-headset-fm-camera | [device.md](device.md#64-headset-fm-camera) |
| 65-calls-in-call | [calls-and-sms.md](calls-and-sms.md#65-calls-in-call) |
| 66-stock-os-switch | [boot-flash-recovery.md](boot-flash-recovery.md#66-stock-os-switch) |
| 67-rune-design | [ui-and-apps.md](ui-and-apps.md#67-rune-design) |
| 68-audiobooks | [ui-and-apps.md](ui-and-apps.md#68-audiobooks) |
| 69-dual-sim | [modem.md](modem.md#69-dual-sim) |
| 70-terminal-typing | [linux.md](linux.md#70-terminal-typing) |
