//! The Rune layer: screens written as Rune views (`view(state) -> El`) on
//! the phone. Rune's own crates need a GPU (docs/design-rune-drawer-claude.md
//! 2.1), so this is Rune's model natively: its element builders, keys,
//! roles and focus groups (with d-pad rules), rune-kit's components and
//! tokens, laid out by Rune's `rune-taffy` store and animated by
//! `rune-motion`'s `Scene`, painted with `gfx.rs` and the `ui.rs` routines.
//!
//! ```ignore
//! impl View for Power {
//!     fn title(&self) -> String { "Power".into() }
//!     fn view(&self, vx: &Vx, cx: &Cx) -> El {
//!         let k = vx.kit();
//!         col().w_full().h_full().px(k.gutter)
//!             .child(kit::list(k).role("menu")
//!                 .child(kit::list_row(k).key("off").on_press(act(OFF, 0)).child(text("Power off"))))
//!     }
//!     fn on(&mut self, a: Act, vx: &mut Vx, cx: &mut Cx) -> Nav { /* state changes only */ Nav::Stay }
//! }
//! // on the stack: Nav::Push(Box::new(ViewScreen::new(Power::default())))
//! ```
//!
//! | file | what |
//! |---|---|
//! | `el.rs` | `El` and its builders, keys (`Id`), actions (`Act`), colour tokens |
//! | `layout.rs` | flatten, rune-taffy commit and solve, pixel snap, text measure |
//! | `tree.rs` | the retained tree, reconcile by key into the `Scene`, scroll, focus |
//! | `focus.rs` | d-pad rules per role, geometric moves |
//! | `paint.rs` | the tree onto the canvas |
//! | `kit.rs` | rune-kit tokens and components over the `ui.rs` routines |
//! | `host.rs` | `View`, `Vx`, `ViewScreen` |

// the layer is an API for the screens still to move (phases 5-8); parts of it
// have no user yet (gfx.rs does the same)
#![allow(dead_code)]

pub mod el;
pub mod focus;
pub mod host;
pub mod kit;
pub mod layout;
pub mod paint;
pub mod tree;

#[allow(unused_imports)]
pub use el::{act, act_arg, act_tag, canvas, col, el, grid, icon, row, spacer, text, Act, El, Hl, Id, Tok, C};
pub use host::{View, ViewScreen, Vx};
#[allow(unused_imports)]
pub use kit::{type_, Kit};
#[allow(unused_imports)]
pub use layout::R;
