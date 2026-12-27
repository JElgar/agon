//! API types and the `Sport` impl shared by the rally-scored sports:
//! badminton, squash and table tennis. The score, events and fold are
//! `agon_core`'s own (see `agon_core::rally`). Each sport's own module calls
//! [`rally_sport!`] with its types.

use std::collections::HashMap;

use poem_openapi::Object;

use agon_core::rally::{OpeningServe, RallyPointEvent, RallyScore};
use agon_services_core::sports::rally::{
    OpeningServeRecord, RallyPointEventRecord, RallyScoreRecord, RallySideResultRecord,
};

use crate::mapping::parse_ts_opt;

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
        games_won: s.games_won.clone(),
        points: s.points.iter().map(point_to_record).collect(),
        opening_serve: s.opening_serve.as_ref().map(opening_serve_to_record),
        server_side_id: s.server_side_id.clone(),
        winner_side_id: s.winner_side_id.clone(),
    }
}

pub(crate) fn score_from_record(rec: &RallyScoreRecord) -> RallyScore {
    RallyScore {
        games: rec.games.clone(),
        games_won: rec.games_won.clone(),
        points: rec.points.iter().map(point_from_record).collect(),
        opening_serve: rec.opening_serve.as_ref().map(opening_serve_from_record),
        server_side_id: rec.server_side_id.clone(),
        winner_side_id: rec.winner_side_id.clone(),
    }
}

pub(crate) fn point_to_record(p: &RallyPointEvent) -> RallyPointEventRecord {
    RallyPointEventRecord {
        side_id: p.side_id.clone(),
        player_id: p.player_id.clone(),
        occurred_at: p
            .occurred_at
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    }
}

pub(crate) fn point_from_record(rec: &RallyPointEventRecord) -> RallyPointEvent {
    RallyPointEvent {
        side_id: rec.side_id.clone(),
        player_id: rec.player_id.clone(),
        occurred_at: parse_ts_opt(&rec.occurred_at),
    }
}

pub(crate) fn opening_serve_to_record(s: &OpeningServe) -> OpeningServeRecord {
    OpeningServeRecord {
        serving_side_id: s.serving_side_id.clone(),
        receiving_side_id: s.receiving_side_id.clone(),
    }
}

pub(crate) fn opening_serve_from_record(rec: &OpeningServeRecord) -> OpeningServe {
    OpeningServe {
        serving_side_id: rec.serving_side_id.clone(),
        receiving_side_id: rec.receiving_side_id.clone(),
    }
}

/// See `Sport::resolve_ids`.
pub(crate) fn resolve_ids(
    s: &RallyScore,
    side_ids: &HashMap<String, String>,
    player_ids: &HashMap<String, String>,
) -> Option<RallyScore> {
    let side = |id: &String| side_ids.get(id).cloned();
    // `None` stays absent; an unknown id fails the whole score.
    let optional = |id: &Option<String>, ids: &HashMap<String, String>| match id {
        Some(id) => ids.get(id).cloned().map(Some),
        None => Some(None),
    };
    Some(RallyScore {
        games: s
            .games
            .iter()
            .map(|(id, points)| Some((side(id)?, points.clone())))
            .collect::<Option<_>>()?,
        games_won: s
            .games_won
            .iter()
            .map(|(id, games)| Some((side(id)?, *games)))
            .collect::<Option<_>>()?,
        points: s
            .points
            .iter()
            .map(|p| {
                Some(RallyPointEvent {
                    side_id: side(&p.side_id)?,
                    player_id: optional(&p.player_id, player_ids)?,
                    occurred_at: p.occurred_at,
                })
            })
            .collect::<Option<_>>()?,
        opening_serve: match &s.opening_serve {
            Some(serve) => Some(OpeningServe {
                serving_side_id: side(&serve.serving_side_id)?,
                receiving_side_id: side(&serve.receiving_side_id)?,
            }),
            None => None,
        },
        server_side_id: optional(&s.server_side_id, side_ids)?,
        winner_side_id: optional(&s.winner_side_id, side_ids)?,
    })
}

