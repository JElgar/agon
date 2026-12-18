//! Netball: its API types and `Sport` impl. The smallest complete example of
//! a modeled sport (see `agon_services_core::sports` for the steps to add one).

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use poem_openapi::Object;

use agon_services_core::sports::netball::{Netball, NetballBestsRecord, NetballSideResultRecord};
use agon_services_core::sports::netball::{
    NetballFormatRecord, NetballFoulEventRecord, NetballFoulKindRecord, NetballGoalEventRecord,
    NetballLiveEventRecord, NetballMatchStatsRecord, NetballPeriodEventRecord, NetballPeriodRecord,
    NetballPositionRecord, NetballScoreRecord, NetballStatsRecord,
};

use crate::mapping::{generic_stats_from_record, parse_ts, parse_ts_opt};
use crate::models::GenericPlayerStats;
use crate::sports::Sport;
use agon_core::netball as scoring;
use agon_core::sport::Sport as CoreSport;

impl Sport for Netball {
    type Score = NetballScore;
    type Format = NetballFormat;
    type LiveEvent = NetballLiveEvent;
    type PlayerStats = NetballPlayerStats;
    type MatchStats = NetballMatchStats;
    type Bests = NetballBests;
    type SideResult = NetballSideResult;

    fn new_score() -> NetballScore {
        NetballScore {
            inner: <scoring::Netball as CoreSport>::new_score(),
            players: HashMap::new(),
        }
    }

    fn apply_event(
        score: &mut NetballScore,
        occurred_at: DateTime<Utc>,
        event: &NetballLiveEvent,
        format: Option<&NetballFormat>,
    ) {
        <scoring::Netball as CoreSport>::apply_event(&mut score.inner, occurred_at, event, format);
    }

    fn winner(score: &NetballScore, side_ids: &[String]) -> Option<String> {
        <scoring::Netball as CoreSport>::winner(&score.inner, side_ids)
    }

    fn side_ids(score: &NetballScore) -> Vec<&str> {
        score.score.keys().map(|k| k.as_str()).collect()
    }

    /// Each goal's scorer and each foul's player.
    fn player_ids(score: &NetballScore) -> Vec<String> {
        let mut ids = Vec::new();
        for goal in score.goals.iter().flatten() {
            ids.extend(goal.scorer_player_id.clone());
        }
        for foul in score.fouls.iter().flatten() {
            ids.extend(foul.player_id.clone());
        }
        ids
    }

    fn resolve_ids(
        s: &NetballScore,
        side_ids: &HashMap<String, String>,
        player_ids: &HashMap<String, String>,
    ) -> Option<NetballScore> {
        let map = |client_id: &str| side_ids.get(client_id).cloned();
        let pmap_opt = |id: &Option<String>| -> Option<Option<String>> {
            match id {
                Some(id) => player_ids.get(id).cloned().map(Some),
                None => Some(None),
            }
        };

        let mut score = HashMap::with_capacity(s.score.len());
        for (side_id, goals) in &s.score {
            score.insert(map(side_id)?, *goals);
        }
        let goals = match &s.goals {
            Some(gs) => {
                let mut out = Vec::with_capacity(gs.len());
                for g in gs {
                    out.push(NetballGoalEvent {
                        side_id: map(&g.side_id)?,
                        scorer_player_id: pmap_opt(&g.scorer_player_id)?,
                        scorer_position: g.scorer_position,
                        two_points: g.two_points,
                        minute: g.minute,
                        occurred_at: g.occurred_at,
                    });
                }
                Some(out)
            }
            None => None,
        };
        let fouls = match &s.fouls {
            Some(fs) => {
                let mut out = Vec::with_capacity(fs.len());
                for fo in fs {
                    out.push(NetballFoulEvent {
                        side_id: map(&fo.side_id)?,
                        player_id: pmap_opt(&fo.player_id)?,
                        foul_kind: fo.foul_kind,
                        minute: fo.minute,
                        occurred_at: fo.occurred_at,
                    });
                }
                Some(out)
            }
            None => None,
        };
        let period_scores = match &s.period_scores {
            Some(pss) => {
                let mut out = HashMap::with_capacity(pss.len());
                for (period, entries) in pss {
                    let mut mapped = HashMap::with_capacity(entries.len());
                    for (side_id, goals) in entries {
                        mapped.insert(map(side_id)?, *goals);
                    }
                    out.insert(*period, mapped);
                }
                Some(out)
            }
            None => None,
        };
        Some(NetballScore {
            inner: scoring::NetballScore {
                score,
                goals,
                fouls,
                period: s.period,
                period_times: s.period_times.clone(),
                period_scores,
            },
            players: HashMap::new(),
        })
    }

