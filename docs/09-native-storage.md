# Native microSD storage in the WeaverOS RAM image

Implemented and built on 2026-11-06. This is the real phone's C filesystem
adapter, not a simulator backend. `os/phone/storage.c` calls the UMS9117
SDIO0 driver directly. It exposes one removable microSD volume only; it
contains no internal-flash block device, flashing, formatting or partitioning
entry points. Deploy the image using the existing RAM loader only.

## Filesystem and build

The old reader accepted FAT32 only. The replacement uses FatFs R0.16,
upstream patch 2 with Zephyr fixes, vendored from
[`zephyrproject-rtos/fatfs`](https://github.com/zephyrproject-rtos/fatfs/tree/4f60a12c58c3de4246857ad87c40239ecd93349b),
commit `4f60a12c58c3de4246857ad87c40239ecd93349b`. Upstream source and its
permissive license notices are retained. `os/vendor/fatfs/VENDORED.txt`
records provenance; `ffconf.h` is the local configuration.

The build enables FAT12/16/32 and exFAT, UTF-8 long names (255 UTF-16 code
units, up to 765 UTF-8 bytes in directory listings), 512-byte sectors,
32-bit sector addresses, a shared sector cache and 16 object locks.
An aligned 512-byte bounce buffer protects the SDIO buffer alignment
requirements. Filesystem timestamps come from `wos_fat_time`, supplied by
the Rust phone adapter; the RAM clock starts at build time.

```
nix develop .#kernel -c os/phone/build.sh
```

This command passed with the native filesystem linked into
`os/phone/weaveros.bin` (200,664 bytes at the initial verification). Existing
fpdoom linker warnings about enum sizes, GNU-stack and RWX segments remain.

## Exact native-adapter verification

```
nix develop .#kernel -c os/phone/tests/test-storage.sh
```

The harness compiles the production `storage.c`, `fatfs.c` and `unicode.c`
with AddressSanitizer and UndefinedBehaviorSanitizer. Only the SDIO hardware
functions are replaced: every sector read/write goes to a generated disk
image with bounds checks. The test exercises the production mount, path,
read, write, list, copy, rename and recursive-delete code.

Images are generated with the pinned kernel shell's `dosfstools` and
`exfatprogs`, using 128 MiB volumes. A second copy of each volume is tested
behind an MBR partition starting at sector 2048. Independent read-only
`fsck.fat`/`fsck.exfat` checks inspect both layouts after operations.

| Format | Raw volume | MBR partition | Independent filesystem check |
| --- | --- | --- | --- |
| FAT16 | Pass | Pass | Clean |
| FAT32 | Pass | Pass | Clean |
| exFAT | Pass | Pass | Clean |

Checks include 19,000-byte multi-buffer file copies, offset reads and EOF,
empty files, overwrite refusal, explicit overwrite, 324-byte UTF-8 names,
eight-level recursive copy/delete, rename across folders, and persistence
after remount. FAT16/32 tests inspect the moved directory's actual on-disk
`..` cluster entry. Case, Unicode and FAT short-name aliases cannot bypass
the check against moving/copying a directory into its descendants. Missing
cards and injected read/write failures return errors. Drive prefixes, dot
components, trailing-dot/space aliases and attempts to remove the card root
are refused.

Scratch images and the test executable go under
`/mnt/data/agent-scratch/itel-storage`; successful image runs remove their
large images. No phone, USB device or internal flash is accessed by tests.

## Limits and live phone status

Live verification of this replacement on the phone is pending at the time
of writing. The previous running RAM image detected the SD card but its old
reader reported no supported FAT32 partition. Host image tests establish
filesystem compatibility and adapter behavior, but cannot establish SDIO
reliability on the physical card. The native replacement builds successfully
and is ready for a RAM load.

Operations are synchronous, so large copies can pause UI input. Copy/delete
are limited to depth 8 below the selected object and 20,000 processed
entries. The path buffer is 1,024 bytes. Directory listings stop at 4,096
entries; the current UI uses the same limit. Files larger than 2 GiB cannot
be opened through the current signed-size phone API, although FatFs itself
supports larger exFAT files. FAT12 is enabled but has not been independently
tested. GPT and sectors other than 512 bytes are not enabled.

Rename/move uses FatFs's real directory update and refuses overwriting an
existing destination. Recursive operations are not atomic: an error or
unplug can leave a partial copy or deletion, and failed low-level writes may
require checking the card on a computer. The adapter reports errors and
attempts to remove a failed partial destination file; it does not promise
rollback of an entire tree. Do not claim live card support until a new RAM
image has mounted and exercised the owner's actual card successfully.
