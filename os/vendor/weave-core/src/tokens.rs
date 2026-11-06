//! Motion tokens: named starting points for spring and tween behaviour.
//!
//! These presets are **Weave's own**, not official Material tokens. They are
//! starting points that still need perceptual tuning per product: a spring
//! that feels right for a 40 px button overshoots badly on a 900 px panel.
//!
//! | Token | Stiffness | Damping ratio | Typical use |
//! |---|---:|---:|---|
//! | `fast_spatial` | 500 | 0.85 | press / hover / focus feedback |
//! | `default_spatial` | 300 | 0.80 | menus, cards, everyday movement |
//! | `expressive_spatial` | 220 | 0.65 | hero transitions with a soft bounce |
//! | `gentle_spatial` | 140 | 1.00 | large surfaces, restrained motion |
//! | `effects` | tween | – | opacity and colour, ~150 ms |

use crate::spring::{SpringConfig, DEFAULT_POSITION_EPSILON, DEFAULT_VELOCITY_EPSILON};
use crate::tween::{Easing, TweenConfig};

/// Spring configuration tuned for big center app icon / hero transitions.
pub const SPRING_HERO: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 240.0,
    damping_ratio: 0.72,
    position_epsilon: DEFAULT_POSITION_EPSILON,
    velocity_epsilon: DEFAULT_VELOCITY_EPSILON,
};

/// Spring configuration tuned for snappy arc and ring carousel stepping.
pub const SPRING_CAROUSEL: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 420.0,
    damping_ratio: 0.88,
    position_epsilon: DEFAULT_POSITION_EPSILON,
    velocity_epsilon: DEFAULT_VELOCITY_EPSILON,
};

/// Spring configuration tuned for ultra-responsive radial key press feedback.
pub const SPRING_KEY_PRESS: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 850.0,
    damping_ratio: 0.92,
    position_epsilon: DEFAULT_POSITION_EPSILON,
    velocity_epsilon: DEFAULT_VELOCITY_EPSILON,
};

/// Spring configuration tuned for gentle ambient breathing pulses.
pub const SPRING_BREATH: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 65.0,
    damping_ratio: 0.96,
    position_epsilon: DEFAULT_POSITION_EPSILON,
    velocity_epsilon: DEFAULT_VELOCITY_EPSILON,
};

/// A named motion preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MotionToken {
    /// Fast, barely-overshooting feedback for direct manipulation.
    FastSpatial,
    /// The everyday default for spatial movement.
    DefaultSpatial,
    /// Softer, more visible bounce for emphasised transitions.
    ExpressiveSpatial,
    /// Critically damped motion for large surfaces.
    GentleSpatial,
    /// Big center app icon / hero transitions.
    SpringHero,
    /// Snappy arc and ring carousel stepping.
    SpringCarousel,
    /// Ultra-responsive radial key press feedback.
    SpringKeyPress,
    /// Gentle ambient breathing pulse.
    SpringBreath,
    /// Short tween for opacity and colour effects.
    Effects,
}

/// Alias kept for the API sketched in `examples/API_SKETCH.rs`.
pub type MotionPreset = MotionToken;

impl MotionToken {
    /// Preset for big center app icon / hero transitions.
    pub const SPRING_HERO: MotionToken = MotionToken::SpringHero;
    /// Preset for snappy arc and ring carousel stepping.
    pub const SPRING_CAROUSEL: MotionToken = MotionToken::SpringCarousel;
    /// Preset for ultra-responsive radial key press feedback.
    pub const SPRING_KEY_PRESS: MotionToken = MotionToken::SpringKeyPress;
    /// Preset for gentle ambient breathing pulse.
    pub const SPRING_BREATH: MotionToken = MotionToken::SpringBreath;

    /// Every token, in a stable order.
    pub const ALL: [MotionToken; 9] = [
        MotionToken::FastSpatial,
        MotionToken::DefaultSpatial,
        MotionToken::ExpressiveSpatial,
        MotionToken::GentleSpatial,
        MotionToken::SpringHero,
        MotionToken::SpringCarousel,
        MotionToken::SpringKeyPress,
        MotionToken::SpringBreath,
        MotionToken::Effects,
    ];

