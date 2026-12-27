//! Stored record types and the `SportRecord` impl shared by the rally-scored
//! sports (see `agon_core::rally`): badminton, squash and table tennis. Each
//! sport's own module holds its format record and marker type and calls
//! [`rally_sport_record!`].

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Stored form of `agon_core::rally::RallyScore`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RallyScoreRecord {
    /// Points per game per side, including the game in progress.
    #[serde(default)]
    pub games: HashMap<String, Vec<u32>>,
    #[serde(default)]
    pub games_won: HashMap<String, u32>,
    /// Every point recorded, in order.
    #[serde(default)]
    pub points: Vec<RallyPointEventRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_serve: Option<OpeningServeRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_side_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner_side_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RallyPointEventRecord {
    pub side_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_id: Option<String>,
    /// RFC3339, same string convention as `LiveEventRecord::occurred_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
}

/// Stored form of `agon_core::rally::OpeningServe`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpeningServeRecord {
    pub serving_side_id: String,
    pub receiving_side_id: String,
}

/// Stored live event of a rally sport that records only its points.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RallyLiveEventRecord {
    Point(RallyPointEventRecord),
}

/// One side's scoreline (see `SportRecord::SideResultRecord`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RallySideResultRecord {
    #[serde(default)]
    pub games_for: u64,
    #[serde(default)]
    pub games_against: u64,
    #[serde(default)]
    pub points_for: u64,
    #[serde(default)]
    pub points_against: u64,
}

impl RallySideResultRecord {
    pub const FIELDS: &'static [&'static str] =
        &["games_for", "games_against", "points_for", "points_against"];

    /// `side_id`'s scoreline in `score`.
    pub fn from_score(score: &RallyScoreRecord, side_id: &str) -> Self {
        let mut out = Self::default();
        for (id, games) in &score.games_won {
            if id == side_id {
                out.games_for += u64::from(*games);
            } else {
                out.games_against += u64::from(*games);
            }
        }
        for (id, games) in &score.games {
            let points: u64 = games.iter().map(|p| u64::from(*p)).sum();
            if id == side_id {
                out.points_for += points;
            } else {
                out.points_against += points;
            }
        }
        out
    }

    pub fn add(&mut self, other: &Self) {
        self.games_for += other.games_for;
        self.games_against += other.games_against;
        self.points_for += other.points_for;
        self.points_against += other.points_against;
    }
}

/// A rally sport's per-player counters: none, only the match outcome counts.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RallyMatchStatsRecord {}

/// A rally sport's single-match personal bests: none.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RallyBestsRecord {}

crate::personal_bests!(crate::dao::records::GenericSportStatsRecord {});

/// Implements `SportRecord` for a rally sport's marker type:
/// `rally_sport_record!(Squash, "Squash", SquashFormatRecord, RallyLiveEventRecord);`
macro_rules! rally_sport_record {
    ($sport:ident, $label:literal, $format:ty, $event:ty) => {
        impl $crate::sports::SportRecord for $sport {
            const LABEL: &'static str = $label;

            type ScoreRecord = $crate::sports::rally::RallyScoreRecord;
            type FormatRecord = $format;
            type LiveEventRecord = $event;
            type StatsRecord = $crate::dao::records::GenericSportStatsRecord;
            type MatchStatsRecord = $crate::sports::rally::RallyMatchStatsRecord;
            type BestsRecord = $crate::sports::rally::RallyBestsRecord;
            type SideResultRecord = $crate::sports::rally::RallySideResultRecord;

            const MATCH_STATS_FIELDS: &'static [&'static str] = &[];
            const SIDE_RESULT_FIELDS: &'static [&'static str] =
                $crate::sports::rally::RallySideResultRecord::FIELDS;

            fn contribution(
                _score: &Self::ScoreRecord,
                _player_ids: &[&str],
                _format: Option<&Self::FormatRecord>,
                _match_id: &str,
            ) -> Self::StatsRecord {
                Self::StatsRecord::default()
            }

            fn match_stats(
                _contribution: &Self::StatsRecord,
                _side: &Self::SideResultRecord,
            ) -> Self::MatchStatsRecord {
                Self::MatchStatsRecord::default()
            }

            fn add_match_stats(_totals: &mut Self::MatchStatsRecord, _o: &Self::MatchStatsRecord) {}

            fn side_result(score: &Self::ScoreRecord, side_id: &str) -> Self::SideResultRecord {
                Self::SideResultRecord::from_score(score, side_id)
            }

            fn add_side_result(totals: &mut Self::SideResultRecord, o: &Self::SideResultRecord) {
                totals.add(o);
            }
        }
    };
}
pub(crate) use rally_sport_record;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_result_sums_games_and_points() {
        let score = RallyScoreRecord {
            games: HashMap::from([("a".into(), vec![11, 7]), ("b".into(), vec![4, 11])]),
            games_won: HashMap::from([("a".into(), 1), ("b".into(), 1)]),
            ..Default::default()
        };
        let r = RallySideResultRecord::from_score(&score, "a");
        assert_eq!((r.games_for, r.games_against), (1, 1));
        assert_eq!((r.points_for, r.points_against), (18, 15));
    }
}
