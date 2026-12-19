//! Tennis: its API types and `Sport` impl. The score, format, events and fold
//! are `agon_core::tennis`'s own types, used directly as the API's wire types.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use poem_openapi::Object;

use agon_services_core::sports::tennis::{
    Tennis, TennisBestsRecord, TennisFaultEventRecord, TennisFormatRecord, TennisLiveEventRecord,
    TennisMatchStatsRecord, TennisPointEventRecord, TennisPointKindRecord, TennisScoreRecord,
    TennisSideResultRecord, TennisStatsRecord,
};

use crate::mapping::{generic_stats_from_record, parse_ts_opt};
use crate::models::GenericPlayerStats;
use crate::sports::Sport;
use agon_core::sport::Sport as CoreSport;
use agon_core::tennis as scoring;

pub use agon_core::tennis::{
    TennisFaultEvent, TennisFormat, TennisLiveEvent, TennisPointEvent, TennisPointKind,
};

impl Sport for Tennis {
    type Score = TennisScore;
    type Format = TennisFormat;
    type LiveEvent = TennisLiveEvent;
    type PlayerStats = TennisPlayerStats;
    type MatchStats = TennisMatchStats;
    type Bests = TennisBests;
    type SideResult = TennisSideResult;

    fn new_score() -> TennisScore {
        TennisScore {
            inner: <scoring::Tennis as CoreSport>::new_score(),
            players: HashMap::new(),
        }
    }

    fn apply_event(
        score: &mut TennisScore,
        occurred_at: DateTime<Utc>,
        event: &TennisLiveEvent,
        format: Option<&TennisFormat>,
    ) {
        <scoring::Tennis as CoreSport>::apply_event(&mut score.inner, occurred_at, event, format);
    }

    fn winner(score: &TennisScore, side_ids: &[String]) -> Option<String> {
        <scoring::Tennis as CoreSport>::winner(&score.inner, side_ids)
    }

    fn side_ids(score: &TennisScore) -> Vec<&str> {
        score.sets.keys().map(|k| k.as_str()).collect()
    }

    /// Each point's attributed player.
    fn player_ids(score: &TennisScore) -> Vec<String> {
        score
            .points
            .iter()
            .filter_map(|p| p.player_id.clone())
            .collect()
    }