    /// The token's snake_case name.
    pub fn name(self) -> &'static str {
        match self {
            MotionToken::FastSpatial => "fast_spatial",
            MotionToken::DefaultSpatial => "default_spatial",
            MotionToken::ExpressiveSpatial => "expressive_spatial",
            MotionToken::GentleSpatial => "gentle_spatial",
            MotionToken::SpringHero => "spring_hero",
            MotionToken::SpringCarousel => "spring_carousel",
            MotionToken::SpringKeyPress => "spring_key_press",
            MotionToken::SpringBreath => "spring_breath",
            MotionToken::Effects => "effects",
        }
    }

    /// The spring configuration described by the token.
    ///
    /// The [`MotionToken::Effects`] token has no spring flavour and returns
    /// `None`; use [`MotionToken::tween_config`] for it.
    pub fn spring_config(self) -> Option<SpringConfig> {
        let (stiffness, damping_ratio) = match self {
            MotionToken::FastSpatial => (500.0, 0.85),
            MotionToken::DefaultSpatial => (300.0, 0.80),
            MotionToken::ExpressiveSpatial => (220.0, 0.65),
            MotionToken::GentleSpatial => (140.0, 1.00),
            MotionToken::SpringHero => return Some(SPRING_HERO),
            MotionToken::SpringCarousel => return Some(SPRING_CAROUSEL),
            MotionToken::SpringKeyPress => return Some(SPRING_KEY_PRESS),
            MotionToken::SpringBreath => return Some(SPRING_BREATH),
            MotionToken::Effects => return None,
        };
        Some(SpringConfig::unit_mass(stiffness, damping_ratio).expect("valid token"))
    }

    /// The tween configuration described by the token.
    ///
    /// Spatial tokens have no tween flavour and return `None`.
    pub fn tween_config(self) -> Option<TweenConfig> {
        match self {
            MotionToken::Effects => Some(TweenConfig::new(0.15).with_easing(Easing::Linear)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_tokens_expose_a_spring() {
        for token in MotionToken::ALL {
            if token == MotionToken::Effects {
                assert!(token.spring_config().is_none());
            } else {
                let config = token.spring_config().expect("spatial token");
                assert!(config.mass > 0.0);
                assert!(config.stiffness > 0.0);
                assert!(config.damping_ratio >= 0.0);
            }
        }
    }

    #[test]
    fn effects_token_exposes_a_tween() {
        let config = MotionToken::Effects.tween_config().expect("effects token");
        assert!((config.duration - 0.15).abs() < 1e-12);
        assert!(MotionToken::DefaultSpatial.tween_config().is_none());
    }

    #[test]
    fn token_names_are_stable() {
        assert_eq!(MotionToken::FastSpatial.name(), "fast_spatial");
        assert_eq!(MotionToken::DefaultSpatial.name(), "default_spatial");
        assert_eq!(MotionToken::ExpressiveSpatial.name(), "expressive_spatial");
        assert_eq!(MotionToken::GentleSpatial.name(), "gentle_spatial");
        assert_eq!(MotionToken::SpringHero.name(), "spring_hero");
        assert_eq!(MotionToken::SpringCarousel.name(), "spring_carousel");
        assert_eq!(MotionToken::SpringKeyPress.name(), "spring_key_press");
        assert_eq!(MotionToken::SpringBreath.name(), "spring_breath");
        assert_eq!(MotionToken::Effects.name(), "effects");
    }

    #[test]
    fn watch_spring_tokens_have_expected_order_and_constants() {
        assert_eq!(MotionToken::SPRING_HERO.spring_config(), Some(SPRING_HERO));
        assert_eq!(
            MotionToken::SPRING_CAROUSEL.spring_config(),
            Some(SPRING_CAROUSEL)
        );
        assert_eq!(
            MotionToken::SPRING_KEY_PRESS.spring_config(),
            Some(SPRING_KEY_PRESS)
        );
        assert_eq!(
            MotionToken::SPRING_BREATH.spring_config(),
            Some(SPRING_BREATH)
        );
        assert!(SPRING_KEY_PRESS.omega() > SPRING_CAROUSEL.omega());
        assert!(SPRING_CAROUSEL.omega() > SPRING_HERO.omega());
        assert!(SPRING_HERO.omega() > SPRING_BREATH.omega());
    }

    #[test]
    fn spring_tokens_are_ordered_by_speed() {
        let fast = MotionToken::FastSpatial.spring_config().unwrap();
        let default = MotionToken::DefaultSpatial.spring_config().unwrap();
        let expressive = MotionToken::ExpressiveSpatial.spring_config().unwrap();
        let gentle = MotionToken::GentleSpatial.spring_config().unwrap();

        assert!(fast.omega() > default.omega());
        assert!(default.omega() > expressive.omega());
        assert!(expressive.omega() > gentle.omega());
    }
}
