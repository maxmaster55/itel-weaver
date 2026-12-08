# loom-app-sdk (weaver-sdk)

The guest-side SDK for **Loom apps**: small WebAssembly modules that run on
the Weaver/Loom host (a keypad-driven 40×26 cell display). An app is a
`wasm32-unknown-unknown` module that draws and talks to the device only
through host functions, so **the import list is the capability list**: the
host refuses to link an import the app's manifest didn't declare.

```rust,ignore
loom_app_sdk::app! {
    manifest: r#"{"id":"hello","name":"Hello","short":"HELLO",
                  "group":"tools","capabilities":["screen"]}"#,
    render: |t_ms| {
        let mut c = loom_app_sdk::Column::new();
        c.title("Hello");
        c.text("drawn from wasm", loom_app_sdk::ink::MID);
    },
    on_key: |key| key == loom_app_sdk::key::OK,
}
```

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown            # core
cargo build --release --target wasm32-unknown-unknown --features motion
```

## What's in it

| | |
| --- | --- |
| **Drawing** | `draw_text`, `draw_char`, `draw_bar`, pixel helpers in `px`, and layout helpers: `Column`, `ui`, `views`, `round` (round-display layouts), `bigdigit`, `icons` (Google Material masks), `mascot`. |
| **Ink channels** | `ink::*`: one hue with brightness as hierarchy, plus reserved roles (`COLD` for off-device data, `ALERT` for destructive or billable actions). |
| **Input** | `key::*`, the physical keypad (arrows, OK, Back, soft keys, digits). |
| **Services** | `notify`, `audio`, `voice`, `prefs`, `alarm`, `background`, `http`, `fs`, `media`, `clock`, `wifi`, `bt`, `apps`, `system` and more; each needs the matching capability in the manifest. |
| **Motion** (feature) | `scroll` and `motion`: spring-driven scrolling and transitions using [weave-motion](https://github.com/maxmaster55/weave-motion)'s `weave-core` (no_std, `libm`). |

The SDK is `#![no_std]`; the `motion` feature adds a small allocator
(`dlmalloc`) for the wasm target.

## Relationship to the other Weaver libraries

This crate is specific to the Loom host. The general-purpose pieces it was
built from now live in their own crates that work in any Rust project:
[weave-motion](https://github.com/maxmaster55/weave-motion) (springs and
tweens), [weaver_ui](https://github.com/maxmaster55/weaver_ui) (generated UI
documents) and [weaver-icons](https://github.com/maxmaster55/weaver-icons).
The host-side loader is [weaver-rt](https://github.com/maxmaster55/weaver-rt).

See [EXTRACTION.md](EXTRACTION.md) for how this crate was split out of the
original tree.

## License

MIT. The Google Material icon assets are Apache-2.0; see
[assets/icons](assets/icons/README.md).
