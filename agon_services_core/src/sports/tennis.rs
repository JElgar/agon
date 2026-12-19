//! Tennis: its stored record types and `SportRecord` impl.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::SportRecord;
use crate::dao::records::GenericSportStatsRecord;

/// Tennis's stored score: the `ScoreRecord::Tennis` variant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TennisScoreRecord {
    /// Games per set per side, including the set in progress.
    #[serde(default)]
    pub sets: HashMap<String, Vec<u32>>,
    #[serde(default)]
    pub sets_won: HashMap<String, u32>,
    /// Points in the game or tiebreak in progress, per side.
    #[serde(default)]
    pub game_points: HashMap<String, u32>,
    #[serde(default)]
    pub tiebreak: bool,
    #[serde(default)]
    pub points_won: HashMap<String, u32>,
    /// Every point recorded, in order.
    #[serde(default)]
    pub points: Vec<TennisPointEventRecord>,
    #[serde(default)]
    pub second_serve: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_side_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner_side_id: Option<String>,
}

/// Stored form of `agon_core::tennis::TennisFormat`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TennisFormatRecord {
    pub sets_to_win: u32,
    pub games_per_set: u32,
    pub no_ad: bool,
    pub tiebreak_points: u32,
    pub final_set_match_tiebreak: bool,
    pub match_tiebreak_points: u32,
}

/// Stored form of `agon_core::tennis::TennisLiveEvent`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TennisLiveEventRecord {
    Point(TennisPointEventRecord),
    Fault(TennisFaultEventRecord),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TennisFaultEventRecord {
    pub side_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_id: Option<String>,
    /// RFC3339, same string convention as `LiveEventRecord::occurred_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TennisPointEventRecord {
    pub side_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_id: Option<String>,
    /// Named `point_kind`, not `kind`: `TennisLiveEventRecord`'s own
    /// `#[serde(tag = "kind")]` would otherwise fight this field over the
    /// same key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_kind: Option<TennisPointKindRecord>,
    /// RFC3339, same string convention as `LiveEventRecord::occurred_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TennisPointKindRecord {
    Ace,
    DoubleFault,
    Winner,
    UnforcedError,
}

/// Lifetime tennis stats (`stats.tennis` on the user's profile): the common
/// counters plus the shot counters a scorer records against a player.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TennisStatsRecord {
    #[serde(flatten)]
    pub common: GenericSportStatsRecord,
    #[serde(default)]
    pub aces: u64,
    #[serde(default)]
    pub double_faults: u64,
    #[serde(default)]
    pub winners: u64,
    #[serde(default)]
    pub unforced_errors: u64,
}

/// Tennis: the marker type its sport traits are implemented for.
pub struct Tennis;

impl SportRecord for Tennis {
    const LABEL: &'static str = "Tennis";

    type ScoreRecord = TennisScoreRecord;
    type FormatRecord = TennisFormatRecord;
    type LiveEventRecord = TennisLiveEventRecord;
    type StatsRecord = TennisStatsRecord;

    /// Counts the aces, double faults, winners and unforced errors the
    /// scorer attributed to this player. A result with no point log (a
    /// hand-entered one) contributes nothing.
    fn contribution(
        rec: &TennisScoreRecord,
        player_ids: &[&str],
        _format: Option<&TennisFormatRecord>,
        _match_id: &str,
    ) -> TennisStatsRecord {
        let mut out = TennisStatsRecord::default();
        for point in &rec.points {
            let Some(player) = point.player_id.as_deref() else {
                continue;
            };
            if !player_ids.contains(&player) {
                continue;
            }
            match point.point_kind {
                Some(TennisPointKindRecord::Ace) => out.aces += 1,
                Some(TennisPointKindRecord::DoubleFault) => out.double_faults += 1,
                Some(TennisPointKindRecord::Winner) => out.winners += 1,
                Some(TennisPointKindRecord::UnforcedError) => out.unforced_errors += 1,
                None => {}
            }
        }
        out
    }

    /// Tennis keeps no personal bests.
    type BestsRecord = TennisBestsRecord;