    fn set_players(
        score: &mut NetballScore,
        resolved: HashMap<String, crate::models::RosterPreviewPlayer>,
    ) {
        score.players = resolved;
    }

    fn score_to_record(s: &NetballScore) -> NetballScoreRecord {
        NetballScoreRecord {
            score: s.score.clone(),
            goals: s
                .goals
                .as_ref()
                .map(|gs| gs.iter().map(goal_event_to_record).collect()),
            fouls: s
                .fouls
                .as_ref()
                .map(|fs| fs.iter().map(foul_event_to_record).collect()),
            period: s.period.as_ref().map(period_to_record),
            period_times: s.period_times.as_ref().map(|pts| {
                pts.iter()
                    .map(|(p, t)| {
                        (
                            period_to_record(p),
                            t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                        )
                    })
                    .collect()
            }),
            period_scores: s.period_scores.as_ref().map(|pss| {
                pss.iter()
                    .map(|(p, entries)| (period_to_record(p), entries.clone()))
                    .collect()
            }),
        }
    }

    fn score_from_record(rec: &NetballScoreRecord) -> NetballScore {
        NetballScore {
            inner: scoring::NetballScore {
                score: rec.score.clone(),
                goals: rec
                    .goals
                    .as_ref()
                    .map(|gs| gs.iter().map(goal_event_from_record).collect()),
                fouls: rec
                    .fouls
                    .as_ref()
                    .map(|fs| fs.iter().map(foul_event_from_record).collect()),
                period: rec.period.as_ref().map(period_from_record),
                period_times: rec.period_times.as_ref().map(|pts| {
                    pts.iter()
                        .map(|(p, t)| (period_from_record(p), parse_ts(t)))
                        .collect()
                }),
                period_scores: rec.period_scores.as_ref().map(|pss| {
                    pss.iter()
                        .map(|(p, entries)| (period_from_record(p), entries.clone()))
                        .collect()
                }),
            },
            // Not stored — `crate::hydrate::hydrate_score_players` fills this afterward.
            players: HashMap::new(),
        }
    }

    fn format_to_record(f: &NetballFormat) -> NetballFormatRecord {
        NetballFormatRecord {
            num_quarters: f.num_quarters,
            quarter_length_minutes: f.quarter_length_minutes,
            two_point_zone: f.two_point_zone,
            extra_time: f.extra_time,
        }
    }

    fn format_from_record(f: &NetballFormatRecord) -> NetballFormat {
        NetballFormat {
            num_quarters: f.num_quarters,
            quarter_length_minutes: f.quarter_length_minutes,
            two_point_zone: f.two_point_zone,
            extra_time: f.extra_time,
        }
    }

    fn live_event_to_record(event: &NetballLiveEvent) -> NetballLiveEventRecord {
        match event {
            NetballLiveEvent::Goal(g) => NetballLiveEventRecord::Goal(goal_event_to_record(g)),
            NetballLiveEvent::Foul(fo) => NetballLiveEventRecord::Foul(foul_event_to_record(fo)),
            NetballLiveEvent::Period(p) => {
                NetballLiveEventRecord::Period(NetballPeriodEventRecord {
                    period: period_to_record(&p.period),
                    score: p.score.clone(),
                })
            }
        }
    }

