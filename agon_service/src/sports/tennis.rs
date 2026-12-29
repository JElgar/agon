//! Tennis: its API types and `Sport` impl. The score, format, events and fold
//! are `agon_core::tennis`'s own types, used directly as the API's wire types.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use poem_openapi::Object;

use agon_services_core::sports::tennis::{
    Tennis, TennisBestsRecord, TennisFaultEventRecord, TennisFormatRecord, TennisLiveEventRecord,
    TennisMatchStatsRecord, TennisPointEventRecord, TennisPointKindRecord, TennisScoreRecord,
    TennisSideResultRecord,
};

use agon_core::sport::Sport as CoreSport;
use agon_core::tennis as scoring;

pub use agon_core::tennis::{
    TennisFaultEvent, TennisFormat, TennisLiveEvent, TennisPlayerStats, TennisPointEvent,
    TennisPointKind,
};

/// Declares the `Sport` impl of a sport scored as tennis is (tennis itself
/// and padel): `core` is its `agon_core` marker type. The score, stats and
/// stored types are tennis's; the sport brings its own score wrapper, format
/// and event types, as the API needs distinct ones.
macro_rules! tennis_sport {
    (
        $sport:ident, core: $core:ty, score: $score:ident, format: $format:ident,
        event: $event:ident
    ) => {
        impl $crate::sports::Sport for $sport {
            type Score = $score;
            type Format = $format;
            type LiveEvent = $event;
            type MatchStats = TennisMatchStats;
            type Bests = TennisBests;
            type SideResult = TennisSideResult;

            fn new_score(side_ids: &[String]) -> $score {
                $score {
                    inner: <$core as CoreSport>::new_score(side_ids),
                    players: HashMap::new(),
                }
            }

            fn apply_event(
                score: &mut $score,
                occurred_at: DateTime<Utc>,
                event: &$event,
                format: Option<&$format>,
            ) {
                <$core as CoreSport>::apply_event(&mut score.inner, occurred_at, event, format);
            }

            fn winner(score: &$score, side_ids: &[String]) -> Option<String> {
                <$core as CoreSport>::winner(&score.inner, side_ids)
            }

            fn side_ids(score: &$score) -> Vec<&str> {
                score.sets.keys().map(|k| k.as_str()).collect()
            }

            fn player_ids(score: &$score) -> Vec<String> {
                score.player_stats.keys().cloned().collect()
            }

            fn resolve_ids(
                s: &$score,
                side_ids: &HashMap<String, String>,
                player_ids: &HashMap<String, String>,
            ) -> Option<$score> {
                let map = |client_id: &str| side_ids.get(client_id).cloned();
                let by_side = |m: &HashMap<String, u32>| -> Option<HashMap<String, u32>> {
                    m.iter().map(|(k, v)| Some((map(k)?, *v))).collect()
                };
                let sets = s
                    .sets
                    .iter()
                    .map(|(k, v)| Some((map(k)?, v.clone())))
                    .collect::<Option<HashMap<_, _>>>()?;
                let player_stats = s
                    .player_stats
                    .iter()
                    .map(|(id, stats)| Some((player_ids.get(id)?.clone(), stats.clone())))
                    .collect::<Option<HashMap<_, _>>>()?;
                Some($score {
                    inner: scoring::TennisScore {
                        sets,
                        sets_won: by_side(&s.sets_won)?,
                        game_points: by_side(&s.game_points)?,
                        tiebreak: s.tiebreak,
                        points_won: by_side(&s.points_won)?,
                        player_stats,
                        second_serve: s.second_serve,
                        server_side_id: match &s.server_side_id {
                            Some(id) => Some(map(id)?),
                            None => None,
                        },
                        winner_side_id: match &s.winner_side_id {
                            Some(id) => Some(map(id)?),
                            None => None,
                        },
                    },
                    players: HashMap::new(),
                })
            }

            fn set_players(
                score: &mut $score,
                resolved: HashMap<String, crate::models::RosterPreviewPlayer>,
            ) {
                score.players = resolved;
            }

            fn score_to_record(s: &$score) -> TennisScoreRecord {
                TennisScoreRecord {
                    sets: s.sets.clone(),
                    sets_won: s.sets_won.clone(),
                    game_points: s.game_points.clone(),
                    tiebreak: s.tiebreak,
                    points_won: s.points_won.clone(),
                    player_stats: s
                        .player_stats
                        .iter()
                        .map(|(id, stats)| (id.clone(), player_stats_to_record(stats)))
                        .collect(),
                    second_serve: s.second_serve,
                    server_side_id: s.server_side_id.clone(),
                    winner_side_id: s.winner_side_id.clone(),
                }
            }

            fn score_from_record(rec: &TennisScoreRecord) -> $score {
                $score {
                    inner: scoring::TennisScore {
                        sets: rec.sets.clone(),
                        sets_won: rec.sets_won.clone(),
                        game_points: rec.game_points.clone(),
                        tiebreak: rec.tiebreak,
                        points_won: rec.points_won.clone(),
                        player_stats: rec
                            .player_stats
                            .iter()
                            .map(|(id, stats)| (id.clone(), player_stats_from_record(stats)))
                            .collect(),
                        second_serve: rec.second_serve,
                        server_side_id: rec.server_side_id.clone(),
                        winner_side_id: rec.winner_side_id.clone(),
                    },
                    // Not stored — `crate::hydrate::hydrate_score_players` fills this afterward.
                    players: HashMap::new(),
                }
            }

            fn format_to_record(f: &$format) -> TennisFormatRecord {
                TennisFormatRecord {
                    sets_to_win: f.sets_to_win,
                    games_per_set: f.games_per_set,
                    no_ad: f.no_ad,
                    tiebreak_points: f.tiebreak_points,
                    final_set_match_tiebreak: f.final_set_match_tiebreak,
                    match_tiebreak_points: f.match_tiebreak_points,
                }
            }

            fn format_from_record(f: &TennisFormatRecord) -> $format {
                $format {
                    sets_to_win: f.sets_to_win,
                    games_per_set: f.games_per_set,
                    no_ad: f.no_ad,
                    tiebreak_points: f.tiebreak_points,
                    final_set_match_tiebreak: f.final_set_match_tiebreak,
                    match_tiebreak_points: f.match_tiebreak_points,
                }
            }

            fn live_event_to_record(event: &$event) -> TennisLiveEventRecord {
                match event {
                    $event::Point(p) => TennisLiveEventRecord::Point(point_to_record(p)),
                    $event::Fault(f) => TennisLiveEventRecord::Fault(TennisFaultEventRecord {
                        side_id: f.side_id.clone(),
                        player_id: f.player_id.clone(),
                    }),
                }
            }

            fn live_event_from_record(rec: &TennisLiveEventRecord) -> $event {
                match rec {
                    TennisLiveEventRecord::Point(p) => $event::Point(point_from_record(p)),
                    TennisLiveEventRecord::Fault(f) => $event::Fault(TennisFaultEvent {
                        side_id: f.side_id.clone(),
                        player_id: f.player_id.clone(),
                    }),
                }
            }

            fn bests_from_record(_: &TennisBestsRecord) -> TennisBests {
                TennisBests {}
            }

            fn match_stats_from_record(rec: &TennisMatchStatsRecord) -> TennisMatchStats {
                TennisMatchStats {
                    aces: rec.aces,
                    double_faults: rec.double_faults,
                    winners: rec.winners,
                    unforced_errors: rec.unforced_errors,
                }
            }

            fn side_result_from_record(rec: &TennisSideResultRecord) -> TennisSideResult {
                TennisSideResult {
                    sets_for: rec.sets_for,
                    sets_against: rec.sets_against,
                    games_for: rec.games_for,
                    games_against: rec.games_against,
                }
            }
        }
    };
}
pub(crate) use tennis_sport;

