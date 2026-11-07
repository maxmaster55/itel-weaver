# WeaverOS for itel IT9220

WeaverOS is a keypad-first phone interface for the itel IT9220, built around
a shared Rust shell and a native host on the phone's stock MOCOR kernel.
The device has an Unisoc UMS9117 Cortex-A7, 64 MB RAM and a 240×320 LCD.

## Current status

The owner has confirmed that the hosted shell boots, draws and navigates on
the real phone, including the screen-wake/key-ownership build `edc9189b`.
Calls, SMS and other stock services are still being integrated and verified.
Implemented bindings or passing emulator tests do not establish working
modem, audio or storage features. See the [latest handoff](docs/18-handoff.md)
and [Phase 2 continuation](docs/23-phase2-continuation.md).

The hosted image preserves the stock kernel and radio. Earlier boot loops
were traced to strict alignment checking: both our code and Rust's standard
library must be built with strict alignment. The [investigation](docs/22-hosted-reboot-findings.md)
records device results and repeatable offline checks.

## Development

Read [AGENTS.md](AGENTS.md) for setup, repository rules and RAM testing.
Use the pinned `nix develop .#kernel` toolchain; large scratch belongs under
`/mnt/data/agent-scratch`.

Shared UI tests (host rustup):

```sh
cd os
RUSTFLAGS="-Clinker-features=-lld" cargo test -p wp-living -p wp-shell
```

Build the hosted image from the repository root:

```sh
scripts/build-weaveros-host.sh
```

This is an offline build. It uses the pinned flake Rust toolchain and
`-Zbuild-std=core,alloc`; do not substitute prebuilt ARM standard libraries.
It requires the phone's own backed-up UserImg at the path documented in the
handoff. Stock firmware, phone dumps and generated UserImg images are local
inputs/artifacts and are not included in this repository.

## Layout

| Path | Purpose |
| --- | --- |
| `os/living`, `os/shell` | Framebuffer, text, motion and shared phone UI |
| `os/userimg` | Native MOCOR host and service integration |
| `os/phone`, `os/ramtest` | Separate RAM-mode experiments |
| `os/sim` | Desktop UI and media test harness |
| `os/vendor` | Vendored libraries and their provenance |
| `src/re`, `scripts` | Firmware analysis, checked image building and device tools |
| `docs` | Device facts, evidence, recovery and handoffs |

## Device writes

Never write BOOT0, BOOT1 or KernelImg. The supported firmware experiment is
UserImg-only, based on the phone's own backup. The owner runs
`scripts/userimg-write.sh IMAGE` only after approving the exact image/hash;
it verifies the write by readback. See [UserImg recovery](docs/14-userimg-recovery.md)
for the recovery evidence and procedure.

Holding `*` while reconnecting enters the stock download listener; the
scripts handle the transition to download mode. RAM-mode experiments are
separate from hosted UserImg and cannot supply the stock modem services.

Older reverse-engineering notes and `src/kernel` are historical research,
not instructions to replace the stock kernel. Current handoff and recovery
instructions take precedence over those earlier plans.
