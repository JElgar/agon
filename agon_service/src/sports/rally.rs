//! API types and the `Sport` impl shared by the rally-scored sports:
//! badminton, squash and table tennis. The score, events and fold are
//! `agon_core`'s own (see `agon_core::rally`). Each sport's own module calls
//! [`rally_sport!`] with its types.

use std::collections::HashMap;

use poem_openapi::Object;

use agon_core::rally::{RallyPointEvent, RallyScore, Serve};
use agon_services_core::sports::rally::{
    RallyPointEventRecord, RallyScoreRecord, RallySideResultRecord, ServeRecord,
};

/// Rally sports keep no personal bests.
#[derive(Object)]
pub struct RallyBests {}

/// Rally sports keep no per-player counters beyond the match outcome.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct RallyMatchStats {}

/// A team's scoreline summed over a set of matches.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct RallySideResult {
    pub games_for: u64,
    pub games_against: u64,
    pub points_for: u64,
    pub points_against: u64,
}

pub(crate) fn side_result_from_record(rec: &RallySideResultRecord) -> RallySideResult {
    RallySideResult {
        games_for: rec.games_for,
        games_against: rec.games_against,
        points_for: rec.points_for,
        points_against: rec.points_against,
    }
}

pub(crate) fn score_to_record(s: &RallyScore) -> RallyScoreRecord {
    RallyScoreRecord {
        games: s.games.clone(),
        next_serve: s.next_serve.as_ref().map(serve_to_record),
        winner_side_id: s.winner_side_id.clone(),
    }
}

pub(crate) fn score_from_record(rec: &RallyScoreRecord) -> RallyScore {
    RallyScore {
        games: rec.games.clone(),
        next_serve: rec.next_serve.as_ref().map(serve_from_record),
        winner_side_id: rec.winner_side_id.clone(),
    }
}

pub(crate) fn point_to_record(p: &RallyPointEvent) -> RallyPointEventRecord {
    RallyPointEventRecord {
        side_id: p.side_id.clone(),
        serve: serve_to_record(&p.serve),
        player_id: p.player_id.clone(),
    }
}

pub(crate) fn point_from_record(rec: &RallyPointEventRecord) -> RallyPointEvent {
    RallyPointEvent {
        side_id: rec.side_id.clone(),
        serve: serve_from_record(&rec.serve),
        player_id: rec.player_id.clone(),
    }
}

fn serve_to_record(s: &Serve) -> ServeRecord {
    ServeRecord {
        serving_side_id: s.serving_side_id.clone(),
        receiving_side_id: s.receiving_side_id.clone(),
    }
}

fn serve_from_record(rec: &ServeRecord) -> Serve {
    Serve {
        serving_side_id: rec.serving_side_id.clone(),
        receiving_side_id: rec.receiving_side_id.clone(),
    }
}

/// See `Sport::resolve_ids`.
pub(crate) fn resolve_ids(
    s: &RallyScore,
    side_ids: &HashMap<String, String>,
) -> Option<RallyScore> {
    let side = |id: &String| side_ids.get(id).cloned();
    Some(RallyScore {
        games: s
            .games
            .iter()
            .map(|(id, points)| Some((side(id)?, points.clone())))
            .collect::<Option<_>>()?,
        // `None` stays absent; an unknown id fails the whole score.
        next_serve: match &s.next_serve {
            Some(serve) => Some(Serve {
                serving_side_id: side(&serve.serving_side_id)?,
                receiving_side_id: side(&serve.receiving_side_id)?,
            }),
            None => None,
        },
        winner_side_id: match &s.winner_side_id {
            Some(id) => Some(side(id)?),
            None => None,
        },
    })
}

