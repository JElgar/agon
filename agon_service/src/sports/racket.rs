//! API types and the `Sport` impl every racket sport shares. The score,
//! format, events and fold are `agon_core::racket`'s own, and are what gets
//! stored. Each sport brings its own wrapper names, as the API needs distinct
//! types per sport.

use std::collections::HashMap;

use poem_openapi::Object;

use agon_core::racket::RacketScore;
use agon_services_core::sports::racket::{RacketMatchStatsRecord, RacketSideResultRecord};

/// Racket sports keep no personal bests.
#[derive(Object)]
pub struct RacketBests {}

/// Racket counters summed over a set of matches, for a team or a player.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct RacketMatchStats {
    pub aces: u64,
    pub double_faults: u64,
    pub winners: u64,
    pub unforced_errors: u64,
}

/// A team's racket scoreline summed over a set of matches.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct RacketSideResult {
    pub sets_for: u64,
    pub sets_against: u64,
    pub games_for: u64,
    pub games_against: u64,
    pub points_for: u64,
    pub points_against: u64,
}

pub(crate) fn match_stats_from_record(rec: &RacketMatchStatsRecord) -> RacketMatchStats {
    RacketMatchStats {
        aces: rec.aces,
        double_faults: rec.double_faults,
        winners: rec.winners,
        unforced_errors: rec.unforced_errors,
    }
}

pub(crate) fn side_result_from_record(rec: &RacketSideResultRecord) -> RacketSideResult {
    RacketSideResult {
        sets_for: rec.sets_for,
        sets_against: rec.sets_against,
        games_for: rec.games_for,
        games_against: rec.games_against,
        points_for: rec.points_for,
        points_against: rec.points_against,
    }
}

/// Re-points a score's side and player ids from a request's client ids to the
/// real ones. `None` if it references an unknown side or player.
pub(crate) fn resolve_ids(
    s: &RacketScore,
    side_ids: &HashMap<String, String>,
    player_ids: &HashMap<String, String>,
) -> Option<RacketScore> {
    let side = |id: &String| side_ids.get(id).cloned();
    // `None` stays absent; an unknown id fails the whole score.
    let optional = |id: &Option<String>| match id {
        Some(id) => side(id).map(Some),
        None => Some(None),
    };
    fn by_side<T: Clone>(
        map: &HashMap<String, T>,
        ids: &HashMap<String, String>,
    ) -> Option<HashMap<String, T>> {
        map.iter()
            .map(|(k, v)| Some((ids.get(k)?.clone(), v.clone())))
            .collect()
    }
    Some(RacketScore {
        games: by_side(&s.games, side_ids)?,
        sets: by_side(&s.sets, side_ids)?,
        sets_won: by_side(&s.sets_won, side_ids)?,
        game_points: by_side(&s.game_points, side_ids)?,
        tiebreak: s.tiebreak,
        points_won: by_side(&s.points_won, side_ids)?,
        player_stats: by_side(&s.player_stats, player_ids)?,
        second_serve: s.second_serve,
        server_side_id: optional(&s.server_side_id)?,
        winner_side_id: optional(&s.winner_side_id)?,
    })
}

/// Every side id `score` references.
pub(crate) fn side_ids(score: &RacketScore) -> Vec<&str> {
    score
        .games
        .keys()
        .chain(score.sets.keys())
        .map(String::as_str)
        .collect()
}

