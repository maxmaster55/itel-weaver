//! The Claude app: a chat with Claude over the Messages API (design
//! docs/design-rune-drawer-claude.md, section 4). This is the part without a
//! screen: `conf` (claude.conf), `api` (request, SSE, errors), `store` (the
//! conversations on the card) and `worker` (the request thread the screen
//! polls). The screens come with phase 7; until then only the tests use it.
#![allow(dead_code)]

pub mod api;
pub mod conf;
pub mod store;
pub mod worker;