/// Declares a rally sport's API score type and its `Sport` impl. `core` is
/// the sport's `agon_core` module, `record` its stored format type with the
/// format's fields, which the stored type names the same.
macro_rules! rally_sport {
    (
        $sport:ident, core: $core:ident, score: $score:ident, format: $format:ident,
        event: $event:ident, record: $record:ident { $($field:ident),+ $(,)? }
    ) => {
        /// The shared rally score.
        #[derive(poem_openapi::Object)]
        pub(crate) struct $score {
            #[oai(flatten)]
            pub(crate) inner: agon_core::rally::RallyScore,
        }

        impl $score {
            fn new(inner: agon_core::rally::RallyScore) -> Self {
                Self { inner }
            }
        }

        impl $crate::sports::Sport for $sport {
            type Score = $score;
            type Format = $format;
            type LiveEvent = $event;
            type MatchStats = $crate::sports::rally::RallyMatchStats;
            type Bests = $crate::sports::rally::RallyBests;
            type SideResult = $crate::sports::rally::RallySideResult;

            fn new_score() -> $score {
                $score::new(Default::default())
            }

            fn apply_event(
                score: &mut $score,
                occurred_at: chrono::DateTime<chrono::Utc>,
                event: &$event,
                format: Option<&$format>,
            ) {
                <agon_core::$core::$sport as agon_core::sport::Sport>::apply_event(
                    &mut score.inner,
                    occurred_at,
                    event,
                    format,
                );
            }

            fn winner(score: &$score, side_ids: &[String]) -> Option<String> {
                <agon_core::$core::$sport as agon_core::sport::Sport>::winner(
                    &score.inner,
                    side_ids,
                )
            }

            fn side_ids(score: &$score) -> Vec<&str> {
                score.inner.games.keys().map(String::as_str).collect()
            }

            /// The score names no players.
            fn player_ids(_: &$score) -> Vec<String> {
                Vec::new()
            }

            fn resolve_ids(
                score: &$score,
                side_ids: &std::collections::HashMap<String, String>,
                _player_ids: &std::collections::HashMap<String, String>,
            ) -> Option<$score> {
                $crate::sports::rally::resolve_ids(&score.inner, side_ids).map($score::new)
            }

            fn set_players(
                _score: &mut $score,
                _players: std::collections::HashMap<String, $crate::models::RosterPreviewPlayer>,
            ) {
            }

            fn score_to_record(score: &$score) -> Self::ScoreRecord {
                $crate::sports::rally::score_to_record(&score.inner)
            }

            fn score_from_record(rec: &Self::ScoreRecord) -> $score {
                $score::new($crate::sports::rally::score_from_record(rec))
            }

            fn format_to_record(f: &$format) -> $record {
                $record { $( $field: f.$field ),+ }
            }

            fn format_from_record(f: &$record) -> $format {
                $format { $( $field: f.$field ),+ }
            }

            fn live_event_to_record(event: &$event) -> Self::LiveEventRecord {
                let $event::Point(p) = event;
                Self::LiveEventRecord::Point($crate::sports::rally::point_to_record(p))
            }

            fn live_event_from_record(rec: &Self::LiveEventRecord) -> $event {
                let Self::LiveEventRecord::Point(p) = rec;
                $event::Point($crate::sports::rally::point_from_record(p))
            }

            fn match_stats_from_record(_: &Self::MatchStatsRecord) -> Self::MatchStats {
                $crate::sports::rally::RallyMatchStats {}
            }

            fn bests_from_record(_: &Self::BestsRecord) -> Self::Bests {
                $crate::sports::rally::RallyBests {}
            }

            fn side_result_from_record(rec: &Self::SideResultRecord) -> Self::SideResult {
                $crate::sports::rally::side_result_from_record(rec)
            }
        }
    };
}
pub(crate) use rally_sport;

#[cfg(test)]
mod tests {
    use agon_core::badminton::{BadmintonFormat, BadmintonLiveEvent};
    use agon_services_core::sports::badminton::Badminton;
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::sports::Sport;

    fn point(side: &str, player: Option<&str>) -> BadmintonLiveEvent {
        BadmintonLiveEvent::Point(RallyPointEvent {
            side_id: side.into(),
            serve: Serve {
                serving_side_id: "a".into(),
                receiving_side_id: "b".into(),
            },
            player_id: player.map(Into::into),
        })
    }

    #[test]
    fn score_event_and_format_round_trip_through_their_records() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let events = [(at, point("a", Some("p1"))), (at, point("b", None))];
        let score = Badminton::from_events(&events, None);
        let record = Badminton::score_to_record(&score);
        assert_eq!(Badminton::score_from_record(&record).inner, score.inner);

        let record = Badminton::live_event_to_record(&events[0].1);
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["kind"], "point");
        assert_eq!(json["serve"]["serving_side_id"], "a");
        assert_eq!(Badminton::live_event_from_record(&record), events[0].1);

        for games_to_win in [Some(2), None] {
            let format = BadmintonFormat {
                games_to_win,
                points_per_game: 15,
                point_cap: 21,
            };
            let record = Badminton::format_to_record(&format);
            assert_eq!(Badminton::format_from_record(&record), format);
        }
    }

    #[test]
    fn resolve_ids_maps_sides_and_rejects_unknowns() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let score = Badminton::from_events(&[(at, point("b", None))], None);
        let sides = HashMap::from([("a", "s1"), ("b", "s2")].map(|(k, v)| (k.into(), v.into())));
        let players = HashMap::new();
        let resolved = Badminton::resolve_ids(&score, &sides, &players).unwrap();
        assert_eq!(resolved.inner.games["s2"], vec![1]);
        let next = resolved.inner.next_serve.unwrap();
        assert_eq!(
            (&*next.serving_side_id, &*next.receiving_side_id),
            ("s2", "s1")
        );
        assert!(Badminton::resolve_ids(&score, &players, &players).is_none());
    }
}
