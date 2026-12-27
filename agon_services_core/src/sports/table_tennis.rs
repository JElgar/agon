//! Table Tennis: its stored format and `SportRecord` impl. Scored by the rally, so
//! the rest is shared (see [`super::rally`]).

use serde::{Deserialize, Serialize};

use super::rally::{OpeningServeRecord, RallyPointEventRecord, rally_sport_record};

/// Stored form of `agon_core::table_tennis::TableTennisFormat`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TableTennisFormatRecord {
    /// `None` plays on until the scorer ends the match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub games_to_win: Option<u32>,
    pub points_per_game: u32,
}

/// Stored form of `agon_core::table_tennis::TableTennisLiveEvent`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TableTennisLiveEventRecord {
    Point(RallyPointEventRecord),
    OpeningServe(OpeningServeRecord),
}

/// Table Tennis: the marker type its sport traits are implemented for.
pub struct TableTennis;

rally_sport_record!(
    TableTennis,
    "Table Tennis",
    TableTennisFormatRecord,
    TableTennisLiveEventRecord
);