tennis_sport!(
    Tennis,
    core: scoring::Tennis,
    score: TennisScore,
    format: TennisFormat,
    event: TennisLiveEvent
);

// ---- API types ----------------------------------------------------------

/// A tennis score: the shared score plus live name/avatar for every player id
/// referenced anywhere in it (the players with counts), keyed by
/// that same (match-scoped) player id. Same mechanism and rationale as
/// `FootballScore.players`.
#[derive(Object)]
pub(crate) struct TennisScore {
    #[oai(flatten)]
    pub(crate) inner: scoring::TennisScore,
    pub(crate) players: HashMap<String, crate::models::RosterPreviewPlayer>,
}

impl std::ops::Deref for TennisScore {
    type Target = scoring::TennisScore;
    fn deref(&self) -> &scoring::TennisScore {
        &self.inner
    }
}

impl std::ops::DerefMut for TennisScore {
    fn deref_mut(&mut self) -> &mut scoring::TennisScore {
        &mut self.inner
    }
}

/// Tennis keeps no personal bests.
#[derive(Object)]
pub struct TennisBests {}

/// Tennis counters summed over a set of matches, for a team or a player.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct TennisMatchStats {
    pub aces: u64,
    pub double_faults: u64,
    pub winners: u64,
    pub unforced_errors: u64,
}

/// A team's tennis scoreline summed over a set of matches.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct TennisSideResult {
    pub sets_for: u64,
    pub sets_against: u64,
    pub games_for: u64,
    pub games_against: u64,
}

// ---- Record mapping helpers ---------------------------------------------

pub(crate) fn kind_to_record(kind: &TennisPointKind) -> TennisPointKindRecord {
    match kind {
        TennisPointKind::Ace => TennisPointKindRecord::Ace,
        TennisPointKind::DoubleFault => TennisPointKindRecord::DoubleFault,
        TennisPointKind::Winner => TennisPointKindRecord::Winner,
        TennisPointKind::UnforcedError => TennisPointKindRecord::UnforcedError,
    }
}

