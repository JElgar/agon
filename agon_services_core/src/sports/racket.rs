//! The `SportRecord` impl every racket sport shares: tennis, padel, badminton,
//! squash and table tennis. Their stored score, format and live events are
//! `agon_core::racket`'s own types. Each sport's own module holds its marker
//! type and calls [`racket_sport_record!`].

use agon_core::racket::RacketScore;
use serde::{Deserialize, Serialize};

/// One side's scoreline (see `SportRecord::SideResultRecord`). A match without
/// sets counts none.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RacketSideResultRecord {
    #[serde(default)]
    pub sets_for: u64,
    #[serde(default)]
    pub sets_against: u64,
    #[serde(default)]
    pub games_for: u64,
    #[serde(default)]
    pub games_against: u64,
    #[serde(default)]
    pub points_for: u64,
    #[serde(default)]
    pub points_against: u64,
}

impl RacketSideResultRecord {
    pub const FIELDS: &'static [&'static str] = &[
        "sets_for",
        "sets_against",
        "games_for",
        "games_against",
        "points_for",
        "points_against",
    ];

    /// `side_id`'s scoreline in `score`.
    pub fn from_score(score: &RacketScore, side_id: &str) -> Self {
        let mut out = Self::default();
        let mut tally = |id: &str, sets: u64, games: u64, points: u64| {
            let (s, g, p) = if id == side_id {
                (&mut out.sets_for, &mut out.games_for, &mut out.points_for)
            } else {
                (
                    &mut out.sets_against,
                    &mut out.games_against,
                    &mut out.points_against,
                )
            };
            *s += sets;
            *g += games;
            *p += points;
        };
        let sum = |counts: &[u32]| counts.iter().map(|n| u64::from(*n)).sum::<u64>();
        if score.has_sets() {
            for (id, sets) in &score.sets_won {
                tally(id, u64::from(*sets), 0, 0);
            }
            for (id, games) in &score.sets {
                tally(id, 0, sum(games), 0);
            }
            for (id, points) in &score.points_won {
                tally(id, 0, 0, u64::from(*points));
            }
        } else {
            for (id, games) in &score.games_won() {
                tally(id, 0, u64::from(*games), 0);
            }
            for (id, points) in &score.games {
                tally(id, 0, 0, sum(points));
            }
        }
        out
    }

    pub fn add(&mut self, o: &Self) {
        self.sets_for += o.sets_for;
        self.sets_against += o.sets_against;
        self.games_for += o.games_for;
        self.games_against += o.games_against;
        self.points_for += o.points_for;
        self.points_against += o.points_against;
    }
}

/// One match's counters for a player (see `SportRecord::MatchStatsRecord`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RacketMatchStatsRecord {
    #[serde(default)]
    pub aces: u64,
    #[serde(default)]
    pub double_faults: u64,
    #[serde(default)]
    pub winners: u64,
    #[serde(default)]
    pub unforced_errors: u64,
}

impl RacketMatchStatsRecord {
    pub const FIELDS: &'static [&'static str] =
        &["aces", "double_faults", "winners", "unforced_errors"];

    /// The aces, double faults, winners and unforced errors the scorer
    /// attributed to `player_ids`. A result entered by hand has none.
    pub fn from_score(score: &RacketScore, player_ids: &[&str]) -> Self {
        let mut out = Self::default();
        for stats in player_ids
            .iter()
            .filter_map(|id| score.player_stats.get(*id))
        {
            out.add(&Self {
                aces: stats.aces.into(),
                double_faults: stats.double_faults.into(),
                winners: stats.winners.into(),
                unforced_errors: stats.unforced_errors.into(),
            });
        }
        out
    }

    pub fn add(&mut self, o: &Self) {
        self.aces += o.aces;
        self.double_faults += o.double_faults;
        self.winners += o.winners;
        self.unforced_errors += o.unforced_errors;
    }
}

/// Racket sports keep no personal bests.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RacketBestsRecord {}

