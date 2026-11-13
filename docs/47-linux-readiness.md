# Linux readiness — 2026-11-13

This is a tested development image, not a finished telephone OS. GSM DSP
execution remains blocked, and Linux calls/SMS/mobile data are unavailable.
Do not mark the whole driver or OS complete on the strength of boot tests.

## Prepared artifact

Source implementation: 4e4d929, branch claude/drivers-takeover.

Image: `/mnt/data/agent-scratch/linux/user-linux-5bdc8bd2.bin`

SHA256: `5bdc8bd2b68fa87f8067a1de14a6341a537da0827b129449f5b95f3cad5ab84d`

Includes the command-queue ioctl and USB FIFO tail fix. Neither change has
run in the installed phone kernel. No image was flashed by the agent.
The artifact includes local build time; rebuilding can change its hash.

Only the owner may run the exact write step, per AGENTS.md:

```sh
WEAVEROS_WRITE_SHA256=5bdc8bd2b68fa87f8067a1de14a6341a537da0827b129449f5b95f3cad5ab84d \
SPD_NOSUDO=1 scripts/userimg-write.sh /mnt/data/agent-scratch/linux/user-linux-5bdc8bd2.bin
```

The script writes UserImg only and verifies readback. Fully power off and
follow its hold-* connection instructions. Stock restore instructions are
in the script header and docs/14-userimg-recovery.md.

## Evidence

- Full Linux image build and UserImg structure/size checks pass.
- Loader and zImage decompression emulation reach the kernel with correct
  boot registers, device tree, and byte-exact image.
- Stock/driver comparison: 29 checks pass, including command payload from
  actual stock execution, queue capacity/wrap, corrupt-index refusal.
- ARM driver W=1 build and static gsmdspd compile pass. The kernel build
  tools emit existing kernel-doc Perl warnings; loader links with RWX warning.
- Linux GUI host tests: 23 pass. ARM GUI under qemu-arm: 4 checks pass
  (home, apps, power, terminal exit); home PNG visually inspected.
- Network shell tests pass. These do not establish USB/network operation
  with the new image on hardware.

On the currently installed phone kernel, serial health capture
`work/linux-health-20261113-160332.txt` shows SD mounted as FAT, RTC reads,
3975 mV / 76% and charging, ALSA playback device present, no interrupt
errors. Available memory about 5952 KiB; Linux MemTotal is 16632 KiB,
not the full physical 64 MB. No audio waveform was played by this audit.
RTC date read 2026-01-01, so responding does not establish correct wall time.
The absence of tail_mode confirms the running kernel lacks the USB tail fix.

## Required next milestones

1. Test the prepared image on the phone: serial lengths 2/3 modulo 4,
   USB network ARP/ping and sustained transfer, new command ioctl, SD
   persistence, audio output, display sleep/wake, keypad, power/restart.
2. DSP startup: establish what remains between ready=2 and run!=0. Stock
   parameters, clearing two shared regions, and parameter command alone
   did not unblock it. Recheck dependencies/timers against full stock init.
3. Demonstrate receive-only power measurements, FCCH/SCH sync, BCCH decoding.
4. Decode remaining frame operations; implement bounded kernel scheduling
   and L1CTL, build/integrate OsmocomBB, implement SIM APDUs.
5. Establish calibrated transmit, registration, call control, microphone /
   earpiece and DSP speech path, then calls and SMS with the expected test.
6. Wi-Fi/BT/FM and mobile data remain separate incomplete integrations.

No placeholder status should stand in for any of those hardware results.

## Installation result

Owner explicitly authorized agent execution of this exact flash afterward.
On 2026-11-13, UserImg was written and all 18350080 bytes read back with
matching SHA256. Readback: agent-scratch/userimg-verify-20261113-161025.bin.
No BOOT0/BOOT1/KernelImg write. Boot and peripheral tests remain pending.

## Initial hardware check after installation

New kernel #10 confirmed over USB telnet; GUI process running. tail_mode=1.
Standard ping 3/3 and sizes 6/7/10/11 each 2/2 pass. SD mounts, with an
unclean FAT shutdown warning; no repair attempted. Command ioctl recognizes
the request and returns ENXIO while stopped, as designed. No DSP start or
radio experiment in this check. Sustained networking, serial packet lengths,
active command queue operation and sound still need device validation.
