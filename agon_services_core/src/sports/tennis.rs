//! Tennis: its stored record types and `SportRecord` impl.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize};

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
    /// Counts per player. Some stored scores have the match's list of
    /// `points` here instead, which is counted up on read.
    #[serde(default, alias = "points", deserialize_with = "player_stats_or_points")]
    pub player_stats: HashMap<String, TennisMatchStatsRecord>,
    #[serde(default)]
    pub second_serve: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_side_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winner_side_id: Option<String>,
}

fn player_stats_or_points<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<HashMap<String, TennisMatchStatsRecord>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        PlayerStats(HashMap<String, TennisMatchStatsRecord>),
        Points(Vec<TennisPointEventRecord>),
    }
    let points = match Stored::deserialize(deserializer)? {
        Stored::PlayerStats(stats) => return Ok(stats),
        Stored::Points(points) => points,
    };
    let mut out: HashMap<String, TennisMatchStatsRecord> = HashMap::new();
    for point in points {
        let (Some(player), Some(kind)) = (point.player_id, point.point_kind) else {
            continue;
        };
        let stats = out.entry(player).or_default();
        *match kind {
            TennisPointKindRecord::Ace => &mut stats.aces,
            TennisPointKindRecord::DoubleFault => &mut stats.double_faults,
            TennisPointKindRecord::Winner => &mut stats.winners,
            TennisPointKindRecord::UnforcedError => &mut stats.unforced_errors,
        } += 1;
    }
    Ok(out)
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
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TennisPointKindRecord {
    Ace,
    DoubleFault,
    Winner,
    UnforcedError,
}

/// Tennis: the marker type its sport traits are implemented for.
pub struct Tennis;

/// Implements `SportRecord` for a sport scored as tennis is (tennis itself
/// and padel), over tennis's stored types:
/// `tennis_sport_record!(Padel, "Padel");`
macro_rules! tennis_sport_record {
    ($sport:ident, $label:literal) => {
        impl $crate::sports::SportRecord for $sport {
            const LABEL: &'static str = $label;

            type ScoreRecord = $crate::sports::tennis::TennisScoreRecord;
            type FormatRecord = $crate::sports::tennis::TennisFormatRecord;
            type LiveEventRecord = $crate::sports::tennis::TennisLiveEventRecord;

            /// No personal bests.
            type BestsRecord = $crate::sports::tennis::TennisBestsRecord;

            type MatchStatsRecord = $crate::sports::tennis::TennisMatchStatsRecord;
            const MATCH_STATS_FIELDS: &'static [&'static str] =
                &["aces", "double_faults", "winners", "unforced_errors"];

            /// Counts the aces, double faults, winners and unforced errors the
            /// scorer attributed to this player. A result entered by hand has none.
            fn match_stats(
                score: &$crate::sports::tennis::TennisScoreRecord,
                player_ids: &[&str],
                _format: Option<&$crate::sports::tennis::TennisFormatRecord>,
                _side: &$crate::sports::tennis::TennisSideResultRecord,
            ) -> $crate::sports::tennis::TennisMatchStatsRecord {
                let mut out = $crate::sports::tennis::TennisMatchStatsRecord::default();
                for player in player_ids {
                    if let Some(stats) = score.player_stats.get(*player) {
                        <Self as $crate::sports::SportRecord>::add_match_stats(&mut out, stats);
                    }
                }
                out
            }

            fn add_match_stats(
                totals: &mut $crate::sports::tennis::TennisMatchStatsRecord,
                o: &$crate::sports::tennis::TennisMatchStatsRecord,
            ) {
                totals.aces += o.aces;
                totals.double_faults += o.double_faults;
                totals.winners += o.winners;
                totals.unforced_errors += o.unforced_errors;
            }

            type SideResultRecord = $crate::sports::tennis::TennisSideResultRecord;
            const SIDE_RESULT_FIELDS: &'static [&'static str] =
                &["sets_for", "sets_against", "games_for", "games_against"];

            fn side_result(
                score: &$crate::sports::tennis::TennisScoreRecord,
                side_id: &str,
            ) -> $crate::sports::tennis::TennisSideResultRecord {
                let mut out = $crate::sports::tennis::TennisSideResultRecord::default();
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

            fn add_side_result(
                totals: &mut $crate::sports::tennis::TennisSideResultRecord,
                o: &$crate::sports::tennis::TennisSideResultRecord,
            ) {
                totals.sets_for += o.sets_for;
                totals.sets_against += o.sets_against;
                totals.games_for += o.games_for;
                totals.games_against += o.games_against;
            }
        }
    };
}
pub(crate) use tennis_sport_record;

