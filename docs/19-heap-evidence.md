# Exact kernel heap and floating-point evidence

Read-only boot-loop investigation, 2026-11-06. The phone was not accessed by
this investigator. Kernel source is the exact backup
`dump/hello-20261106-092734/kernel.bin`, SHA-256
`de89d6c9d8bd2f1b80e794d51c4ef1dfe7b5e7ed66be507f58c5501a12cf7207`.
Addresses below are actual runtime addresses, inspected in the exact kernel
IDA database and cross-checked against the dump/scatter decoder.

## Direct allocator failure introduced by ebceba9

`os/userimg/src/glue.c` in commit `ebceba9` changed both the state allocation
and Rust `malloc` from tag `0x44444444` to `0x33333333`.
Exact `SCI_ALLOC_APP` at Thumb pointer `0x8151e879` selects these byte pools:

| Tag | Pool structure | Initial configuration record | Heap name |
| --- | --- | --- | --- |
| `0x22222222` | `0x81c90344` | `0x81c2003c` | First/system dynamic heap |
| `0x33333333` | `0x81c9038c` | `0x81c20058` | Dynamic Base Heap |
| `0x44444444` | `0x81c903d4` | `0x81c20074` | Dynamic App Heap |

The initialized RAM is compressed in the kernel. `src/re/scatter.py` decodes
source `0x81a590ac` into `0x81c20000`, length `0x6e884`.
Each configuration record is seven little-endian words / 28 bytes:

```
record      kind block-config size       start      pool-pointer  name       max-used
81c2003c    0    00000000     001e5800   ffffffff   81c20228     819ec0fc   81c20260
81c20058    0    00000000     00019000   ffffffff   81c2022c     819ec110   81c20264
81c20074    0    00000000     00000000   ffffffff   81c20230     819ec124   81c20268
```

`0x81c20228/2c/30` contain the pool-structure addresses in the table above.
The strings at `0x819ec110` and `0x819ec124` are respectively
`Dynamic Base Heap` and `Dynamic App Heap`.

The zero App Heap size is **only its pre-initialization default**. Product
memory configuration at `0x810105a4` overrides it before heap creation:

```
810105cc  LDR   R1, =0x81c20000
810105ce  LDR   R0, =0x00b7b590
810105d0  ADDS  R1, #0x3c
810105d2  STR   R0, [R1,#0x40]     ; writes 0x81c2007c = App record +8
```

Thus the App Heap is configured as `0xb7b590 = 12,039,568 bytes`, approximately
11.48 MiB. Its currently free/largest contiguous space has not been measured.
The Base Heap remains configured as `0x19000 = 102,400 bytes`.

The product initializer is called at `0x80f335e2` by `0x80f335e0`, itself called
at `0x819481d6`. Pool creation runs through
`0x80f4e6e0 -> 0x8151a9aa -> 0x8151e40e -> 0x8151e334`.
The final initializer iterates the records, obtains backing memory for their
size, and calls `0x810dfcb0(pool, name, backing, size)`. The latter validates
its arguments and enters the ThreadX byte-pool creator at `0x80fbc4a8`.

`SCI_ALLOC_APP` first tries fixed block pools via `0x8151e584`. Those records
start at `0x81c20090`; the largest configured block is `0x640 = 1600` bytes,
and the terminator is at `0x81c201c4`. A 153600-byte framebuffer therefore
cannot use a fixed block pool. Its fallback with tag `0x33333333` is a byte
pool whose **total capacity is smaller than the allocation**. Allocator
metadata makes the mismatch larger, not smaller.

The kernel's own `LCD_GetMainBuffer` at `0x81010608` independently confirms
which heap stock uses for framebuffer-sized allocations:

```
SCI_MallocZeroed(153856, 0x44444444, "mem_prod.c", 181)
```

Its implementation is `0x8151ea6c`, which calls `SCI_ALLOC_APP` and clears
the resulting allocation. It is not a non-asserting allocation alternative.

WeaverOS constructs two 240x320 RGB565 framebuffers during initialization
(the shell last-frame snapshot and the OS framebuffer), each requiring
153600 bytes. The tested blob used 309608 bytes in the emulator's synthetic
heap across the existing test sequence. Choosing the 100 KiB Base Heap makes
the first large allocation impossible. This is a concrete startup defect;
no device exception log was collected to establish it as the only reset cause.

## Failure handling and allocator compatibility

