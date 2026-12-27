//! Squash: its stored format and `SportRecord` impl. Scored by the rally, so
//! the rest is shared (see [`super::rally`]).

use serde::{Deserialize, Serialize};

use super::rally::{RallyLiveEventRecord, rally_sport_record};

/// Stored form of `agon_core::squash::SquashFormat`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SquashFormatRecord {
    /// `None` plays on until the scorer ends the match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub games_to_win: Option<u32>,
    pub points_per_game: u32,
}

/// Squash: the marker type its sport traits are implemented for.
pub struct Squash;

rally_sport_record!(Squash, "Squash", SquashFormatRecord, RallyLiveEventRecord);
