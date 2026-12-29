//! Padel: how it is usually scored (see [`crate::racket`]).

use crate::racket::{RacketFormat, RacketSport};

/// Padel's [`Sport`](crate::sport::Sport) implementation.
pub struct Padel;

impl RacketSport for Padel {
    /// As tennis, with a golden point at deuce.
    fn default_format() -> RacketFormat {
        RacketFormat {
            point_cap: Some(4),
            ..RacketFormat::tennis()
        }
    }
}
