# Porting WeaverOS to another firmware build or phone

WeaverOS has three layers, and only the bottom one knows about a particular
firmware:

| Layer | Files | Firmware-specific? |
| --- | --- | --- |
| Shell (all screens, settings, motion) | `os/shell`, `os/living` | No. It only talks to hardware through the `Platform` trait (`os/shell/src/platform.rs`). |
| Platform glue (Rust) | `os/userimg/src/lib.rs`, `services.rs` | Only the MOCOR signal layouts (`APP_MN_*` structs and codes). No addresses. |
| Host and stock calls (C) | `os/userimg/src/host.c`, `glue.c` | Yes, but every address comes from the firmware map. |

## The firmware map

`os/userimg/src/fw.h` selects one file from `os/userimg/src/fw/`. That file
holds every stock address and constant the hosted build uses (`FW_*` names):
kernel services, LCD and backlight, the stock MMI functions the hooks wrap,
call/audio/FM entries, the P_APP task id and signal codes. `fw.h` refuses to
compile if a map leaves any name out.

The only map today is `fw/it9220-ls2404-20240815.h`, the phone's own build.
Moving the addresses into it did not change the compiled code: `host.c` and
`glue.c` produce byte-identical objects before and after (checked with clang
for Thumb-2, cortex-a7, `-mno-unaligned-access`).

**The stock PAC `Itel_IT9220_UMS9117_LS2404_EG_20240919` is not this build.**
Its UserImg and parts of its kernel are at other addresses (docs/24). A phone
flashed with that PAC, or any other phone, needs its own map.

## Steps for a new build

1. Back up the target's UserImg and KernelImg (`scripts/phone-backup.sh`).
2. Copy `fw/it9220-ls2404-20240815.h` to `fw/<phone>-<build>.h` and find each
   entry again in the new images (strings next to call sites, the veneer table,
   docs/05 and docs/15 methods). Keep the Thumb bit on function addresses.
3. Check it:
   `python3 src/re/fw_map_check.py os/userimg/src/fw/<name>.h --userimg user.bin --kernel kernel.bin`.
   It checks that every name is present, that the hook targets agree with the
   patch plan, and that each function address lands on a Thumb function entry
   (a leaf function can fail that last test; check those by hand).
4. Update the patch sites and blob address. These are still separate:
   `SITES`, `ENTRIES`, `BLOB_OFF` and `BACKUP` in `src/re/userimg_patch_plan.py`,
   and the link address in `os/userimg/userimg.ld` (it must equal the blob's
   load address). `fw_map_check.py` cross-checks the hook targets.
5. Build with `FW_CFLAGS='-DWOS_FW_MAP="fw/<name>.h"' scripts/build-weaveros-host.sh`,
   then run the FP/alignment verifiers as for any image.

A different screen size needs `FW_LCD_W`/`FW_LCD_H` and the shell's
`wp_living::fb::{W, H}` to change together; the shell layout assumes 240x320.

## Not covered by the map

The RAM-mode experiments (`os/phone`, `os/ramtest`) and the older
diagnostic images (`diag.c`, `stable.c`, `launch.c`, `boot_animation.c`)
still carry their own addresses. They are not part of the product image.
