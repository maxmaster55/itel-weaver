# Modem service (phoned)

Under Linux the phone's modem is the stock MOCOR modem stack (GSM L1–L3, SMS,
GPRS, the charge manager), run unchanged as a guest program by **mocord**
(`os/linux/rootfs/src/mocord.c`). **phoned** (this directory) starts mocord,
watches it and restarts it when it stops, so the rest of Linux sees an
ordinary modem.

| What | How |
| --- | --- |
| AT commands | `atc 'AT+CSQ'`, or TCP 127.0.0.1:4750 (up to 4 clients); `/dev/ttyMODEM0` |
| Calls, SMS | standard AT: `ATD<number>;`, `ATA`, `ATH`, `AT+CMGS`. Stock handles the audio (earpiece and main mic) |
| Mobile data | `phoned data on` / `off`: interface `mdm0` with address, default route and DNS |
| Battery | charging through stock's charge manager (CC/CV to 4.2 V, temperature cut-off) |

```
phoned start | stop | restart | status | log
phoned data on | data off
phoned run            # foreground supervisor (what init starts)
```

## Files on the card

Everything sits in `/sdcard/.weaveros/mocord/`: `mocord`, `hooks.txt` (from
`src/re/mocord_prep.py`), the stock code/user/NV images, `phoned` and `atc`.
Settings are in `/sdcard/.weaveros/modem.conf` (shell syntax). The phone's
Settings app writes this file too (Network → APN, mobile data):

```
APN=internet.vodafone.net
DATA=1     # bring mobile data up after registration
AUDIO=1    # stock audio init (needed for call audio)
```

`/sbin/init` runs `phoned start` at boot once the card is mounted.

## Building and installing

```
scripts/build-mocord.sh          # mocord + hooks.txt into /mnt/data/agent-scratch/mocord
```

Copy `mocord`, `hooks.txt` and `phoned` to `/sdcard/.weaveros/mocord/`, keeping
`.bak` copies of the old ones, then run `phoned restart`.

## Hooks worth knowing

- `mn_alert` (stock 0x8174CC94, MNCALL_IndicateAlert): without the parked
  call app nobody sent ALERTING for an incoming call, so the caller heard
  silence and the network dropped it after ~7 s. mocord now sends it for
  every call in MN state 4 and logs `incoming call: alert request`
  (docs/43, "Incoming calls: confirming to the network").
- `adi_read` (stock 0x8102F91E): stock's raw analog-die read asserts
  (`ANA Read: addr = ...`) when the kernel's own ADI access interleaves with
  it. mocord retries the read up to 50 times instead. Without this hook,
  charging (CHGMNG_SRV) crashed the modem within minutes.
- Charging needs `call:0x81042760` (ADC_Init) and `later:2000:0x80EA7DC0`
  (CHGMNG_Init) in phoned's start line.

## Card trouble

If the card goes read-only (FAT errors, `errors=remount-ro`), repair it on
the phone with a static `fsck.fat`, in this order:

1. `phoned stop`
2. `mount -o remount,rw /sdcard` (swapoff fails with EROFS otherwise)
3. `swapoff /sdcard/.weaveros/swap`
4. `umount /sdcard`
5. `fsck.fat -a -w /dev/mmcblk0 </dev/null`, run in the foreground. Telnet kills background jobs.
6. `mount -t vfat -o noatime,utf8,flush,errors=remount-ro /dev/mmcblk0 /sdcard`
7. `swapon /sdcard/.weaveros/swap`, then `phoned start`

`usbmode files` does steps 1–4 itself before it gives the card to the PC as a
USB drive. `usbmode net` mounts it again and restarts phoned.

## Not yet

LTE: the LTE DSP does not start yet (docs/55-lte-path.md). The modem runs
2G only (GSM/GPRS/EDGE).
