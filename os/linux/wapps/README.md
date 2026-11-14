# Bundled wasm apps

WeaverOS apps (weaver-sdk, `wasm32-unknown-unknown`) that ship in the Linux
image at `/usr/share/weaveros/apps`. wtui's Apps screen lists them, and any
`.wasm` copied to `/sdcard/apps`, and runs them in its wasm host
(`os/linux/tui/src/wasm.rs`: wasmi, with weaver-rt compiling in the
background).

Built from the original app sources (`runtime/apps/<name>` in the earlier
WeaverOS tree, kiaos_stuff), the same binaries the old interface ran:
notes, files, music (Media), sysinfo (System), terminal, diag
(Diagnostics), face (Watch Face), hello.

Left out on purpose: spin, faulty and sneaky (host robustness tests: an
endless loop, a trap, an undeclared import), home and watch-shell (the old
launcher), settings (wtui has its own), keyboard and pckb (wtui's USB
keyboard mode replaces them), vpn.