`0x8151e878` uses `0x80e6a07c(pool, out, size, wait)` for byte-pool fallback.
Tag `0x33333333` passes wait=0; tags `0x22222222` and `0x44444444` use the
stock special wait value `0xaaaaaaaa`. On a failed allocation with a nonzero
error, the SCI wrapper calls assertion routine `0x815208c0`, with
`threadx_mem.c`, line 694. Do not assume this API simply returns null.

`0x80e6a07c` itself validates pool magic `0x42595445`, output pointer and
thread/interrupt context, then calls `0x80e6916c`. Direct use would bypass
SCI's metadata. Existing `SCI_FREE` at `0x8151ebe2` enters `0x8151ebaa`, which
requires a release-function pointer at user_pointer-4 and asserts if it does
not equal `0x8151e410`. **A raw ThreadX pool allocation cannot be passed to
the existing SCI_FREE wrapper.** A replacement allocator must prove matching
release semantics or use a reserved arena whose lifetime is the boot.

The Rust panic handler in the failing source allocates a formatted message
and then spins forever. It neither sets `panic_tripped` nor returns to stock.
The added C null check after `wos_init` cannot catch an infallible Rust
allocation failure or a stock allocator assertion. A claim that OOM always
falls back safely to stock is unsupported by this implementation.

## Independent floating-point context defect

Exact stock context-save instructions at both `0x80e66824` and `0x80e6a5dc`
are `VSTMDB R2!, {S0-S31}`, followed by FPSCR save. They preserve D0-D15,
not D16-D31.

The failing `os/userimg/weaveros-blob.elf` built at 16:30 contains 917
instructions mentioning D16-D31 or Q registers in IDA's analyzed code.
Examples in `wos_init` itself:

```
88cde670  VMOV.F64 D16, #1.0
88cde6ea  VSTR     D16, [R7,#0x80]
```

A task switch between production and use of such a value can corrupt it.
This violates the previously recorded D16-only register-file restriction
(`docs/15-userimg-integration.md`); the phrase D16-only there means sixteen
D registers, D0 through D15. It does not mean the individual register D16.
Disable NEON and the 32-register FP extension for all Rust dependencies and
use `-mfpu=vfpv3-d16` for C. Check the **final linked ELF**, including bundled
compiler/library code, for high registers. Compiler flags alone are not proof.

## What the emulation establishes

The existing `userimg_stage1_emu.py` was executed in memory with UserImg made
read/execute only and the initial stack pointer placed 51200 bytes above a
guarded stack base. All five existing checks passed; observed WeaverOS stack
use peaked at 1180 bytes in that sequence. No image or repository test source
was overwritten by that experiment.

It still mocked allocator availability, LCD/stock calls and scheduling.
Consequently it did not test the 100 KiB heap bound, real stock stack depth,
FP context switching or complete boot. The incoming-call case uses a
20-byte synthetic signal which exercises fallback, not the real 264-byte
Stage 2 receive path.

For the next bounded emulator check, enforce the selected pool identity,
reject any 153600-byte allocation from the 102400-byte Base Heap, and bound
App Heap allocations by its configured 12039568 bytes. Distinguish total
configured capacity from currently available space; runtime preflight must
check that separately and fail closed before entering Rust initialization.

## Final ELF floating-point check

`src/re/userimg_fp_check.py` checks executable ELF32/ARM function extents and
uses ARM `$a`, `$t` and `$d` mapping symbols to exclude literal pools. It
rejects D16-D31, all Q-register/NEON instructions and undecoded code spans.
Run it inside the pinned kernel shell:

```
nix develop .#kernel -c python3 src/re/userimg_fp_check.py os/userimg/weaveros-blob.elf
```

On the preserved failing ELF in
`/mnt/data/agent-scratch/weaveros-userimg/failed-26361d10/` it reported
**FAIL: 48297 instructions, 575 functions, 917 violations, zero decode gaps**.
On the parent's rebuilt ELF it reported
**PASS: 48513 instructions, 582 functions, zero violations, zero decode gaps**.
This verifies instruction selection; it does not establish complete device
boot, available heap headroom or stock service ABI correctness.

## Follow-up after the d5df candidate also reset: alignment and thread scope

The owner reported that the allocator/FP-fixed `d5df39cd...` candidate still
boot-looped. The earlier findings remain defects, but are not a complete
explanation of that second reset. No phone access was performed in this
follow-up.

The exact SCI allocator does **not** establish an eight-byte malloc contract:

```
8151e940  LDR   R4, [SP,...raw_byte_pool_result]
8151e942  ADDS  R4, #0x20
8151e946  ADR.W R0, (0x8151e410+1)
8151e94a  STM   R4!, {R0}      ; stores release callback, advances by four
...
8151ea36  MOV   R0, R4        ; returned user pointer
```

