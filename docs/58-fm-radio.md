# 58. FM radio: what is known and the plan for a Linux driver

Status: **no driver yet.** The wtui FM radio app (`os/linux/tui/src/apps/radio.rs`)
has the whole interface (dial 87.5 to 108.0 MHz, seek, presets, headset hint)
behind the `FmBackend` trait; the only backend today is `NoDriver`, which says
"FM radio driver not written yet". Nothing here was tested on the phone.

## What the FM chip is

- The FM receiver is **not a separate chip**: it is a function of the Unisoc
  **Marlin2** Wi-Fi / Bluetooth / FM combo chip (WCN), which has its own
  Cortex-M4 running `WCNCODE` (docs/01, docs/45). Strings in the WCN firmware
  include `marlin_fm_ctrl.c` and `marlin_fm_rds.c`.
- The host reaches it over **SDIO1** ("Packet mode" in docs/45: CMD53 on
  function 1, address 0x20, writes padded to 512 bytes). Linux already powers
  the chip and downloads its firmware: `os/linux/kernel/drivers/itel/ums9117-wcn.c`
  (stage 1: chip id read, firmware download, start). The FM driver would sit on
  top of that same SDIO function.
- FM commands do **not** go through I2C to a tuner. Stock sends them to the
  Cortex-M4 as messages over **SIPC** (the kernel string `fm_sipc_thread`;
  docs/29 notes this is the only SIPC channel in the kernel besides Wi-Fi/BT).
- The audio is analogue: the headset cable is the antenna (stock has
  `FM_Switch_Antenna Long` / `Short`, i.e. a switch between the headset
  antenna and a short one). FM audio reaches the headphones through the SC2720
  codec line input path, not through the PCM we use for the music player.

## Stock firmware facts (kernel.bin, base 0x80E65E00)

Strings (from `dump/hello-20261106-092734/kernel.bin`):

- API names: `FM_Open %d`, `FM_Close Error %d`, `FM_ManualSeek Error %d`,
  `FM_AutoSeek Error %d`, `FM_PlayStop Error %d`, `FM_Softmute`,
  `FM_UnSoftmute`, `FM_Switch_Antenna Long/Short`.
- Messaging: `fm_sipc_thread`, `FM SIPC recv 0x%x`,
  `FM SIPC incoming tag_len=%d, count_len=%d`,
  `fm_send_cmd recv flag 0x%x, g_fm_sipc_recv_data_len=%d`,
  `fm_recv_and_dispatch_data return fail`, `fm_common_func.c`.
- "FM marlin is NOT ready": the same readiness check as Bluetooth ("QBT marlin
  is NOT ready", kernel 0x811c7f28): the combo chip must be booted first.
- Engineering/test operations (useful to learn the command set):
  `FM_OPERATION_get_rssi_info`, `get_rf_rssi_info`, `get_freq_seek_info`,
  `get_seek_cnt_info`, `get_pilot_info` (stereo pilot), `get_agc_sts_info`,
  `get_inpwr_info`, `get_freq_offset_info`, `get_fm_sts_info`,
  `FM_OPERATION_setscanlevel`, `Eng_Tune_Mode_Get/Set_Para`,
  `Eng_Audio_Mode_Get/Set_Para`, `Eng_Noise_Scan`, `Eng_RDS_Get_BLER`.
- Tune completion log: `FM tune have finshed! RSSI=%d (fmdrv) SNR=%d, freq=%d`.
- Stock API entry points (docs/17 section 5, UserImg veneers): `FM_Init`
  0x811c76a9, `FM_Open` 0x811c7a3b, `FM_Close` 0x811c7ac3, `FM_PlayStop`
  0x811c7a7d, `FM_ManualSeek(freq_100khz, 1, 0, 0)` 0x811c7b25 with the valid
  range 875..1080 (87.5 to 108.0 MHz in 100 kHz units), `FM_AutoSeek(start,
  direction, step, callback)` 0x811c7b7f, `FM_Softmute` 0x811c7c4d,
  `FM_UnSoftmute` 0x811c7c6f; volume `ARMVB_FM_SetVolume` 0x88682518 (0..7)
  and `ARMVB_FM_SetMute` 0x886820ca.
- Profile volume: `SetEnvSetOptValue` opt 14 is the FM volume (0..7).

## Plan for the Linux driver

1. **Reverse the SIPC framing** of the FM channel: decompile `fm_send_cmd`,
   `fm_recv_and_dispatch_data` and `fm_sipc_thread` (IDA on kernel.bin;
   strings above are the anchors). Find the channel id, the message header
   (tag_len / count_len) and the command codes for open, close, tune, seek,
   mute, get RSSI/SNR.
2. **Find how SIPC rides on SDIO1**: the packet-mode access in docs/45 (CMD53
   function 1, 0x20). Check whether the Wi-Fi/BT traffic uses the same framing
   (`sdio_bt.c`) so one small mux can carry FM too.
3. **Driver**: extend `ums9117-wcn.c` (or a sibling `ums9117-fm.c`) with a
   character device `/dev/fm0` exposing: `open`, `tune(freq_khz)`,
   `seek(dir)`, `mute`, `rssi`, and a poll for "tune done". Keep it a plain
   misc device so wtui needs no library.
4. **Audio path**: route the codec's FM/line input to the headphone output
   (SC2720 registers; docs/54 says the headphone path and headset detect are
   not in the Linux codec driver yet). Needed before sound can be heard.
5. **Antenna**: select the long antenna when a headset is detected
   (`FM_Switch_Antenna`). Headset detect also feeds the "headset needed" hint
   in the app (today it only prints the hint).
6. In wtui: add `FmDev` implementing `FmBackend` (set_freq, seek, signal,
   mute, available) and pick it instead of `NoDriver` when `/dev/fm0`
   exists. The UI, presets (`<data>/radio.txt`) and key handling stay as they
   are.

Risks: the Marlin2 firmware download and the SDIO power sequence are only
partly proven on hardware (docs/45); never test FM before Wi-Fi/BT chip bring-up
is solid, and test from RAM-image first as for every other driver.
