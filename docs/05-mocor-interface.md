# MOCOR KernelImg ↔ UserImg interface

Findings from the phone's own dumps (`dump/hello-20261106-092734/kernel.bin`,
`dump/backup-20261106-093440/user.bin`), 2026-11-06. Scripts in `src/re/`.

## Load addresses (proved)

| Image | Address of file offset 0 (DHTB header) | First code | Evidence |
|---|---|---|---|
| KernelImg | `0x80E65E00` | `0x80E66000` (ARM vectors, reset → `0x80E6624C`) | 1257 of 2003 UserImg import veneers land on function prologues at this base; the next best base scores 36 (`imports.py`) |
| UserImg | `0x88000000` | `0x88000200` (Thumb) | 5907 of 10965 in-range code pointers land on prologues; ±0x200 scores ≤129 (`verify.py`) |

## UserImg → kernel: an import veneer table (proved)

UserImg never branches into the kernel directly (`blscan.py`: no consistent
out-of-image BL targets). It calls 2003 ARM veneers between file offsets
`0xd9194` and `0xb4a70c`:

```
ldr pc, [pc, #-4]
.word <absolute kernel address>     ; e.g. 0x81523069 (Thumb)
```

The most called veneers (16k, 10k, 9k call sites) sit at `0xda250`–`0xda288`;
they are almost certainly trace/assert/memory helpers.

## Kernel → UserImg (observed, not yet decoded)

The kernel holds absolute pointers into `0x88xxxxxx` (`kentry.py` style scan),
including runs of function pointers around `0x81a8f08c` — likely the table
through which the kernel starts the MMI and delivers callbacks.

## What this means for WeaverOS

- Our layer can call the stock kernel (calls, SMS, data, battery, RTC) the
  same way the stock MMI does: through absolute addresses, valid for this
  exact kernel build (phone build Aug 15 2024). A different kernel build
  needs a new address map, so the map must be generated, not hand-written.
- Next: name the veneers (IDA with both images at these bases; trace
  strings next to each call site), then find the MMI entry and the
  registration table.