A byte-pool allocation returns its native pointer plus **36 bytes** to SCI's
caller. The fixed-block path similarly adds 32 bytes in `0x811955a2`, then
four bytes in the same SCI success path. ThreadX's byte allocation entry
`0x80e6916c` rounds requested size as `(size + 3) & ~3`, guaranteeing only
word alignment. There is no eight-byte alignment step in the SCI wrapper.

The failing Rust `CAlloc` forwards all layouts with alignment <=8 directly to
that native function. Rust objects containing `u64`/`f64` need eight-byte
alignment, so this assumption violates the allocator contract. Existing
emulation explicitly rounded every returned allocation to eight bytes and
therefore could not expose the mismatch. An alignment shim must preserve the
original SCI pointer for `SCI_FREE`; the existing >8-alignment branch already
uses the appropriate original-pointer pattern. Do not assume this defect
always causes a hardware alignment abort: that depends on emitted
instructions and processor configuration. It is nevertheless an ABI defect.

The current-thread slot address itself is corroborated: `0x80f376ec` invokes
the function at `current_thread + 96`, supplying the word at `+100`.
`0x8151a512` copies the pointed-to 12-byte startup record onto its own stack
before invoking the application entry. Reusing the parameter word while that
application remains running is consistent with these two readers; a claim
that no other code ever reads it still requires a complete audit.

There is a separate scope issue: `get_state()` dereferences any nonzero
entry-parameter value before establishing that the current thread is P_APP.
The four LCD-gate hooks live in generic GUI invalidation paths, whose thread
scope has not been proven. Exact `SCI_CreateThread` implementation
`0x8151a528` initializes a MOCOR block with magic `0x20021201` at offset zero
and thread ID at offset four, then gives ThreadX the block at offset eight.
Thus the words at `current_thread - 8` and `current_thread - 4` identify the
MOCOR wrapper and task ID. A check for P_APP ID 21 before looking through the
entry-parameter pointer can prevent treating another task's parameter as a
WeaverState pointer. This is a guard justified by the constructor, not proof
that the existing LCD hook actually ran on another task during the reset.

## Follow-up after the alignment-fixed 40ecc candidate also reset

The owner subsequently reported that the alignment-fixed `40ecc84e...` image
also reset, while the C-only `09a5bb9d...` animation booted. This does not
establish which Rust operation failed. Isolate initialization/rendering with
manual stages while continuing stock dispatch; do not auto-run another full
candidate based solely on a plausible static fix.

Additional exact-kernel checks found no evidence for a missing per-task FPU
enable:

- `0x80e66290` writes CPACR `0x00f00000`; `0x80e66298` writes FPEXC
  `0x40000000` (enable).
- A scan of IDA-defined kernel instructions found only this CPACR/FPEXC write
  pair and a duplicate pair at `0x81a90a0c/0x81a90a14`; no kernel FPEXC
  disabling write was found. This scan does not prove absence in undefined
  bytes or the entire UserImg.
- Task restore `0x80e69628..0x80e69630` unconditionally restores FPSCR and
  S0-S31; task entry `0x80f376ec` does not toggle FPU access. Disabling FPEXC
  globally would also break this existing stock restore path.

The normal P_APP entry stack also satisfies eight-byte alignment:

- Thread creation `0x80f32f60` reserves 136 bytes for FP state.
- Stack builder `0x80f3777c` places its initial register frame at
  `(stack_end & ~7) - 76`.
- Initial restore pops eight bytes of frame tags and 60 bytes of general
  registers, leaving entry SP at `(stack_end & ~7) - 8`, aligned to eight.
- `0x80f376ec` pushes eight bytes, MOCOR wrapper `0x8151a512` pushes 16,
  and APP_Task at `0x88a5fdf2` pushes 16 before its event loop.

The emulator's nominal 51200-byte stack omits the stock FP reservation and
initial frames, but the previously observed 1180-byte WeaverOS usage is far
below that difference. These checks reduce the likelihood of an unconditional
FPU-enable or stack-alignment problem; they do not replace the manual staged
device result.

A further unproven distinction is paging: a small C-only animation may touch
only the first appended code page, whereas Rust initialization accesses code
and literals several pages farther into the appended blob. Flat-memory
Unicorn emulation does not test the stock NAND pager. If initialization dies
before reaching its first native allocation or FP probe, independently test
execution and reads at deeper appended offsets before blaming Rust semantics.
