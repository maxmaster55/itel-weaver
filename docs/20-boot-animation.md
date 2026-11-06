# Separate native UserImg boot-animation diagnostic

The owner requested a minimal real-phone animation after two full WeaverOS
images reset at the itel logo. This diagnostic preserves the stock OS and
adds a small animated band. It is deliberately separate from the Rust shell.

`os/userimg/src/boot_animation.c` contains only C code and constants. There
is no private heap, mutable global state, Rust runtime or TCB state slot.
All stock external signals and LCD flushes pass through. The two MMI-update
hooks first call stock, then write a cyan block in the top 20 framebuffer
rows and invalidate that rectangle. Its horizontal position follows the
stock tick count. The stock update cadence determines animation speed;
there is no new timer, busy loop or promise of 30 fps.

```sh
bash scripts/build-userimg-animation.sh
```

Artifacts are under `/mnt/data/agent-scratch/weaveros-userimg-animation/`:
`animation.bin` is the tiny native blob; `user-animation.bin` is the complete
stock-shaped UserImg. The builder checks zero data/BSS, scans final FP
instructions and patches the exact phone backup at the same seven proven
hook sites. It never opens USB or writes a phone.

Reviewed image SHA-256:
`09a5bb9deb15efb114c753f44b836837e7b3a60e8cbad3a0751956985df830e9`.

The owner then explicitly authorized the agent to flash this exact
animation test. After a pre-write FDL2-start timeout, the retry wrote only
UserImg and verified the complete 18350080-byte read-back with that hash.
Read-back: `/mnt/data/agent-scratch/userimg-verify-20261106-165741.bin`.
The owner subsequently confirmed the animation appears on the phone, with
flicker alongside the stock UI. Physical boot and execution of this C-only
diagnostic are therefore confirmed. Stock redraws remain enabled in this
test, which is consistent with the observed competing display updates.

The native blob is 336 bytes. Final ELF scan: 123 instructions, eight
functions, zero forbidden FP instructions or decode gaps. The emulator
checks all seven hooks, original signal/LCD argument forwarding, stock
return values, callee-saved registers and stack, RX UserImg pages, two
time-dependent frames, and drawing confined to the top 20 rows. It passes.
These are offline checks, not proof of physical boot or actual LCD calls.

Only the owner may run `scripts/userimg-write.sh` with the exact reviewed
hash. If it boots normally, expect the stock UI with a moving cyan block
above it. Record whether the stock menu opens and keys still work. If it
resets too, restore the known-good stock UserImg and isolate the C hook and
display calls further before enabling Rust. BOOT0, BOOT1 and KernelImg
must remain untouched.