/// Declares a rally sport's API score type and its `Sport` impl. `core` is
/// the sport's `agon_core` module, `record` its stored format type with the
/// format's fields, which the stored type names the same, and `events` each
/// kind of live event with the functions to and from its stored form.
macro_rules! rally_sport {
    (
        $sport:ident, core: $core:ident, score: $score:ident, format: $format:ident,
        event: $event:ident, record: $record:ident { $($field:ident),+ $(,)? },
        events: { $($kind:ident($to_record:ident, $from_record:ident)),+ $(,)? }
    ) => {
        /// The shared rally score plus live name/avatar for every player id
        /// referenced anywhere in it, keyed by that same (match-scoped)
        /// player id.
        #[derive(poem_openapi::Object)]
        pub(crate) struct $score {
            #[oai(flatten)]
            pub(crate) inner: agon_core::rally::RallyScore,
            players: std::collections::HashMap<String, $crate::models::RosterPreviewPlayer>,
        }

        impl $score {
            fn new(inner: agon_core::rally::RallyScore) -> Self {
                Self {
                    inner,
                    players: Default::default(),
                }
            }
        }

        impl $crate::sports::Sport for $sport {
            type Score = $score;
            type Format = $format;
            type LiveEvent = $event;
            type PlayerStats = $crate::models::GenericPlayerStats;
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

            /// Each point's attributed player.
            fn player_ids(score: &$score) -> Vec<String> {
                let points = score.inner.points.iter();
                points.filter_map(|p| p.player_id.clone()).collect()
            }

            fn resolve_ids(
                score: &$score,
                side_ids: &std::collections::HashMap<String, String>,
                player_ids: &std::collections::HashMap<String, String>,
            ) -> Option<$score> {
                $crate::sports::rally::resolve_ids(&score.inner, side_ids, player_ids)
                    .map($score::new)
            }

            fn set_players(
                score: &mut $score,
                players: std::collections::HashMap<String, $crate::models::RosterPreviewPlayer>,
            ) {
                score.players = players;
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
                match event {
                    $( $event::$kind(e) => {
                        Self::LiveEventRecord::$kind($crate::sports::rally::$to_record(e))
                    } )+
                }
            }

            fn live_event_from_record(rec: &Self::LiveEventRecord) -> $event {
                match rec {
                    $( Self::LiveEventRecord::$kind(e) => {
                        $event::$kind($crate::sports::rally::$from_record(e))
                    } )+
                }
            }

            fn stats_from_record(rec: &Self::StatsRecord) -> Self::PlayerStats {
                $crate::mapping::generic_stats_from_record(rec)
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
    use agon_core::table_tennis::TableTennisLiveEvent;
    use agon_services_core::sports::table_tennis::TableTennis;

    fn point(side: &str, player: Option<&str>) -> BadmintonLiveEvent {
        BadmintonLiveEvent::Point(RallyPointEvent {
            side_id: side.into(),
            player_id: player.map(Into::into),
            occurred_at: None,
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
        assert_eq!(serde_json::to_value(&record).unwrap()["kind"], "point");
        assert_eq!(Badminton::live_event_from_record(&record), events[0].1);

        let format = BadmintonFormat {
            games_to_win: 2,
            points_per_game: 15,
            point_cap: 21,
        };
        let record = Badminton::format_to_record(&format);
        assert_eq!(Badminton::format_from_record(&record), format);
    }

    #[test]
    fn an_opening_serve_round_trips_and_resolves() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let event = TableTennisLiveEvent::OpeningServe(OpeningServe {
            serving_side_id: "c1".into(),
            receiving_side_id: "c2".into(),
        });
        let record = TableTennis::live_event_to_record(&event);
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["kind"], "opening_serve");
        assert_eq!(TableTennis::live_event_from_record(&record), event);

        let score = TableTennis::from_events(&[(at, event)], None);
        let record = TableTennis::score_to_record(&score);
        assert_eq!(TableTennis::score_from_record(&record).inner, score.inner);

        let sides = HashMap::from([("c1", "s1"), ("c2", "s2")].map(|(k, v)| (k.into(), v.into())));
        let resolved = TableTennis::resolve_ids(&score, &sides, &HashMap::new()).unwrap();
        assert_eq!(resolved.inner.server_side_id.as_deref(), Some("s1"));
        let opening = resolved.inner.opening_serve.unwrap();
        assert_eq!(opening.receiving_side_id, "s2");
        assert!(TableTennis::resolve_ids(&score, &HashMap::new(), &HashMap::new()).is_none());
    }

    #[test]
    fn resolve_ids_maps_sides_and_players_and_rejects_unknowns() {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let score = Badminton::from_events(&[(at, point("c1", Some("cp")))], None);
        let sides = HashMap::from([("c1".to_string(), "s1".to_string())]);
        let players = HashMap::from([("cp".to_string(), "p1".to_string())]);
        let resolved = Badminton::resolve_ids(&score, &sides, &players).unwrap();
        assert_eq!(resolved.inner.games["s1"], vec![1]);
        assert_eq!(resolved.inner.server_side_id.as_deref(), Some("s1"));
        assert_eq!(resolved.inner.points[0].player_id.as_deref(), Some("p1"));
        assert!(Badminton::resolve_ids(&score, &HashMap::new(), &players).is_none());
        assert!(Badminton::resolve_ids(&score, &sides, &HashMap::new()).is_none());
    }
}