/// Implements `SportRecord` for a racket sport's marker type:
/// `racket_sport_record!(Squash, "Squash");`
macro_rules! racket_sport_record {
    ($sport:ident, $label:literal) => {
        impl $crate::sports::SportRecord for $sport {
            const LABEL: &'static str = $label;

            type ScoreRecord = agon_core::racket::RacketScore;
            type FormatRecord = agon_core::racket::RacketFormat;
            type LiveEventRecord = agon_core::racket::RacketLiveEvent;
            type MatchStatsRecord = $crate::sports::racket::RacketMatchStatsRecord;
            type BestsRecord = $crate::sports::racket::RacketBestsRecord;
            type SideResultRecord = $crate::sports::racket::RacketSideResultRecord;

            const MATCH_STATS_FIELDS: &'static [&'static str] =
                $crate::sports::racket::RacketMatchStatsRecord::FIELDS;
            const SIDE_RESULT_FIELDS: &'static [&'static str] =
                $crate::sports::racket::RacketSideResultRecord::FIELDS;

            fn match_stats(
                score: &Self::ScoreRecord,
                player_ids: &[&str],
                _format: Option<&Self::FormatRecord>,
                _side: &Self::SideResultRecord,
            ) -> Self::MatchStatsRecord {
                Self::MatchStatsRecord::from_score(score, player_ids)
            }

            fn add_match_stats(totals: &mut Self::MatchStatsRecord, o: &Self::MatchStatsRecord) {
                totals.add(o);
            }

            fn side_result(score: &Self::ScoreRecord, side_id: &str) -> Self::SideResultRecord {
                Self::SideResultRecord::from_score(score, side_id)
            }

            fn add_side_result(totals: &mut Self::SideResultRecord, o: &Self::SideResultRecord) {
                totals.add(o);
            }
        }
    };
}
pub(crate) use racket_sport_record;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use agon_core::racket::{RacketLiveEvent, RacketPlayerStats, RacketScore};

    use super::*;
    use crate::dao::records::ScoreRecord;

    fn score() -> RacketScore {
        RacketScore {
            sets: HashMap::from([("a".into(), vec![6, 3]), ("b".into(), vec![4, 6])]),
            sets_won: HashMap::from([("a".into(), 1), ("b".into(), 1)]),
            player_stats: HashMap::from([("p1".into(), stats(3, 1)), ("p2".into(), stats(1, 0))]),
            ..Default::default()
        }
    }

    fn stats(aces: u32, double_faults: u32) -> RacketPlayerStats {
        RacketPlayerStats {
            aces,
            double_faults,
            ..Default::default()
        }
    }

    #[test]
    fn match_stats_are_the_given_players_counts() {
        let s = score();
        let of = |players: &[&str]| {
            let m = RacketMatchStatsRecord::from_score(&s, players);
            (m.aces, m.double_faults)
        };
        assert_eq!(of(&["p1"]), (3, 1));
        assert_eq!(of(&["p1", "p2"]), (4, 1));
        assert_eq!(of(&["p3"]), (0, 0));
    }

    #[test]
    fn a_stored_score_round_trips_through_dynamodb() {
        let record = ScoreRecord::Tennis(score());
        let item: serde_dynamo::Item = serde_dynamo::to_item(&record).unwrap();
        let back: ScoreRecord = serde_dynamo::from_item(item).unwrap();
        assert_eq!(back, record);
    }

    /// The shapes stored for tennis and for the games-only sports.
    #[test]
    fn stored_scores_and_events_still_read() {
        let stored = serde_json::json!({
            "type": "tennis",
            "sets": {"a": [6]},
            "points": [{"side_id": "a", "player_id": "p1", "point_kind": "ace"}],
        });
        let item: serde_dynamo::Item = serde_dynamo::to_item(&stored).unwrap();
        let ScoreRecord::Tennis(back) = serde_dynamo::from_item(item).unwrap() else {
            panic!("expected tennis")
        };
        assert_eq!(back.player_stats["p1"].aces, 1);

        let stored = serde_json::json!({"type": "squash", "games": {"a": [11, 3], "b": [4, 5]}});
        let item: serde_dynamo::Item = serde_dynamo::to_item(&stored).unwrap();
        let ScoreRecord::Squash(back) = serde_dynamo::from_item(item).unwrap() else {
            panic!("expected squash")
        };
        assert_eq!(back.games["a"], vec![11, 3]);

        let event: RacketLiveEvent = serde_json::from_value(serde_json::json!({
            "kind": "point", "side_id": "a", "server_side_id": "b",
        }))
        .unwrap();
        assert!(matches!(event, RacketLiveEvent::Point(p) if p.server_side_id.is_some()));
    }

    #[test]
    fn side_result_sums_sets_and_games() {
        let r = RacketSideResultRecord::from_score(&score(), "a");
        assert_eq!((r.sets_for, r.sets_against), (1, 1));
        assert_eq!((r.games_for, r.games_against), (9, 10));
    }

    #[test]
    fn side_result_sums_games_and_points_without_sets() {
        let score = RacketScore {
            games: HashMap::from([("a".into(), vec![11, 7, 3]), ("b".into(), vec![4, 11, 2])]),
            ..Default::default()
        };
        let r = RacketSideResultRecord::from_score(&score, "a");
        assert_eq!((r.games_for, r.games_against), (1, 1));
        assert_eq!((r.points_for, r.points_against), (21, 17));
    }
}