    type MatchStatsRecord = TennisMatchStatsRecord;
    const MATCH_STATS_FIELDS: &'static [&'static str] =
        &["aces", "double_faults", "winners", "unforced_errors"];

    fn match_stats(
        c: &TennisStatsRecord,
        _side: &TennisSideResultRecord,
    ) -> TennisMatchStatsRecord {
        TennisMatchStatsRecord {
            aces: c.aces,
            double_faults: c.double_faults,
            winners: c.winners,
            unforced_errors: c.unforced_errors,
        }
    }

    fn add_match_stats(totals: &mut TennisMatchStatsRecord, o: &TennisMatchStatsRecord) {
        totals.aces += o.aces;
        totals.double_faults += o.double_faults;
        totals.winners += o.winners;
        totals.unforced_errors += o.unforced_errors;
    }

    type SideResultRecord = TennisSideResultRecord;
    const SIDE_RESULT_FIELDS: &'static [&'static str] =
        &["sets_for", "sets_against", "games_for", "games_against"];

    fn side_result(score: &TennisScoreRecord, side_id: &str) -> TennisSideResultRecord {
        let mut out = TennisSideResultRecord::default();
        for (id, sets) in &score.sets_won {
            if id == side_id {
                out.sets_for += u64::from(*sets);
            } else {
                out.sets_against += u64::from(*sets);
            }
        }
        for (id, games) in &score.sets {
            let total: u64 = games.iter().map(|g| u64::from(*g)).sum();
            if id == side_id {
                out.games_for += total;
            } else {
                out.games_against += total;
            }
        }
        out
    }

    fn add_side_result(totals: &mut TennisSideResultRecord, o: &TennisSideResultRecord) {
        totals.sets_for += o.sets_for;
        totals.sets_against += o.sets_against;
        totals.games_for += o.games_for;
        totals.games_against += o.games_against;
    }
}

/// One side's tennis scoreline (see [`SportRecord::SideResultRecord`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TennisSideResultRecord {
    #[serde(default)]
    pub sets_for: u64,
    #[serde(default)]
    pub sets_against: u64,
    #[serde(default)]
    pub games_for: u64,
    #[serde(default)]
    pub games_against: u64,
}

/// Tennis's single-match personal bests: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TennisBestsRecord {}

/// One match's tennis counters (see [`SportRecord::MatchStatsRecord`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TennisMatchStatsRecord {
    #[serde(default)]
    pub aces: u64,
    #[serde(default)]
    pub double_faults: u64,
    #[serde(default)]
    pub winners: u64,
    #[serde(default)]
    pub unforced_errors: u64,
}

crate::personal_bests!(TennisStatsRecord {});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sports::SportContribution;

    fn point(
        side: &str,
        player: Option<&str>,
        kind: Option<TennisPointKindRecord>,
    ) -> TennisPointEventRecord {
        TennisPointEventRecord {
            side_id: side.into(),
            player_id: player.map(Into::into),
            point_kind: kind,
            occurred_at: None,
        }
    }

    fn score(points: Vec<TennisPointEventRecord>) -> TennisScoreRecord {
        TennisScoreRecord {
            sets: HashMap::from([("a".into(), vec![6, 3]), ("b".into(), vec![4, 6])]),
            sets_won: HashMap::from([("a".into(), 1), ("b".into(), 1)]),
            game_points: HashMap::new(),
            tiebreak: false,
            points_won: HashMap::new(),
            points,
            second_serve: false,
            server_side_id: None,
            winner_side_id: None,
        }
    }

    #[test]
    fn counts_only_this_players_attributed_shots() {
        let s = score(vec![
            point("a", Some("p1"), Some(TennisPointKindRecord::Ace)),
            point("a", Some("p1"), Some(TennisPointKindRecord::Winner)),
            point("b", Some("p1"), Some(TennisPointKindRecord::DoubleFault)),
            point("a", Some("p2"), Some(TennisPointKindRecord::Ace)),
            point("a", None, Some(TennisPointKindRecord::Ace)),
            point("a", Some("p1"), None),
        ]);
        let stats = Tennis::contribution(&s, &["p1"], None, "m1");
        assert_eq!((stats.aces, stats.winners, stats.double_faults), (1, 1, 1));
        let c = SportContribution::from_stats(&stats);
        assert_eq!(c.counters.get("aces"), Some(&1));
        assert!(!c.counters.contains_key("unforced_errors"));
    }

    #[test]
    fn side_result_sums_sets_and_games() {
        let s = score(Vec::new());
        let r = Tennis::side_result(&s, "a");
        assert_eq!((r.sets_for, r.sets_against), (1, 1));
        assert_eq!((r.games_for, r.games_against), (9, 10));
    }
}