    fn live_event_from_record(rec: &NetballLiveEventRecord) -> NetballLiveEvent {
        match rec {
            NetballLiveEventRecord::Goal(g) => NetballLiveEvent::Goal(goal_event_from_record(g)),
            NetballLiveEventRecord::Foul(fo) => NetballLiveEvent::Foul(foul_event_from_record(fo)),
            NetballLiveEventRecord::Period(p) => NetballLiveEvent::Period(NetballPeriodEvent {
                period: period_from_record(&p.period),
                score: p.score.clone(),
            }),
        }
    }

    fn stats_from_record(rec: &NetballStatsRecord) -> NetballPlayerStats {
        NetballPlayerStats {
            common: generic_stats_from_record(&rec.common),
            goals: rec.goals as i32,
        }
    }

    fn bests_from_record(_: &NetballBestsRecord) -> NetballBests {
        NetballBests {}
    }

    fn match_stats_from_record(rec: &NetballMatchStatsRecord) -> NetballMatchStats {
        NetballMatchStats { goals: rec.goals }
    }

    fn side_result_from_record(rec: &NetballSideResultRecord) -> NetballSideResult {
        NetballSideResult {
            goals_for: rec.goals_for,
            goals_against: rec.goals_against,
        }
    }
}

// ---- API types ----------------------------------------------------------

pub use agon_core::netball::{
    NetballFormat, NetballFoulEvent, NetballFoulKind, NetballGoalEvent, NetballLiveEvent,
    NetballPeriod, NetballPeriodEvent, NetballPosition,
};

/// A netball score: the shared score plus live name/avatar for every player
/// id referenced anywhere in it (goals' scorer, fouls' player), keyed by that
/// same (match-scoped) player id. Same mechanism and rationale as
/// `FootballScore.players`.
#[derive(Object)]
pub(crate) struct NetballScore {
    #[oai(flatten)]
    pub(crate) inner: scoring::NetballScore,
    players: HashMap<String, crate::models::RosterPreviewPlayer>,
}

impl std::ops::Deref for NetballScore {
    type Target = scoring::NetballScore;
    fn deref(&self) -> &scoring::NetballScore {
        &self.inner
    }
}

impl std::ops::DerefMut for NetballScore {
    fn deref_mut(&mut self) -> &mut scoring::NetballScore {
        &mut self.inner
    }
}

/// Lifetime netball stats: the common counters plus goals scored, derived
/// from every confirmed match's goal log. A quarter-only-scored or
/// manually-entered match has no goal-by-goal log, so it still counts
/// towards matches played/won/drawn/lost but adds no goals.
#[derive(Object)]
pub struct NetballPlayerStats {
    #[oai(flatten)]
    pub common: GenericPlayerStats,
    /// Goals scored (career total) — successful shots, so a two-point-zone
    /// goal counts once here even though it's worth two on the scoreboard.
    pub goals: i32,
}

/// Netball keeps no personal bests.
#[derive(Object)]
pub struct NetballBests {}

/// Netball counters summed over a set of matches, for a team or a player.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct NetballMatchStats {
    /// Goals scored, counted as in `NetballPlayerStats::goals`.
    pub goals: u64,
}

/// A team's netball scoreline summed over a set of matches, from the
/// scoreboard (a two-point goal counts two).
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct NetballSideResult {
    pub goals_for: u64,
    pub goals_against: u64,
}

// ---- Record mapping helpers ---------------------------------------------

/// Shared by the live-event mapping below and `score_to_record`/
/// `score_from_record` above — both carry the same `NetballGoalEvent`/
/// `NetballGoalEventRecord` shape.
fn goal_event_to_record(g: &NetballGoalEvent) -> NetballGoalEventRecord {
    NetballGoalEventRecord {
        side_id: g.side_id.clone(),
        scorer_player_id: g.scorer_player_id.clone(),
        scorer_position: g.scorer_position.as_ref().map(position_to_record),
        two_points: g.two_points,
        minute: g.minute,
        occurred_at: g
            .occurred_at
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    }
}