/// Declares a racket sport's API types and its `Sport` impl. `core` is the
/// sport's marker type in `agon_core`.
macro_rules! racket_sport {
    (
        $sport:ident, core: $core:ty, score: $score:ident, format: $format:ident,
        event: $event:ident
    ) => {
        /// The shared racket score, plus live name/avatar for every player id
        /// referenced in it.
        #[derive(poem_openapi::Object)]
        pub(crate) struct $score {
            #[oai(flatten)]
            pub(crate) inner: agon_core::racket::RacketScore,
            pub(crate) players:
                std::collections::HashMap<String, $crate::models::RosterPreviewPlayer>,
        }

        impl $score {
            fn new(inner: agon_core::racket::RacketScore) -> Self {
                Self {
                    inner,
                    players: std::collections::HashMap::new(),
                }
            }
        }

        /// The shared racket format.
        #[derive(poem_openapi::Object, Clone)]
        pub(crate) struct $format {
            #[oai(flatten)]
            pub(crate) inner: agon_core::racket::RacketFormat,
        }

        /// Racket live-scoring events, discriminated by `kind`.
        #[derive(poem_openapi::Union, Clone, Debug, PartialEq)]
        #[oai(one_of, discriminator_name = "kind")]
        pub(crate) enum $event {
            Point(agon_core::racket::RacketPointEvent),
            /// A first serve missed. A fault while already on a second serve
            /// is ignored.
            Fault(agon_core::racket::RacketFaultEvent),
        }

        impl From<&$event> for agon_core::racket::RacketLiveEvent {
            fn from(event: &$event) -> Self {
                match event {
                    $event::Point(p) => Self::Point(p.clone()),
                    $event::Fault(f) => Self::Fault(f.clone()),
                }
            }
        }

        impl $crate::sports::Sport for $sport {
            type Score = $score;
            type Format = $format;
            type LiveEvent = $event;
            type MatchStats = $crate::sports::racket::RacketMatchStats;
            type Bests = $crate::sports::racket::RacketBests;
            type SideResult = $crate::sports::racket::RacketSideResult;

            fn new_score(side_ids: &[String]) -> $score {
                $score::new(<$core as agon_core::sport::Sport>::new_score(side_ids))
            }

            fn apply_event(
                score: &mut $score,
                occurred_at: chrono::DateTime<chrono::Utc>,
                event: &$event,
                format: Option<&$format>,
            ) {
                <$core as agon_core::sport::Sport>::apply_event(
                    &mut score.inner,
                    occurred_at,
                    &event.into(),
                    format.map(|f| &f.inner),
                );
            }

            fn revert_event(
                score: &mut $score,
                event: &$event,
                previous: Option<&$event>,
                format: Option<&$format>,
                side_ids: &[String],
            ) -> bool {
                <$core as agon_core::sport::Sport>::revert_event(
                    &mut score.inner,
                    &event.into(),
                    previous.map(Into::into).as_ref(),
                    format.map(|f| &f.inner),
                    side_ids,
                )
            }

            fn winner(score: &$score, side_ids: &[String]) -> Option<String> {
                <$core as agon_core::sport::Sport>::winner(&score.inner, side_ids)
            }

            fn side_ids(score: &$score) -> Vec<&str> {
                $crate::sports::racket::side_ids(&score.inner)
            }

            fn player_ids(score: &$score) -> Vec<String> {
                score.inner.player_stats.keys().cloned().collect()
            }

            fn resolve_ids(
                score: &$score,
                side_ids: &std::collections::HashMap<String, String>,
                player_ids: &std::collections::HashMap<String, String>,
            ) -> Option<$score> {
                $crate::sports::racket::resolve_ids(&score.inner, side_ids, player_ids)
                    .map($score::new)
            }

            fn set_players(
                score: &mut $score,
                players: std::collections::HashMap<String, $crate::models::RosterPreviewPlayer>,
            ) {
                score.players = players;
            }

            fn score_to_record(score: &$score) -> Self::ScoreRecord {
                score.inner.clone()
            }

            fn score_from_record(rec: &Self::ScoreRecord) -> $score {
                $score::new(rec.clone())
            }

            fn format_to_record(format: &$format) -> Self::FormatRecord {
                format.inner.clone()
            }

            fn format_from_record(rec: &Self::FormatRecord) -> $format {
                $format { inner: rec.clone() }
            }

            fn live_event_to_record(event: &$event) -> Self::LiveEventRecord {
                event.into()
            }

            fn live_event_from_record(rec: &Self::LiveEventRecord) -> $event {
                match rec {
                    agon_core::racket::RacketLiveEvent::Point(p) => $event::Point(p.clone()),
                    agon_core::racket::RacketLiveEvent::Fault(f) => $event::Fault(f.clone()),
                }
            }

            fn match_stats_from_record(rec: &Self::MatchStatsRecord) -> Self::MatchStats {
                $crate::sports::racket::match_stats_from_record(rec)
            }

            fn bests_from_record(_: &Self::BestsRecord) -> Self::Bests {
                $crate::sports::racket::RacketBests {}
            }

            fn side_result_from_record(rec: &Self::SideResultRecord) -> Self::SideResult {
                $crate::sports::racket::side_result_from_record(rec)
            }
        }
    };
}
pub(crate) use racket_sport;

#[cfg(test)]
mod tests {
    use agon_core::racket::{RacketPointEvent, RacketScore};
    use agon_services_core::sports::badminton::Badminton;
    use agon_services_core::sports::tennis::Tennis;
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::sports::Sport;
    use crate::sports::badminton::BadmintonLiveEvent;

    fn point(side: &str) -> BadmintonLiveEvent {
        BadmintonLiveEvent::Point(RacketPointEvent {
            side_id: side.into(),
            server_side_id: Some("a".into()),
            player_id: None,
            point_kind: None,
        })
    }

    #[test]
    fn score_and_event_round_trip_through_their_records() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let events = [(at, point("a")), (at, point("b"))];
        let score = Badminton::from_events(&events, None, &["a".into(), "b".into()]);
        let record = Badminton::score_to_record(&score);
        assert_eq!(Badminton::score_from_record(&record).inner, score.inner);

        let record = Badminton::live_event_to_record(&events[0].1);
        assert_eq!(Badminton::live_event_from_record(&record), events[0].1);
    }

    #[test]
    fn resolve_ids_maps_sides_and_rejects_unknowns() {
        let score = Tennis::score_from_record(&RacketScore {
            sets: HashMap::from([("a".into(), vec![6])]),
            winner_side_id: Some("a".into()),
            ..Default::default()
        });
        let sides = HashMap::from([("a".to_string(), "s1".to_string())]);
        let none = HashMap::new();
        let resolved = Tennis::resolve_ids(&score, &sides, &none).unwrap();
        assert_eq!(resolved.inner.sets["s1"], vec![6]);
        assert_eq!(resolved.inner.winner_side_id.as_deref(), Some("s1"));
        assert!(Tennis::resolve_ids(&score, &none, &none).is_none());
    }
}
