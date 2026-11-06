# Reuse plan for native WeaverOS libraries

Primary upstreams checked on 2026-11-06. These are candidates for the real
Cortex-A7 RAM image; no simulator-only backend can establish device support.
Memory figures below are upstream claims or explicit estimates, not measured
phone budgets. Keep the existing soft-float C/Rust ABI; initially disable
SIMD, then benchmark hardware floating point/NEON separately.

| Need | Candidate and license | Memory/build fit and decision |
| --- | --- | --- |
| JPEG photographs | [TJpgDec R0.03](https://elm-chan.org/fsw/tjpgd/00index.html), permissive ChaN notice (retain copyright) | First choice: C99, approximately 3.5 KiB working area, block output and 1/2/4/8 scaling. RGB565 can go directly into a bounded picture buffer. Baseline JPEG only; progressive/lossless need an honest unsupported error. [Application notes](https://elm-chan.org/fsw/tjpgd/en/appnote.html). |
| WAV playback | [dr_wav](https://github.com/mackron/dr_libs/blob/35b5c392cc15456736c440a68dbe073178bbffe0/dr_wav.h), MIT-0 or public domain | Single C header; custom read/seek/tell and allocation callbacks; disable stdio. Stream short PCM blocks rather than loading a whole track. Start with PCM WAV; decoded-buffer size is an embedding choice, not a fixed upstream RAM guarantee. |
| MP3 playback | [dr_mp3](https://github.com/mackron/dr_libs/blob/35b5c392cc15456736c440a68dbe073178bbffe0/dr_mp3.h), MIT-0 or public domain | Convenient ready-made streaming/seek API, based on minimp3. `DR_MP3_NO_STDIO` and `DR_MP3_NO_SIMD` suit the first native build. Use custom allocation and bounded PCM queues; measure decoder state, allocation peak and underruns on device. Preferred complete streaming interface. |
| Smaller MP3 alternative | [minimp3](https://github.com/lieff/minimp3/tree/ea99364f61c14656440e8d77e9c233ccf3124633), CC0/public-domain dedication | Frame API avoids a custom codec. Upstream recommends about 16 KiB compressed input for reliable synchronization; maximum signed-16 PCM frame is 4,608 bytes, plus decoder state/stack. Floating-point internals require benchmarking. `MINIMP3_ONLY_MP3`/`MINIMP3_NO_SIMD` reduce scope. Choose this **instead of**, not alongside, dr_mp3. |
| PNG and progressive JPEG | [stb_image](https://github.com/nothings/stb/blob/d14d46f6b44456eb88beac58cba833a4135d4c89/stb_image.h), MIT or public domain | Useful later with `STBI_NO_STDIO`, JPEG/PNG-only selection, capped custom allocators and dimension checks. It allocates source-sized decoded images: scaling afterward does not cap memory. A 4,000×3,000 RGBA image alone is about 46 MiB, unsuitable for this phone. TJpgDec is a better first JPEG path. |
| Wasm apps | [Wasmi v2.0.0](https://github.com/wasmi-labs/wasmi/tree/2970aa871cc1001b57b267ccecdcd1e42306199e), MIT OR Apache-2.0 | Rust `no_std` interpreter with allocation, validation and fuel metering; no JIT or executable memory requirement. Rust ≥1.86. Start with defaults off, `stable`, `validate`, `portable-dispatch`; add only explicit `weaver` imports. Exclude WASI/std/wat/memory64 initially. [Feature definitions](https://github.com/wasmi-labs/wasmi/blob/2970aa871cc1001b57b267ccecdcd1e42306199e/crates/wasmi/Cargo.toml). |

Wasmi memory includes translated bytecode, runtime stacks and guest memory;
there is no verified fixed footprint for our workload. Set fuel per invocation,
module-byte limits, guest-memory limits and instance/table limits before
accepting app files. A provisional 1 MiB guest cap is an embedding decision,
not a promise that total runtime RAM is 1 MiB. Cross-build and measure against
the RAM image's 3 MiB code+BSS region and actual heap. The upstream
[usage guide](https://github.com/wasmi-labs/wasmi/blob/2970aa871cc1001b57b267ccecdcd1e42306199e/docs/usage.md)
contains an older 0.32 dependency example; use the pinned manifest/API instead
of copying its version literally.

## Reproducible source choices

The four Git hashes above were verified against the primary GitHub API;
Wasmi's hash is the published `v2.0.0` tag. Pin those exact revisions rather
than moving branches; they remain candidates until native cross-build/tests.
TJpgDec's author distributes archives rather than a canonical Git repository:
[`tjpgd3.zip`](https://elm-chan.org/fsw/tjpgd/arc/tjpgd3.zip) fetched for inspection
has SHA-256 `052fe3efbc9a8be29f31597ad009c5b51a4f6905878eb28569e0ab3d46d0c013`.
Record/apply the author's [May 2023 patch](https://elm-chan.org/fsw/tjpgd/patches.html)
if selecting the affected fast grayscale configuration. Retain source notices
and record configuration alongside every vendored library.

## Hardware work libraries do not replace

Image decoding can use the existing display and microSD path immediately.
Audio decoding produces PCM; sound still requires a verified UMS9117
speaker/codec/I²S/DMA path or working MOCOR audio calls, power/routing/volume
control and a bounded queue. A portable playback library cannot infer those
registers. MIDI/FM, calls, SMS and SIM services similarly still need real
hardware or stock-kernel APIs. Prefer existing verified vendor drivers and
MOCOR interfaces before implementing peripheral drivers from guesses.

Suggested sequence: baseline JPEG → PCM WAV output after audio hardware works
→ streaming MP3 → bounded PNG/progressive JPEG → metered Wasmi apps. Reuse
container/decoder code and keep device adapters small; benchmark each addition
on the RAM image before expanding formats.
