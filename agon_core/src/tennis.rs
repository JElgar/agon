//! Tennis: how it is usually scored (see [`crate::racket`]).

use crate::racket::{RacketFormat, RacketSport};

/// Tennis's [`Sport`](crate::sport::Sport) implementation.
pub struct Tennis;

impl RacketSport for Tennis {
    /// Best of three sets to 6, advantage at deuce.
    fn default_format() -> RacketFormat {
        RacketFormat::tennis()
    }
}