fn goal_event_from_record(rec: &NetballGoalEventRecord) -> NetballGoalEvent {
    NetballGoalEvent {
        side_id: rec.side_id.clone(),
        scorer_player_id: rec.scorer_player_id.clone(),
        scorer_position: rec.scorer_position.as_ref().map(position_from_record),
        two_points: rec.two_points,
        minute: rec.minute,
        occurred_at: parse_ts_opt(&rec.occurred_at),
    }
}

fn position_to_record(p: &NetballPosition) -> NetballPositionRecord {
    match p {
        NetballPosition::GoalShooter => NetballPositionRecord::GoalShooter,
        NetballPosition::GoalAttack => NetballPositionRecord::GoalAttack,
        NetballPosition::WingAttack => NetballPositionRecord::WingAttack,
        NetballPosition::Centre => NetballPositionRecord::Centre,
        NetballPosition::WingDefence => NetballPositionRecord::WingDefence,
        NetballPosition::GoalDefence => NetballPositionRecord::GoalDefence,
        NetballPosition::GoalKeeper => NetballPositionRecord::GoalKeeper,
    }
}

fn position_from_record(rec: &NetballPositionRecord) -> NetballPosition {
    match rec {
        NetballPositionRecord::GoalShooter => NetballPosition::GoalShooter,
        NetballPositionRecord::GoalAttack => NetballPosition::GoalAttack,
        NetballPositionRecord::WingAttack => NetballPosition::WingAttack,
        NetballPositionRecord::Centre => NetballPosition::Centre,
        NetballPositionRecord::WingDefence => NetballPosition::WingDefence,
        NetballPositionRecord::GoalDefence => NetballPosition::GoalDefence,
        NetballPositionRecord::GoalKeeper => NetballPosition::GoalKeeper,
    }
}

/// Shared by the live-event mapping below and `score_to_record`/
/// `score_from_record` above, same reasoning as `goal_event_to_record`.
fn foul_event_to_record(fo: &NetballFoulEvent) -> NetballFoulEventRecord {
    NetballFoulEventRecord {
        side_id: fo.side_id.clone(),
        player_id: fo.player_id.clone(),
        foul_kind: match fo.foul_kind {
            NetballFoulKind::Contact => NetballFoulKindRecord::Contact,
            NetballFoulKind::Obstruction => NetballFoulKindRecord::Obstruction,
            NetballFoulKind::Footwork => NetballFoulKindRecord::Footwork,
            NetballFoulKind::Offside => NetballFoulKindRecord::Offside,
            NetballFoulKind::HeldBall => NetballFoulKindRecord::HeldBall,
            NetballFoulKind::Other => NetballFoulKindRecord::Other,
        },
        minute: fo.minute,
        occurred_at: fo
            .occurred_at
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    }
}

fn foul_event_from_record(rec: &NetballFoulEventRecord) -> NetballFoulEvent {
    NetballFoulEvent {
        side_id: rec.side_id.clone(),
        player_id: rec.player_id.clone(),
        foul_kind: match rec.foul_kind {
            NetballFoulKindRecord::Contact => NetballFoulKind::Contact,
            NetballFoulKindRecord::Obstruction => NetballFoulKind::Obstruction,
            NetballFoulKindRecord::Footwork => NetballFoulKind::Footwork,
            NetballFoulKindRecord::Offside => NetballFoulKind::Offside,
            NetballFoulKindRecord::HeldBall => NetballFoulKind::HeldBall,
            NetballFoulKindRecord::Other => NetballFoulKind::Other,
        },
        minute: rec.minute,
        occurred_at: parse_ts_opt(&rec.occurred_at),
    }
}