pub(crate) fn kind_from_record(rec: &TennisPointKindRecord) -> TennisPointKind {
    match rec {
        TennisPointKindRecord::Ace => TennisPointKind::Ace,
        TennisPointKindRecord::DoubleFault => TennisPointKind::DoubleFault,
        TennisPointKindRecord::Winner => TennisPointKind::Winner,
        TennisPointKindRecord::UnforcedError => TennisPointKind::UnforcedError,
    }
}

pub(crate) fn player_stats_to_record(s: &TennisPlayerStats) -> TennisMatchStatsRecord {
    TennisMatchStatsRecord {
        aces: s.aces.into(),
        double_faults: s.double_faults.into(),
        winners: s.winners.into(),
        unforced_errors: s.unforced_errors.into(),
    }
}

pub(crate) fn player_stats_from_record(rec: &TennisMatchStatsRecord) -> TennisPlayerStats {
    let count = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    TennisPlayerStats {
        aces: count(rec.aces),
        double_faults: count(rec.double_faults),
        winners: count(rec.winners),
        unforced_errors: count(rec.unforced_errors),
    }
}

pub(crate) fn point_to_record(p: &TennisPointEvent) -> TennisPointEventRecord {
    TennisPointEventRecord {
        side_id: p.side_id.clone(),
        player_id: p.player_id.clone(),
        point_kind: p.point_kind.as_ref().map(kind_to_record),
    }
}

pub(crate) fn point_from_record(rec: &TennisPointEventRecord) -> TennisPointEvent {
    TennisPointEvent {
        side_id: rec.side_id.clone(),
        player_id: rec.player_id.clone(),
        point_kind: rec.point_kind.as_ref().map(kind_from_record),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sports::Sport;
    use chrono::TimeZone;

    fn point(side: &str, player: Option<&str>, kind: Option<TennisPointKind>) -> TennisLiveEvent {
        TennisLiveEvent::Point(TennisPointEvent {
            side_id: side.into(),
            player_id: player.map(Into::into),
            point_kind: kind,
        })
    }

    #[test]
    fn score_round_trips_through_the_stored_record() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let events = vec![
            (at, point("a", Some("p1"), Some(TennisPointKind::Ace))),
            (at, point("b", None, None)),
            (at, point("a", Some("p1"), Some(TennisPointKind::Winner))),
        ];
        let score = Tennis::from_events(&events, None, &[]);
        let record = Tennis::score_to_record(&score);
        let back = Tennis::score_from_record(&record);
        assert_eq!(back.inner, score.inner);
        assert_eq!(Tennis::score_to_record(&back), record);
    }

    #[test]
    fn a_fault_round_trips_and_leaves_the_score_on_a_second_serve() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let event = TennisLiveEvent::Fault(TennisFaultEvent {
            side_id: "a".into(),
            player_id: Some("p1".into()),
        });
        let record = Tennis::live_event_to_record(&event);
        assert_eq!(serde_json::to_value(&record).unwrap()["kind"], "fault");
        assert_eq!(Tennis::live_event_from_record(&record), event);

        let score = Tennis::from_events(&[(at, event)], None, &[]);
        let back = Tennis::score_from_record(&Tennis::score_to_record(&score));
        assert!(back.second_serve);
        assert_eq!(back.server_side_id.as_deref(), Some("a"));
        let sides = HashMap::from([("a".to_string(), "s1".to_string())]);
        let resolved = Tennis::resolve_ids(&score, &sides, &HashMap::new()).unwrap();
        assert_eq!(resolved.server_side_id.as_deref(), Some("s1"));
    }

    #[test]
    fn live_event_round_trips_through_the_stored_record() {
        let event = point("a", Some("p1"), Some(TennisPointKind::DoubleFault));
        let record = Tennis::live_event_to_record(&event);
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["kind"], "point");
        assert_eq!(json["point_kind"], "double_fault");
        assert_eq!(Tennis::live_event_from_record(&record), event);
    }

    #[test]
    fn resolve_ids_maps_sides_and_players_and_rejects_unknowns() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let score = Tennis::from_events(
            &[(at, point("c1", Some("cp"), Some(TennisPointKind::Ace)))],
            None,
            &[],
        );
        let sides = HashMap::from([("c1".to_string(), "s1".to_string())]);
        let players = HashMap::from([("cp".to_string(), "p1".to_string())]);
        let resolved = Tennis::resolve_ids(&score, &sides, &players).unwrap();
        assert!(resolved.sets.contains_key("s1"));
        assert_eq!(resolved.player_stats["p1"].aces, 1);
        assert!(Tennis::resolve_ids(&score, &HashMap::new(), &players).is_none());
        assert!(Tennis::resolve_ids(&score, &sides, &HashMap::new()).is_none());
    }
}
