# 63. Wi-Fi and Bluetooth under Linux (2026-11-15)

Follows docs/61 (the Marlin2 transport). The first steps need no kernel
change. CONFIG_TUN is already in the kernel, so Wi-Fi is a user-space
daemon, `wcnd` (`os/linux/rootfs/src/wcnd.c`), with a TAP device as `wlan0`.
The daemon lives on the card (`/sdcard/.weaveros/bin/wcnd`). The image only
gets a `/bin/wcnd` link.

## State

| Step | State |
|---|---|
| Chip up, GET_INFO, `WIFI_CMD_OPEN` (station, our MAC) | **seen on the phone** 2026-11-15: open answered status 0, first credit event `20 4 4` |
| Scan | **works on the phone** 2026-11-15: 3-4 WPA2 networks nearby with SSID, channel and signal (e.g. -35 dBm); the results come up the data path, not as event 0x83 (section 3) |
| Connect (open / WPA2-PSK CCMP), data path, DHCP, routes | written from the stock code; **not yet run**: every network nearby is WPA2 and no test password was given |
| Crypto (SHA-1, PBKDF2 PMK, 802.11 PRF, AES key unwrap) | checked on the PC against the IEEE 802.11 / RFC 3394 test vectors |
| wtui Settings > Network > Wi-Fi (on/off, scan list, password typing, connect, disconnect, forget), status-bar bars, start at launch when left on | built (ARM), not run on the phone |
| Apps: `dev_wifi_*` / `dev_bt_*` (perms `wifi`, `bluetooth`, owner asked), SDK `weaver_phone::{wifi, bt}`, PROMPT.md, docs/57 | built; the PROMPT.md example compiles |
| Bluetooth HCI | not started (section 6) |

## 1. Where the stock code is

The stock Wi-Fi host is Unisoc's "uwp" port of sprdwl. The command layer
is in UserImg `0x885e0170..0x885e2d34` (builders, event dispatch). The
SDIO glue is at `0x880f5c04..0x880f76bc`. The `uwp_mgmt_*` callers are in
the kernel image at `0x811f0534..0x811f3626`, and they reach UserImg
through veneers at `0x813ef5xx`. On top of that, stock runs a full
**wpa_supplicant** (UserImg strings `[wpa_supplicant]EAPOL: ...`, driver
`wpa_driver_uwp_*` at `0x8808e25a`). The EAPOL 4-way handshake is done on
the host, and the keys go to the chip with `WIFI_CMD_KEY`. The connect
command has a `psk` field, but stock fills it only from a rarely set
association parameter. wcnd therefore does the handshake itself and sends
`psk_len` 0 (docs/45 guessed that the firmware does it; that is not how
stock works).

IDA scripts: `xd.py` (decompile every function that references a string or
lies in a range) in the session scratch. The databases are copies of
`/mnt/data/agent-scratch/net-re/{k,u}/*.i64`.

## 2. Commands (packet type 2, subtype 0)

Header (`0x885e0170`): byte 0 = `0x10 | mode << 5` (sync, mode 0 for
GET_INFO, 1 = station for everything else), byte 1 = id, u16 total length,
u32 tick, s8 status (answer), 3 bytes 0, payload. The answer has the same
id and `byte0 & 7 == 0`.

| Id | Name | Payload (stock builder) |
|---|---|---|
| 3 | OPEN | mode, `MEMORY[0x81c5c4a0]` (0 seen), MAC[6] (`0x885e0f9c`) |
| 4 | CLOSE | mode (`0x885e1024`) |
| 10 | CONNECT | 82 bytes (`0x885e09b6`): u32 wpa_versions (2 = RSN), bssid[6], channel, auth (0 open system), pairwise\|0x80, group\|0x80, akm\|0x80, mfp, psk_len, ssid_len, psk[32], ssid[32]. Cipher = suite type (CCMP 4, TKIP 3 from the supplicant bit), AKM 2 PSK, 4 FT-PSK, 6 PSK-SHA256, 8 SAE; open = 0x80 everywhere |
| 11 | SCAN | u32 channel bits (bit n-1 = channel n), u32 0, u16 ssid bytes (+ u8 len, ssid) (`0x885e093e`); answer 4 bytes |
| 13 | DISCONNECT | u16 reason (`0x885e0c70`) |
| 14 | KEY | sub 3 add: idx, pairwise, mac[6], seq[8], cipher, len, key (`0x885e13f2`); sub 4 delete; sub 2 default |
| 16 | GET_STATION | answer 18 bytes, byte 1 = signal dBm (`0x885e105e`, kernel `0x811f21c0`) |
| 25 | SET_IE | type (3 = association request, 8 = SAE), u16 len, IE (`0x885e109a`) |
| 26 | NOTIFY_IP | 4 (or 16) bytes address (`0x885e1976`) |

## 3. Events (`0x885e2140`)

`byte0 & 7 == 1`. Byte 1 is the event and the payload starts at +12:

| Event | Payload |
|---|---|
| 0x80 CONNECT | status (0 ok, 2 roamed, 1/3 failed), bssid, channel, s8 signal, u16+req IE, u16+resp IE, u16+beacon IE |
| 0x81 DISCONNECT | u16 reason |
| 0x82 SCAN_DONE | 1 done, 2/4 other, else aborted |
| 0x83 MGMT_FRAME | type (4 = scan result), channel, s8 signal, ?, bssid[6], u16 len, then the 802.11 frame (IEs at +36) (`0x885e1b36`) |