/// Shared by the live-event mapping below and `score_to_record`/
/// `score_from_record` above (`period`/`period_times`/`period_scores`' map
/// keys) — both need the same `NetballPeriod`/`NetballPeriodRecord`
/// correspondence.
fn period_to_record(period: &NetballPeriod) -> NetballPeriodRecord {
    match period {
        NetballPeriod::Start => NetballPeriodRecord::Start,
        NetballPeriod::QuarterOneEnd => NetballPeriodRecord::QuarterOneEnd,
        NetballPeriod::QuarterTwoStart => NetballPeriodRecord::QuarterTwoStart,
        NetballPeriod::QuarterTwoEnd => NetballPeriodRecord::QuarterTwoEnd,
        NetballPeriod::QuarterThreeStart => NetballPeriodRecord::QuarterThreeStart,
        NetballPeriod::QuarterThreeEnd => NetballPeriodRecord::QuarterThreeEnd,
        NetballPeriod::QuarterFourStart => NetballPeriodRecord::QuarterFourStart,
        NetballPeriod::FullTime => NetballPeriodRecord::FullTime,
        NetballPeriod::ExtraTimeStart => NetballPeriodRecord::ExtraTimeStart,
        NetballPeriod::ExtraTimeEnd => NetballPeriodRecord::ExtraTimeEnd,
    }
}