tennis_sport_record!(Tennis, "Tennis");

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dao::records::ScoreRecord;
    use crate::sports::SportRecord;

    fn score(player_stats: HashMap<String, TennisMatchStatsRecord>) -> TennisScoreRecord {
        TennisScoreRecord {
            sets: HashMap::from([("a".into(), vec![6, 3]), ("b".into(), vec![4, 6])]),
            sets_won: HashMap::from([("a".into(), 1), ("b".into(), 1)]),
            game_points: HashMap::new(),
            tiebreak: false,
            points_won: HashMap::new(),
            player_stats,
            second_serve: false,
            server_side_id: None,
            winner_side_id: None,
        }
    }

    fn stats(aces: u64, double_faults: u64) -> TennisMatchStatsRecord {
        TennisMatchStatsRecord {
            aces,
            double_faults,
            ..Default::default()
        }
    }

    #[test]
    fn match_stats_are_the_given_players_counts() {
        let s = score([("p1".into(), stats(3, 1)), ("p2".into(), stats(1, 0))].into());
        let side = Tennis::side_result(&s, "a");
        let of = |players: &[&str]| Tennis::match_stats(&s, players, None, &side);
        assert_eq!(of(&["p1"]), stats(3, 1));
        assert_eq!(of(&["p1", "p2"]), stats(4, 1));
        assert_eq!(of(&["p3"]), stats(0, 0));
    }

    #[test]
    fn a_stored_score_round_trips_through_dynamodb() {
        let record = ScoreRecord::Tennis(score([("p1".into(), stats(3, 1))].into()));
        let item: serde_dynamo::Item = serde_dynamo::to_item(&record).unwrap();
        let back: ScoreRecord = serde_dynamo::from_item(item).unwrap();
        assert_eq!(back, record);
    }

    /// The shape stored while the score kept every point.
    #[test]
    fn a_stored_list_of_points_reads_as_counts() {
        let at = "2026-12-20T10:00:00.000Z";
        let stored = serde_json::json!({
            "type": "tennis",
            "sets": {"a": [6, 3], "b": [4, 6]},
            "sets_won": {"a": 1, "b": 1},
            "points_won": {},
            "points": [
                {"side_id": "a", "player_id": "p1", "point_kind": "ace", "occurred_at": at},
                {"side_id": "b", "player_id": "p1", "point_kind": "double_fault", "occurred_at": at},
                {"side_id": "a", "player_id": "p1", "point_kind": "ace"},
                {"side_id": "a", "player_id": "p1", "occurred_at": at},
                {"side_id": "a", "point_kind": "ace"},
            ],
        });
        let expected = ScoreRecord::Tennis(score([("p1".into(), stats(2, 1))].into()));
        let item: serde_dynamo::Item = serde_dynamo::to_item(&stored).unwrap();
        assert_eq!(
            serde_dynamo::from_item::<_, ScoreRecord>(item).unwrap(),
            expected
        );
        let mut empty = stored;
        empty["points"] = serde_json::json!([]);
        assert_eq!(
            serde_json::from_value::<ScoreRecord>(empty).unwrap(),
            ScoreRecord::Tennis(score(HashMap::new()))
        );
    }

    #[test]
    fn a_stored_point_event_with_its_own_time_still_reads() {
        let event: TennisLiveEventRecord = serde_json::from_value(serde_json::json!({
            "kind": "point", "side_id": "a", "occurred_at": "2026-12-20T10:00:00.000Z",
        }))
        .unwrap();
        assert!(matches!(event, TennisLiveEventRecord::Point(p) if p.side_id == "a"));
    }

    #[test]
    fn side_result_sums_sets_and_games() {
        let s = score(HashMap::new());
        let r = Tennis::side_result(&s, "a");
        assert_eq!((r.sets_for, r.sets_against), (1, 1));
        assert_eq!((r.games_for, r.games_against), (9, 10));
    }
}