On the phone this firmware never sent 0x83 during a scan. The beacons and
probe answers come as data packets of type 0x40 (byte 1 bits 7..5 = 2):
8-byte data header, the 802.11 frame, then a trailer whose length is the
low 5 bits of byte 1 (12). The trailer starts like 0x83: `04` (scan),
channel, s8 signal, e.g. `04 01 b4 00 .. eb 00` = channel 1, -76 dBm.
wcnd reads both forms.
| 0xb3 FLOWCON | credits: shared, data list 1, data list 2 (`0x880f6bf8`) |

## 4. Data (packet type 2, subtype 1)

TX (`0x885df3d8`, called by kernel `0x811f05c4` with offset 2, type 0):
byte 0 = `0x02 | mode << 5`, byte 1 = offset 2, u16 total length (10 +
frame), bytes 4..6 0, byte 7 = which credit paid (0 shared, 1 the list's
own), 2 pad bytes, then the Ethernet frame. Every frame costs one credit
(shared first, `0x880f5e02`). RX (`0x885df4dc`): byte 1 bits 7..5 = kind
(0 normal), bits 4..0 = offset. The frame is at `8 + offset`. With byte 0
bit 4 set, a data frame also carries credits at +4..+6.

## 5. wcnd

- `wcnd daemon` (log `/tmp/wcnd.log`): chip up (`wcnctl up` steps),
  GET_INFO, OPEN, TAP `wlan0` (carrier off until associated). Control:
  `/run/wcnd.sock`, one line per connection, SSID and password in hex.
  The status text is also kept in `/run/wcnd.state`.
- Networks: `/sdcard/.weaveros/wcn/networks`, one line per network,
  `SSIDHEX PMKHEX` or `SSIDHEX open`. Only the PMK is stored, never the
  passphrase. The MAC is random and locally administered, kept in
  `/sdcard/.weaveros/wcn/mac`.
- Auto-connect: while idle with saved networks, it scans every 60 s and
  joins the strongest saved one.
- Supported: open networks and WPA2-PSK with CCMP pairwise (group CCMP or
  TKIP), plus group rekeys. Not supported: WPA1/TKIP pairwise, WEP,
  WPA3-SAE, 802.1X, hidden SSIDs, 5 GHz (the chip is 2.4 GHz only).
- DHCP: busybox `udhcpc -f -i wlan0 -s /sdcard/.weaveros/bin/wcnd`, so
  the same binary is the script. On `bound` it sets the address, runs
  `ip route replace default via GW dev wlan0` (this replaces mdm0's
  default) and writes `/etc/resolv.conf` (the mobile one is kept in
  `/run/resolv.mobile`). On disconnect, the mdm0 default and DNS are put
  back. If phoned later puts mdm0 back, a 15 s check routes through Wi-Fi
  again. **Wi-Fi is preferred over mobile data** without touching phoned.
- Chip sleep: wcnd wakes the chip once and never grants sleep. The chip
  stays awake while Wi-Fi is on, which costs battery. Stock's
  sleep/wake handshake (docs/61 section 3) is a later step.
- No interrupt: CCCR 0x05 is polled every 3 ms while traffic flows, 25 ms
  when connected and idle, and 150 ms when disconnected.
- FM and Bluetooth while wcnd runs: `wcnctl fm|bt ...` sends its command
  line to wcnd, which runs it with the same code and returns the output
  and exit code. Wi-Fi packets that arrive meanwhile still reach Wi-Fi.

## 6. Bluetooth (not started)

The kernel has no `CONFIG_BT`. BlueZ in the kernel (bluetooth core, HCI
vhci, L2CAP, RFCOMM) adds roughly 300 to 400 KB of RAM plus an OTA, and
userspace BlueZ (`bluetoothd`, D-Bus) does not fit in ~11 MB free. The
achievable plan is a small user-space host in wcnd on the BT channel
(docs/61 section 6: commands by direct transfer to `0x51004000`, events
on packet 0/0), with HCI reset, NV 401 address, inquiry (scan), SSP
just-works pairing and a stored link key. A profile such as OBEX push or
HID keyboard needs L2CAP (+ RFCOMM/OBEX or HID) on top: about 1500 lines
of C. A2DP needs SBC encoding and the audio path, which is out of reach
for now.

## 7. wtui and apps

- `os/linux/tui/src/wifi.rs` is the client: socket requests, the state file
  for the status bar (read at most every 2 s), and `/sdcard/.weaveros/wcn/on`
  (Wi-Fi left on, so `wifi::boot()` starts wcnd when wtui starts).
- `apps/wifi.rs`: the Settings screen. Every socket call runs on a thread.
- `devapi/wifi.rs`: imports for apps, platform caps 38 (Wi-Fi) and 39
  (Bluetooth, always 0 for now).
- Not wired yet: a devlink/MCP endpoint (`wifi status/scan/connect` over
  devlink would be thin wrappers around `crate::wifi`).

## 8. To test when the phone is free (in this order)

1. Done: `wcnd -v daemon; wcnd scan` shows networks.
2. `wcnd connect SSID` on an open network: CONNECT event, then
   `ip addr show wlan0` and `ping -I wlan0`. This checks the data header
   (offset 2, credits).
3. `wcnd connect SSID PASSWORD` on WPA2: `/tmp/wcnd.log` should show
   "eapol 1/4 -> 2/4" and "3/4 -> 4/4", then DHCP. A "bad MIC" on message
   3 means a wrong password or a wrong PTK input order.
4. Settings > Wi-Fi with the same steps; the status-bar bars.