fn period_from_record(rec: &NetballPeriodRecord) -> NetballPeriod {
    match rec {
        NetballPeriodRecord::Start => NetballPeriod::Start,
        NetballPeriodRecord::QuarterOneEnd => NetballPeriod::QuarterOneEnd,
        NetballPeriodRecord::QuarterTwoStart => NetballPeriod::QuarterTwoStart,
        NetballPeriodRecord::QuarterTwoEnd => NetballPeriod::QuarterTwoEnd,
        NetballPeriodRecord::QuarterThreeStart => NetballPeriod::QuarterThreeStart,
        NetballPeriodRecord::QuarterThreeEnd => NetballPeriod::QuarterThreeEnd,
        NetballPeriodRecord::QuarterFourStart => NetballPeriod::QuarterFourStart,
        NetballPeriodRecord::FullTime => NetballPeriod::FullTime,
        NetballPeriodRecord::ExtraTimeStart => NetballPeriod::ExtraTimeStart,
        NetballPeriodRecord::ExtraTimeEnd => NetballPeriod::ExtraTimeEnd,
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeZone, Utc};
    use poem_openapi::types::ToJSON;

    use super::*;
    use crate::live_score::LiveEventInput;
    use crate::mapping::{
        live_event_input_to_record, live_event_payload_from_record, match_format_from_record,
        match_format_to_record,
    };
    use crate::match_format::MatchFormat;

    fn ts(minute: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_700_000_000 + minute * 60, 0).unwrap()
    }

    fn goal(side_id: &str, minute: u32) -> NetballLiveEvent {
        NetballLiveEvent::Goal(NetballGoalEvent {
            side_id: side_id.into(),
            scorer_player_id: Some("shooter_1".into()),
            scorer_position: Some(NetballPosition::GoalShooter),
            two_points: false,
            minute: Some(minute),
            occurred_at: None,
        })
    }

    #[test]
    fn event_by_event_mode_derives_score_from_goals() {
        let events = vec![
            (ts(0), goal("kestrels", 2)),
            (ts(1), goal("kestrels", 5)),
            (ts(2), goal("harriers", 9)),
            (
                ts(3),
                NetballLiveEvent::Foul(NetballFoulEvent {
                    side_id: "harriers".into(),
                    player_id: Some("defender_1".into()),
                    foul_kind: NetballFoulKind::Contact,
                    minute: Some(10),
                    occurred_at: None,
                }),
            ),
            (
                ts(4),
                NetballLiveEvent::Period(NetballPeriodEvent {
                    period: NetballPeriod::QuarterOneEnd,
                    score: HashMap::from([
                        ("kestrels".to_string(), 2),
                        ("harriers".to_string(), 1),
                    ]),
                }),
            ),
        ];

        let score = Netball::from_events(&events, None);

        assert_eq!(score.score.get("kestrels"), Some(&2));
        assert_eq!(score.score.get("harriers"), Some(&1));
        assert_eq!(score.goals.as_ref().unwrap().len(), 3);
        assert_eq!(score.fouls.as_ref().unwrap().len(), 1);
        assert!(matches!(score.period, Some(NetballPeriod::QuarterOneEnd)));
        assert_eq!(
            score
                .period_scores
                .as_ref()
                .unwrap()
                .get(&NetballPeriod::QuarterOneEnd),
            Some(&HashMap::from([
                ("kestrels".to_string(), 2),
                ("harriers".to_string(), 1)
            ]))
        );
        assert_eq!(
            score
                .period_times
                .as_ref()
                .unwrap()
                .get(&NetballPeriod::QuarterOneEnd),
            Some(&ts(4))
        );
    }

    #[test]
    fn quarter_only_mode_derives_score_purely_from_period_markers() {
        // No Goal/Foul events at all — just quarter-end markers, each
        // carrying the running score directly.
        let events = vec![
            (
                ts(15),
                NetballLiveEvent::Period(NetballPeriodEvent {
                    period: NetballPeriod::QuarterOneEnd,
                    score: HashMap::from([
                        ("kestrels".to_string(), 12),
                        ("harriers".to_string(), 9),
                    ]),
                }),
            ),
            (
                ts(30),
                NetballLiveEvent::Period(NetballPeriodEvent {
                    period: NetballPeriod::QuarterTwoEnd,
                    score: HashMap::from([
                        ("kestrels".to_string(), 22),
                        ("harriers".to_string(), 18),
                    ]),
                }),
            ),
        ];

        let score = Netball::from_events(&events, None);

        assert_eq!(score.score.get("kestrels"), Some(&22));
        assert_eq!(score.score.get("harriers"), Some(&18));
        assert!(score.goals.as_ref().unwrap().is_empty());
        assert!(matches!(score.period, Some(NetballPeriod::QuarterTwoEnd)));
        assert_eq!(score.period_scores.as_ref().unwrap().len(), 2);
        // Q1's snapshot survives untouched alongside Q2's.
        assert_eq!(
            score
                .period_scores
                .as_ref()
                .unwrap()
                .get(&NetballPeriod::QuarterOneEnd),
            Some(&HashMap::from([
                ("kestrels".to_string(), 12),
                ("harriers".to_string(), 9)
            ]))
        );
    }

    #[test]
    fn two_point_goals_count_double() {
        let events = vec![(
            ts(0),
            NetballLiveEvent::Goal(NetballGoalEvent {
                side_id: "kestrels".into(),
                scorer_player_id: Some("shooter_1".into()),
                scorer_position: Some(NetballPosition::GoalAttack),
                two_points: true,
                minute: Some(4),
                occurred_at: None,
            }),
        )];

        let score = Netball::from_events(&events, None);
        assert_eq!(score.score.get("kestrels"), Some(&2));
    }

    /// The bug this guards against: `minute` is quarter-relative and reset
    /// every quarter, so two goals in different quarters can carry the same
    /// (or an out-of-order) `minute` — sorting the events list on that alone
    /// scrambles later quarters in with earlier ones. `occurred_at` is
    /// absolute, so folding always produces goals/fouls in true chronological
    /// (recorded) order regardless of what `minute` says, and it's stamped
    /// from the envelope's own clock even when the client sends none.
    #[test]
    fn goals_and_fouls_are_stamped_with_occurred_at_from_the_envelope_in_recorded_order() {
        let events = vec![
            (ts(0), goal("kestrels", 3)),
            (
                ts(1),
                NetballLiveEvent::Period(NetballPeriodEvent {
                    period: NetballPeriod::QuarterOneEnd,
                    score: HashMap::from([("kestrels".to_string(), 1)]),
                }),
            ),
            // A new quarter's clock resets, so this goal's `minute` (2) is
            // numerically *less* than the first goal's (3) despite happening
            // later in the match — exactly the scrambling `minute`-only
            // sorting produced.
            (ts(2), goal("kestrels", 2)),
        ];

        let score = Netball::from_events(&events, None);
        let goals = score.goals.as_ref().unwrap();
        assert_eq!(goals.len(), 2);
        assert_eq!(goals[0].occurred_at, Some(ts(0)));
        assert_eq!(goals[1].occurred_at, Some(ts(2)));
        // Recorded (array) order already reflects true chronological order,
        // regardless of the quarter-relative `minute` values above.
        assert!(goals[0].occurred_at < goals[1].occurred_at);
    }

    #[test]
    fn incremental_and_full_fold_agree() {
        let events = vec![
            (ts(0), goal("kestrels", 2)),
            (ts(1), goal("harriers", 5)),
            (
                ts(2),
                NetballLiveEvent::Period(NetballPeriodEvent {
                    period: NetballPeriod::QuarterOneEnd,
                    score: HashMap::from([
                        ("kestrels".to_string(), 1),
                        ("harriers".to_string(), 1),
                    ]),
                }),
            ),
        ];

        let full = Netball::from_events(&events, None);

        let mut incremental = NetballScore {
            inner: scoring::NetballScore {
                score: HashMap::new(),
                goals: Some(Vec::new()),
                fouls: Some(Vec::new()),
                period: None,
                period_times: Some(HashMap::new()),
                period_scores: Some(HashMap::new()),
            },
            players: HashMap::new(),
        };
        for (occurred_at, event) in &events {
            Netball::apply_event(&mut incremental, *occurred_at, event, None);
        }

        assert_eq!(incremental.score, full.score);
        assert_eq!(
            incremental.goals.as_ref().unwrap().len(),
            full.goals.as_ref().unwrap().len()
        );
        assert_eq!(incremental.period_times, full.period_times);
        assert_eq!(incremental.period_scores, full.period_scores);
    }

    /// Round-tripping through the DAO mirror must reproduce the same wire
    /// JSON as the original — the property that actually matters here, since
    /// a mapping bug is a value silently changing shape or going missing.
    #[test]
    fn netball_live_event_round_trips_through_dao_mirror() {
        let events = vec![
            NetballLiveEvent::Goal(NetballGoalEvent {
                side_id: "kestrels".into(),
                scorer_player_id: Some("shooter_1".into()),
                scorer_position: Some(NetballPosition::GoalShooter),
                two_points: false,
                minute: Some(4),
                occurred_at: Some(parse_ts("2024-05-01T20:04:00.000Z")),
            }),
            NetballLiveEvent::Foul(NetballFoulEvent {
                side_id: "harriers".into(),
                player_id: Some("defender_1".into()),
                foul_kind: NetballFoulKind::Contact,
                minute: Some(6),
                occurred_at: Some(parse_ts("2024-05-01T20:06:00.000Z")),
            }),
            NetballLiveEvent::Period(NetballPeriodEvent {
                period: NetballPeriod::QuarterOneEnd,
                score: HashMap::from([("kestrels".to_string(), 12), ("harriers".to_string(), 9)]),
            }),
        ];

        for event in events {
            let input = LiveEventInput::Netball(event);
            let original_json = input.to_json();
            let round_tripped = live_event_payload_from_record(&live_event_input_to_record(&input));
            assert_eq!(original_json, round_tripped.to_json());
        }
    }

    #[test]
    fn netball_format_round_trips_through_dao_mirror() {
        let format = MatchFormat::Netball(NetballFormat {
            num_quarters: 4,
            quarter_length_minutes: 15,
            two_point_zone: false,
            extra_time: true,
        });
        let original_json = format.to_json();
        let round_tripped = match_format_from_record(&match_format_to_record(&format));
        assert_eq!(original_json, round_tripped.to_json());
    }

    #[test]
    fn netball_score_round_trips_through_dao_mirror() {
        use crate::models::Score;

        let scores = vec![
            // A manually-entered / quarter-only-scored netball result: goal
            // tally only, no goal-by-goal detail.
            Score::Netball(NetballScore {
                inner: scoring::NetballScore {
                    score: HashMap::from([
                        ("kestrels".to_string(), 45),
                        ("harriers".to_string(), 38),
                    ]),
                    goals: None,
                    fouls: None,
                    period: Some(NetballPeriod::FullTime),
                    period_times: None,
                    period_scores: Some(HashMap::from([
                        (
                            NetballPeriod::QuarterOneEnd,
                            HashMap::from([
                                ("kestrels".to_string(), 12),
                                ("harriers".to_string(), 9),
                            ]),
                        ),
                        (
                            NetballPeriod::FullTime,
                            HashMap::from([
                                ("kestrels".to_string(), 45),
                                ("harriers".to_string(), 38),
                            ]),
                        ),
                    ])),
                },
                players: HashMap::new(),
            }),
            // A live-scored (event-by-event) netball result: full goal/foul
            // detail.
            Score::Netball(NetballScore {
                inner: scoring::NetballScore {
                    score: HashMap::from([
                        ("kestrels".to_string(), 2),
                        ("harriers".to_string(), 1),
                    ]),
                    goals: Some(vec![
                        NetballGoalEvent {
                            side_id: "kestrels".into(),
                            scorer_player_id: Some("player_1".into()),
                            scorer_position: Some(NetballPosition::GoalShooter),
                            two_points: false,
                            minute: Some(3),
                            occurred_at: Some(parse_ts("2024-05-01T20:03:00.000Z")),
                        },
                        NetballGoalEvent {
                            side_id: "kestrels".into(),
                            scorer_player_id: Some("player_2".into()),
                            scorer_position: Some(NetballPosition::GoalAttack),
                            two_points: true,
                            minute: Some(7),
                            occurred_at: Some(parse_ts("2024-05-01T20:07:00.000Z")),
                        },
                    ]),
                    fouls: Some(vec![NetballFoulEvent {
                        side_id: "harriers".into(),
                        player_id: Some("player_3".into()),
                        foul_kind: NetballFoulKind::Obstruction,
                        minute: Some(5),
                        occurred_at: Some(parse_ts("2024-05-01T20:05:00.000Z")),
                    }]),
                    period: Some(NetballPeriod::QuarterOneEnd),
                    period_times: Some(HashMap::from([(
                        NetballPeriod::QuarterOneEnd,
                        parse_ts("2024-05-01T20:15:00.000Z"),
                    )])),
                    period_scores: Some(HashMap::from([(
                        NetballPeriod::QuarterOneEnd,
                        HashMap::from([("kestrels".to_string(), 2), ("harriers".to_string(), 1)]),
                    )])),
                },
                players: HashMap::new(),
            }),
        ];

        for score in scores {
            let original_json = score.to_json();
            let round_tripped =
                crate::mapping::score_from_record(&crate::mapping::score_to_record(&score));
            assert_eq!(original_json, round_tripped.to_json());
        }
    }

    /// `UserStats.netball` carries the common counters flattened in next to
    /// `goals` (the same shape as cricket's/football's stats), so a client
    /// reading only `matches_played`/`wins`/... keeps working unchanged.
    #[test]
    fn netball_stats_serialize_flat_with_goals() {
        use agon_services_core::dao::records::{GenericSportStatsRecord, UserStatsRecord};

        let stats = crate::mapping::user_stats_from_record(&UserStatsRecord {
            netball: Some(NetballStatsRecord {
                common: GenericSportStatsRecord {
                    matches_played: 4,
                    wins: 3,
                    draws: 0,
                    losses: 1,
                },
                goals: 17,
            }),
            ..Default::default()
        });
        let json = stats.to_json().expect("serializes");
        let netball = json["netball"].as_object().expect("netball stats present");
        assert_eq!(netball["matches_played"], 4);
        assert_eq!(netball["wins"], 3);
        assert_eq!(netball["losses"], 1);
        assert_eq!(netball["win_percentage"], 75.0);
        assert_eq!(netball["goals"], 17);
        assert!(json["football"].is_null(), "no stats for an unplayed sport");
    }
}
