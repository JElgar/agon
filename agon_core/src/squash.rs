//! Squash: how it is usually scored (see [`crate::racket`]).

use crate::racket::{RacketFormat, RacketPointEvent, RacketScore, RacketSport};

/// Squash's [`Sport`](crate::sport::Sport) implementation.
pub struct Squash;

impl RacketSport for Squash {
    /// Best of five games to 11, two clear.
    fn default_format() -> RacketFormat {
        RacketFormat::games(11, Some(3))
    }

    /// Winning a rally wins the serve.
    fn serve_changes(
        _: &RacketScore,
        point: &RacketPointEvent,
        server_side_id: &str,
        _: &RacketFormat,
    ) -> Option<bool> {
        Some(point.side_id != server_side_id)
    }
}
