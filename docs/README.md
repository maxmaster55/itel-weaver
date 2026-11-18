# Docs index

Start with [../AGENTS.md](../AGENTS.md), then [../os/linux/README.md](../os/linux/README.md)
(Quick start, drivers, programs). Linux is the current path; the hosted and
RAM-mode docs (01-39) are the history and the hardware facts.

**Duplicate numbers.** Four numbers are used twice: 19 (heap evidence, boot
loop), 33 (Glowgrid design, stock cloud phone), 47 (Linux readiness, MOCOR
compat layer) and 56 (GSM registration, SIM SMS and phonebook). The files are
not renamed because other files link to them; always link the full file name.
(Doc 35's title says 34; its file name is the one that counts.)

## Start here

- [18-handoff.md](18-handoff.md): latest handoff notes (long; newest status is also in AGENTS.md)
- [40-linux.md](40-linux.md): Linux on the IT9220: design, hardware facts, build
- [41-linux-missing.md](41-linux-missing.md): what the Linux image is missing and where to start
- [47-linux-readiness.md](47-linux-readiness.md): Linux readiness check, 2026-11-13

## Device and hardware

- [01-device-facts.md](01-device-facts.md): the phone's facts
- [04-hardware-map.md](04-hardware-map.md): UMS9117 hardware map
- [10-torch.md](10-torch.md): flashlight
- [36-vibration-keypad-light.md](36-vibration-keypad-light.md): vibration motor and keypad light
- [30-pmic-rtc-battery-sd.md](30-pmic-rtc-battery-sd.md): SD card, RTC, battery
- [64-headset-fm-camera.md](64-headset-fm-camera.md): headset jack, headphone output, camera, other hardware

## Boot, flash and recovery

- [02-flashing-runbook.md](02-flashing-runbook.md): flashing runbook
- [03-modification-plan.md](03-modification-plan.md): plan for replacing the OS
- [14-userimg-recovery.md](14-userimg-recovery.md): can UserImg-only flashing always be recovered
- [19-userimg-bootloop.md](19-userimg-bootloop.md): a UserImg boot-loop and its fix
- [20-boot-animation.md](20-boot-animation.md): boot-animation diagnostic
- [21-startup-and-addresses.md](21-startup-and-addresses.md): startup sequence and addresses
- [27-stock-free-boot.md](27-stock-free-boot.md): plan for booting without stock
- [28-weaveros-only-boot.md](28-weaveros-only-boot.md): the launcher UserImg
- [62-nand-ota.md](62-nand-ota.md): OTA, Linux rewrites its own UserImg (wota)
- [66-stock-os-switch.md](66-stock-os-switch.md): switching between WeaverOS and stock
- [38-usb-debug.md](38-usb-debug.md): USB debug link

## Linux kernel drivers

- [40-linux.md](40-linux.md): LCD, keypad, SD, USB, PMIC
- [42-linux-audio.md](42-linux-audio.md): speaker and microphone
- [44-linux-gsm.md](44-linux-gsm.md), [46-gsm-dsp-spec.md](46-gsm-dsp-spec.md): the GSM DSP
- [47-mocor-compat-layer.md](47-mocor-compat-layer.md), [48-threadx-user-port.md](48-threadx-user-port.md): mocord's interrupts and scheduler
- [61-wcn-protocol.md](61-wcn-protocol.md): the Wi-Fi/BT/FM chip protocol
- [62-nand-ota.md](62-nand-ota.md): the NAND driver
- [58-fm-radio.md](58-fm-radio.md): FM radio

## Modem and GSM (mocord)

- [05-mocor-interface.md](05-mocor-interface.md), [11-mocor-modem.md](11-mocor-modem.md), [17-mocor-services.md](17-mocor-services.md): the stock MOCOR interfaces
- [47-mocor-compat-layer.md](47-mocor-compat-layer.md): running stock's modem stack in Linux
- [49-stock-trace-decoding.md](49-stock-trace-decoding.md): stock trace functions
- [50-control-interface.md](50-control-interface.md): the mocord AT/MN control interface
- [51-modem-timers.md](51-modem-timers.md): modem timers and the frame start
- [52-sim-poweron.md](52-sim-poweron.md): SIM power-on
- [53-gsm-only-mode.md](53-gsm-only-mode.md): GSM-only power-on
- [56-gsm-registration.md](56-gsm-registration.md): why layer 1 never saw the DSP's answers
- [60-sim-toolkit.md](60-sim-toolkit.md): SIM Toolkit
- [69-dual-sim.md](69-dual-sim.md): dual SIM, `!sim:N`, `!datasim:N`

## LTE

- [55-lte-path.md](55-lte-path.md): the LTE power-on path and what mocord must provide

## Data, Wi-Fi and internet

- [32-internet-and-browser.md](32-internet-and-browser.md): internet and browser research
- [35-mobile-data-http.md](35-mobile-data-http.md): mobile data and HTTP(S) (hosted build)
- [45-linux-wifi-and-data.md](45-linux-wifi-and-data.md): Wi-Fi hardware and mobile data under Linux
- [54-data-and-audio.md](54-data-and-audio.md): mobile data to Linux, call audio designs
- [63-wifi-bt.md](63-wifi-bt.md): Wi-Fi and Bluetooth under Linux

## Calls, SMS and SIM

- [29-calls-and-sms.md](29-calls-and-sms.md), [31-hosted-calls-sms.md](31-hosted-calls-sms.md), [23-phase2-continuation.md](23-phase2-continuation.md): calls and SMS in the hosted build
- [43-calls.md](43-calls.md): the four call routes and what is proven
- [56-sim-sms-phonebook.md](56-sim-sms-phonebook.md): SIM SMS and phonebook
- [59-call-speech.md](59-call-speech.md): the phone speaks into a call (wsay)
- [65-calls-in-call.md](65-calls-in-call.md): in-call controls, call waiting, emergency, voicemail
- [69-dual-sim.md](69-dual-sim.md): dual SIM

## UI, apps and media

- [67-rune-design.md](67-rune-design.md): wtui in the Rune design (current)
- [68-audiobooks.md](68-audiobooks.md): audiobooks
- [07-sound-design.md](07-sound-design.md), [08-files-and-media.md](08-files-and-media.md), [39-hosted-sound-and-microphone.md](39-hosted-sound-and-microphone.md): sound and files (hosted)
- [33-glowgrid-design.md](33-glowgrid-design.md): the older Glowgrid look
- [34-weave-apps.md](34-weave-apps.md): WeaverOS apps and the voice app builder
- [24-flicker-and-stock-removal.md](24-flicker-and-stock-removal.md): stock UI flicker, removing the stock MMI

## Agent

- [57-phone-agent.md](57-phone-agent.md): the phone agent, devlink, the MCP server, `/run` tools on the card

## Hosted WeaverOS (history, replaced by Linux)

- [06-weaveros-missing-features.md](06-weaveros-missing-features.md), [09-native-storage.md](09-native-storage.md), [12-library-plan.md](12-library-plan.md), [13-phone-test-checklist.md](13-phone-test-checklist.md), [15-userimg-integration.md](15-userimg-integration.md), [16-weaveros-standalone.md](16-weaveros-standalone.md), [22-hosted-reboot-findings.md](22-hosted-reboot-findings.md), [25-porting.md](25-porting.md), [37-hosted-sd-card-and-flashlight.md](37-hosted-sd-card-and-flashlight.md), [33-stock-cloud-phone-and-hub.md](33-stock-cloud-phone-and-hub.md)
- [19-heap-evidence.md](19-heap-evidence.md): kernel heap evidence
- [26-linux-feasibility.md](26-linux-feasibility.md): the feasibility study that led to Linux

Research notes without a number are in [research/](research/).
