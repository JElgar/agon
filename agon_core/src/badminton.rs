//! Badminton: how it is usually scored (see [`crate::racket`]).

use crate::racket::{RacketFormat, RacketPointEvent, RacketScore, RacketSport};

/// Badminton's [`Sport`](crate::sport::Sport) implementation.
pub struct Badminton;

impl RacketSport for Badminton {
    /// Best of three games to 21, two clear, first to 30 at 29 all.
    fn default_format() -> RacketFormat {
        RacketFormat {
            point_cap: Some(30),
            ..RacketFormat::games(21, Some(2))
        }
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
