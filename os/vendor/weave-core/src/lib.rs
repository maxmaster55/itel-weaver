//! # weave-core
//!
//! Renderer-independent motion primitives for the Weave engine.
//!
//! This crate contains **no** renderer, windowing, or framework coupling:
//! it only knows about numbers, time and the laws of motion.
//!
//! ## Contents
//!
//! | Module | Purpose |
//! |---|---|
//! | [`spring`] | exact-time damped-spring solver |
//! | [`value`] | [`Animated<T>`]: a spring-driven property of any interpolable type |
//! | [`tween`] | fixed-duration tweens and easing curves |
//! | [`tokens`] | named motion presets |
//! | [`clock`] | the shared monotonic clock and its gap policies |
//! | [`policy`] | accessibility policy (full / reduced / off motion) |
//! | [`scheduler`] | the animation registry and frame scheduler |
//! | [`engine`] | the application facing [`MotionEngine`] façade |
//! | [`snapshot`] | renderer-agnostic value snapshots |
//!
//! ## Design rules
//!
//! 1. **Retargetable.** Changing a destination never discards the current
//!    velocity, so interrupted animations continue instead of restarting.
//! 2. **Exact-time physics.** Springs are evaluated in closed form, so the
//!    result depends only on the timestamps, never on the frame rate.
//! 3. **Idle at rest.** Values report when they settled so schedulers can
//!    stop requesting frames.
//! 4. **Portable.** The crate has no third-party dependencies in `std`
//!    builds, works on `no_std` + `alloc`, and contains no `unsafe` code.
//!
//! ```
//! use weave_core::{Animated, SpringConfig, Vec2};
//!
//! let config = SpringConfig::unit_mass(300.0, 0.8)?;
//! let mut scale = Animated::new(Vec2::ONE, Vec2::splat(1.06), config);
//!
//! scale.advance(1.0 / 60.0);
//! let velocity = scale.velocity();
//!
//! scale.set_target(Vec2::ONE);
//! assert_eq!(scale.velocity(), velocity);
//! # Ok::<(), weave_core::SpringError>(())
//! ```
#![cfg_attr(not(feature = "std"), no_std)]
#![deny(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;

pub mod animatable;
pub mod cells;
pub mod clock;
pub mod decay;
pub mod engine;
pub mod error;
pub mod layout;
mod math;
pub mod policy;
pub mod renderer;
pub mod scheduler;
pub mod snapshot;
pub mod spring;
pub mod stagger;
pub mod tokens;
pub mod tween;
pub mod types;
pub mod value;

pub use animatable::Animatable;
pub use cells::{CellField, Disc, StepResponse};
pub use clock::{MotionClock, Tick, TimeGapPolicy};
pub use decay::{
    project_destination, project_destination_from, Decay, DEFAULT_DECAY_DECELERATION,
    DEFAULT_DECAY_VELOCITY_EPSILON,
};
pub use engine::MotionEngine;
pub use error::SpringError;
pub use layout::{
    lerp_angle_deg, overscroll, rubber_band, rubber_band_clamp, rubber_band_clamp_with_resistance,
    shortest_angle_delta, wrap_angle_deg, Angle, DEFAULT_RUBBER_BAND_DIMENSION,
    DEFAULT_RUBBER_BAND_RESISTANCE,
};
pub(crate) use layout::shortest_angle_delta_f64;
pub use policy::MotionPolicy;
pub use renderer::MotionRenderer;
pub use scheduler::{
    AnimatedValue, AnimationEvent, AnimationId, AnimationKind, AnimationSnapshot, MotionSnapshot,
    Scheduler,
};
pub use snapshot::ValueSnapshot;
pub use spring::{solve, Spring, SpringConfig, DEFAULT_POSITION_EPSILON, DEFAULT_VELOCITY_EPSILON};
pub use stagger::Stagger;
pub use tokens::{
    MotionPreset, MotionToken, SPRING_BREATH, SPRING_CAROUSEL, SPRING_HERO, SPRING_KEY_PRESS,
};
pub use tween::{Easing, Tween, TweenConfig};
pub use types::{Vec2, Vec4};
pub use value::Animated;

/// Version of the Weave engine this crate belongs to.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