    fn resolve_ids(
        s: &TennisScore,
        side_ids: &HashMap<String, String>,
        player_ids: &HashMap<String, String>,
    ) -> Option<TennisScore> {
        let map = |client_id: &str| side_ids.get(client_id).cloned();
        let by_side = |m: &HashMap<String, u32>| -> Option<HashMap<String, u32>> {
            m.iter().map(|(k, v)| Some((map(k)?, *v))).collect()
        };
        let sets = s
            .sets
            .iter()
            .map(|(k, v)| Some((map(k)?, v.clone())))
            .collect::<Option<HashMap<_, _>>>()?;
        let mut points = Vec::with_capacity(s.points.len());
        for p in &s.points {
            points.push(TennisPointEvent {
                side_id: map(&p.side_id)?,
                player_id: match &p.player_id {
                    Some(id) => Some(player_ids.get(id).cloned()?),
                    None => None,
                },
                point_kind: p.point_kind,
                occurred_at: p.occurred_at,
            });
        }
        Some(TennisScore {
            inner: scoring::TennisScore {
                sets,
                sets_won: by_side(&s.sets_won)?,
                game_points: by_side(&s.game_points)?,
                tiebreak: s.tiebreak,
                points_won: by_side(&s.points_won)?,
                points,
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
        score: &mut TennisScore,
        resolved: HashMap<String, crate::models::RosterPreviewPlayer>,
    ) {
        score.players = resolved;
    }

    fn score_to_record(s: &TennisScore) -> TennisScoreRecord {
        TennisScoreRecord {
            sets: s.sets.clone(),
            sets_won: s.sets_won.clone(),
            game_points: s.game_points.clone(),
            tiebreak: s.tiebreak,
            points_won: s.points_won.clone(),
            points: s.points.iter().map(point_to_record).collect(),
            second_serve: s.second_serve,
            server_side_id: s.server_side_id.clone(),
            winner_side_id: s.winner_side_id.clone(),
        }
    }

    fn score_from_record(rec: &TennisScoreRecord) -> TennisScore {
        TennisScore {
            inner: scoring::TennisScore {
                sets: rec.sets.clone(),
                sets_won: rec.sets_won.clone(),
                game_points: rec.game_points.clone(),
                tiebreak: rec.tiebreak,
                points_won: rec.points_won.clone(),
                points: rec.points.iter().map(point_from_record).collect(),
                second_serve: rec.second_serve,
                server_side_id: rec.server_side_id.clone(),
                winner_side_id: rec.winner_side_id.clone(),
            },
            // Not stored — `crate::hydrate::hydrate_score_players` fills this afterward.
            players: HashMap::new(),
        }
    }

    fn format_to_record(f: &TennisFormat) -> TennisFormatRecord {
        TennisFormatRecord {
            sets_to_win: f.sets_to_win,
            games_per_set: f.games_per_set,
            no_ad: f.no_ad,
            tiebreak_points: f.tiebreak_points,
            final_set_match_tiebreak: f.final_set_match_tiebreak,
            match_tiebreak_points: f.match_tiebreak_points,
        }
    }

    fn format_from_record(f: &TennisFormatRecord) -> TennisFormat {
        TennisFormat {
            sets_to_win: f.sets_to_win,
            games_per_set: f.games_per_set,
            no_ad: f.no_ad,
            tiebreak_points: f.tiebreak_points,
            final_set_match_tiebreak: f.final_set_match_tiebreak,
            match_tiebreak_points: f.match_tiebreak_points,
        }
    }

    fn live_event_to_record(event: &TennisLiveEvent) -> TennisLiveEventRecord {
        match event {
            TennisLiveEvent::Point(p) => TennisLiveEventRecord::Point(point_to_record(p)),
            TennisLiveEvent::Fault(f) => TennisLiveEventRecord::Fault(TennisFaultEventRecord {
                side_id: f.side_id.clone(),
                player_id: f.player_id.clone(),
                occurred_at: f
                    .occurred_at
                    .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
            }),
        }
    }

    fn live_event_from_record(rec: &TennisLiveEventRecord) -> TennisLiveEvent {
        match rec {
            TennisLiveEventRecord::Point(p) => TennisLiveEvent::Point(point_from_record(p)),
            TennisLiveEventRecord::Fault(f) => TennisLiveEvent::Fault(TennisFaultEvent {
                side_id: f.side_id.clone(),
                player_id: f.player_id.clone(),
                occurred_at: parse_ts_opt(&f.occurred_at),
            }),
        }
    }

    fn stats_from_record(rec: &TennisStatsRecord) -> TennisPlayerStats {
        TennisPlayerStats {
            common: generic_stats_from_record(&rec.common),
            aces: rec.aces as i32,
            double_faults: rec.double_faults as i32,
            winners: rec.winners as i32,
            unforced_errors: rec.unforced_errors as i32,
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

// ---- API types ----------------------------------------------------------

/// A tennis score: the shared score plus live name/avatar for every player id
/// referenced anywhere in it (the players points are attributed to), keyed by
/// that same (match-scoped) player id. Same mechanism and rationale as
/// `FootballScore.players`.
#[derive(Object)]
pub(crate) struct TennisScore {
    #[oai(flatten)]
    pub(crate) inner: scoring::TennisScore,
    players: HashMap<String, crate::models::RosterPreviewPlayer>,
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

/// Lifetime tennis stats: the common counters plus the shots a scorer
/// attributed to the player. A hand-entered result has no point log, so it
/// counts towards matches played/won/drawn/lost but adds no shot counters.
#[derive(Object)]
pub struct TennisPlayerStats {
    #[oai(flatten)]
    pub common: GenericPlayerStats,
    pub aces: i32,
    pub double_faults: i32,
    pub winners: i32,
    pub unforced_errors: i32,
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

fn kind_to_record(kind: &TennisPointKind) -> TennisPointKindRecord {
    match kind {
        TennisPointKind::Ace => TennisPointKindRecord::Ace,
        TennisPointKind::DoubleFault => TennisPointKindRecord::DoubleFault,
        TennisPointKind::Winner => TennisPointKindRecord::Winner,
        TennisPointKind::UnforcedError => TennisPointKindRecord::UnforcedError,
    }
}

fn kind_from_record(rec: &TennisPointKindRecord) -> TennisPointKind {
    match rec {
        TennisPointKindRecord::Ace => TennisPointKind::Ace,
        TennisPointKindRecord::DoubleFault => TennisPointKind::DoubleFault,
        TennisPointKindRecord::Winner => TennisPointKind::Winner,
        TennisPointKindRecord::UnforcedError => TennisPointKind::UnforcedError,
    }
}

fn point_to_record(p: &TennisPointEvent) -> TennisPointEventRecord {
    TennisPointEventRecord {
        side_id: p.side_id.clone(),
        player_id: p.player_id.clone(),
        point_kind: p.point_kind.as_ref().map(kind_to_record),
        occurred_at: p
            .occurred_at
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    }
}

fn point_from_record(rec: &TennisPointEventRecord) -> TennisPointEvent {
    TennisPointEvent {
        side_id: rec.side_id.clone(),
        player_id: rec.player_id.clone(),
        point_kind: rec.point_kind.as_ref().map(kind_from_record),
        occurred_at: parse_ts_opt(&rec.occurred_at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn point(side: &str, player: Option<&str>, kind: Option<TennisPointKind>) -> TennisLiveEvent {
        TennisLiveEvent::Point(TennisPointEvent {
            side_id: side.into(),
            player_id: player.map(Into::into),
            point_kind: kind,
            occurred_at: None,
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
        let score = Tennis::from_events(&events, None);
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
            occurred_at: None,
        });
        let record = Tennis::live_event_to_record(&event);
        assert_eq!(serde_json::to_value(&record).unwrap()["kind"], "fault");
        assert_eq!(Tennis::live_event_from_record(&record), event);

        let score = Tennis::from_events(&[(at, event)], None);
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
        let score = Tennis::from_events(&[(at, point("c1", Some("cp"), None))], None);
        let sides = HashMap::from([("c1".to_string(), "s1".to_string())]);
        let players = HashMap::from([("cp".to_string(), "p1".to_string())]);
        let resolved = Tennis::resolve_ids(&score, &sides, &players).unwrap();
        assert!(resolved.sets.contains_key("s1"));
        assert_eq!(resolved.points[0].player_id.as_deref(), Some("p1"));
        assert!(Tennis::resolve_ids(&score, &HashMap::new(), &players).is_none());
    }
}
