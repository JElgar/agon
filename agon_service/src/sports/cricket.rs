//! Cricket: its API types and `Sport` impl. The most involved sport: its
//! event fold is stateful (an innings' batting and bowling cards, extras,
//! fall of wickets and the next-ball context all update on every delivery),
//! and its format (`balls_per_over`, wide/no-ball rules) drives that fold's
//! math, not just client display.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use poem_openapi::Object;

use agon_services_core::sports::cricket::{
    BestBowlingFiguresRecord, CricketBattingEntryRecord, CricketBowlingEntryRecord,
    CricketDeliveryExtraRecord, CricketDeliveryRecord, CricketDeliveryWicketRecord,
    CricketDismissalKindRecord, CricketDismissalRecord, CricketExtraKindRecord,
    CricketExtrasRecord, CricketFallOfWicketRecord, CricketFormatRecord,
    CricketInningsEndEventRecord, CricketInningsStartEventRecord, CricketLiveEventRecord,
    CricketMatchStatsRecord, CricketRetireEventRecord, CricketScoreInningsRecord,
    CricketScoreRecord, CricketStatsRecord, InningsEndReasonRecord, NextBallContextRecord,
    OversRecord,
};
use agon_services_core::sports::cricket::{Cricket, CricketBestsRecord, CricketSideResultRecord};

use crate::mapping::{best_figure_from_record, generic_stats_from_record, parse_ts_opt};
use crate::models::{BestFigure, GenericPlayerStats};
use crate::sports::Sport;
use agon_core::cricket as scoring;
use agon_core::sport::Sport as CoreSport;

impl Sport for Cricket {
    type Score = CricketScore;
    type Format = CricketFormat;
    type LiveEvent = CricketLiveEvent;
    type PlayerStats = CricketPlayerStats;
    type MatchStats = CricketMatchStats;
    type Bests = CricketBests;
    type SideResult = CricketSideResult;

    fn new_score() -> CricketScore {
        CricketScore {
            inner: <scoring::Cricket as CoreSport>::new_score(),
            players: HashMap::new(),
        }
    }

    fn apply_event(
        score: &mut CricketScore,
        occurred_at: DateTime<Utc>,
        event: &CricketLiveEvent,
        format: Option<&CricketFormat>,
    ) {
        <scoring::Cricket as CoreSport>::apply_event(&mut score.inner, occurred_at, event, format);
    }

    fn winner(score: &CricketScore, side_ids: &[String]) -> Option<String> {
        <scoring::Cricket as CoreSport>::winner(&score.inner, side_ids)
    }

    fn side_ids(score: &CricketScore) -> Vec<&str> {
        score
            .innings
            .iter()
            .flat_map(|i| [i.batting_side_id.as_str(), i.bowling_side_id.as_str()])
            .collect()
    }

    /// `next_ball_context`'s striker, non-striker, bowler and previous-over
    /// bowler; each innings' batting, bowling and fall-of-wicket entries (plus a
    /// dismissal's bowler and fielder); and `recent_deliveries` (plus each
    /// delivery's wicket).
    fn player_ids(score: &CricketScore) -> Vec<String> {
        let mut ids = Vec::new();
        if let Some(ctx) = &score.next_ball_context {
            ids.extend(ctx.striker_player_id.clone());
            ids.extend(ctx.non_striker_player_id.clone());
            ids.extend(ctx.bowler_player_id.clone());
            ids.extend(ctx.previous_over_bowler_player_id.clone());
        }
        for innings in &score.innings {
            for entry in innings.batting.iter().flatten() {
                ids.push(entry.player_id.clone());
                if let Some(d) = &entry.dismissal {
                    ids.extend(d.bowler_player_id.clone());
                    ids.extend(d.fielder_player_id.clone());
                }
            }
            for entry in innings.bowling.iter().flatten() {
                ids.push(entry.player_id.clone());
            }
            for fow in innings.fall_of_wickets.iter().flatten() {
                ids.push(fow.player_id.clone());
            }
        }
        for delivery in score.recent_deliveries.iter().flatten() {
            ids.push(delivery.bowler_player_id.clone());
            ids.push(delivery.striker_player_id.clone());
            ids.push(delivery.non_striker_player_id.clone());
            if let Some(w) = &delivery.wicket {
                ids.push(w.dismissed_player_id.clone());
                ids.extend(w.bowler_player_id.clone());
                ids.extend(w.fielder_player_id.clone());
            }
        }
        ids
    }

    fn resolve_ids(
        s: &CricketScore,
        side_ids: &HashMap<String, String>,
        player_ids: &HashMap<String, String>,
    ) -> Option<CricketScore> {
        let map = |client_id: &str| side_ids.get(client_id).cloned();
        let pmap = |client_id: &str| player_ids.get(client_id).cloned();
        let pmap_opt = |id: &Option<String>| -> Option<Option<String>> {
            match id {
                Some(id) => pmap(id).map(Some),
                None => Some(None),
            }
        };

        let mut innings = Vec::with_capacity(s.innings.len());
        for i in &s.innings {
            let batting = match &i.batting {
                Some(bs) => {
                    let mut out = Vec::with_capacity(bs.len());
                    for b in bs {
                        let dismissal = match &b.dismissal {
                            Some(d) => Some(CricketDismissal {
                                kind: d.kind.clone(),
                                bowler_player_id: pmap_opt(&d.bowler_player_id)?,
                                fielder_player_id: pmap_opt(&d.fielder_player_id)?,
                            }),
                            None => None,
                        };
                        out.push(CricketBattingEntry {
                            player_id: pmap(&b.player_id)?,
                            runs: b.runs,
                            balls_faced: b.balls_faced,
                            fours: b.fours,
                            sixes: b.sixes,
                            dismissal,
                            batting_position: b.batting_position,
                        });
                    }
                    Some(out)
                }
                None => None,
            };
            let bowling = match &i.bowling {
                Some(bs) => {
                    let mut out = Vec::with_capacity(bs.len());
                    for b in bs {
                        out.push(CricketBowlingEntry {
                            player_id: pmap(&b.player_id)?,
                            overs: b.overs,
                            maidens: b.maidens,
                            runs_conceded: b.runs_conceded,
                            wickets: b.wickets,
                            wides: b.wides,
                            no_balls: b.no_balls,
                        });
                    }
                    Some(out)
                }
                None => None,
            };
            let fall_of_wickets = match &i.fall_of_wickets {
                Some(fs) => {
                    let mut out = Vec::with_capacity(fs.len());
                    for f in fs {
                        out.push(CricketFallOfWicket {
                            wicket: f.wicket,
                            runs: f.runs,
                            player_id: pmap(&f.player_id)?,
                            overs: f.overs,
                        });
                    }
                    Some(out)
                }
                None => None,
            };
            innings.push(CricketScoreInnings {
                batting_side_id: map(&i.batting_side_id)?,
                bowling_side_id: map(&i.bowling_side_id)?,
                runs: i.runs,
                wickets: i.wickets,
                overs: i.overs,
                declared: i.declared,
                batting,
                bowling,
                fall_of_wickets,
                extras: i.extras.clone(),
            });
        }
        let recent_deliveries = match &s.recent_deliveries {
            Some(ds) => {
                let mut out = Vec::with_capacity(ds.len());
                for d in ds {
                    out.push(CricketDelivery {
                        over: d.over,
                        ball: d.ball,
                        bowler_player_id: pmap(&d.bowler_player_id)?,
                        striker_player_id: pmap(&d.striker_player_id)?,
                        non_striker_player_id: pmap(&d.non_striker_player_id)?,
                        runs_off_bat: d.runs_off_bat,
                        extra: d.extra.clone(),
                        wicket: match &d.wicket {
                            Some(w) => Some(CricketDeliveryWicket {
                                kind: w.kind.clone(),
                                dismissed_player_id: pmap(&w.dismissed_player_id)?,
                                bowler_player_id: pmap_opt(&w.bowler_player_id)?,
                                fielder_player_id: pmap_opt(&w.fielder_player_id)?,
                            }),
                            None => None,
                        },
                        occurred_at: d.occurred_at,
                    });
                }
                Some(out)
            }
            None => None,
        };
        let next_ball_context = match &s.next_ball_context {
            Some(ctx) => Some(NextBallContext {
                striker_player_id: pmap_opt(&ctx.striker_player_id)?,
                non_striker_player_id: pmap_opt(&ctx.non_striker_player_id)?,
                bowler_player_id: pmap_opt(&ctx.bowler_player_id)?,
                over: ctx.over,
                ball: ctx.ball,
                previous_over_bowler_player_id: pmap_opt(&ctx.previous_over_bowler_player_id)?,
                runs_conceded_this_over: ctx.runs_conceded_this_over,
            }),
            None => None,
        };
        Some(CricketScore {
            inner: scoring::CricketScore {
                innings,
                recent_deliveries,
                next_ball_context,
                awaiting_next_innings: s.awaiting_next_innings,
            },
            players: HashMap::new(),
        })
    }

    fn set_players(
        score: &mut CricketScore,
        resolved: HashMap<String, crate::models::RosterPreviewPlayer>,
    ) {
        score.players = resolved;
    }

    fn score_to_record(s: &CricketScore) -> CricketScoreRecord {
        CricketScoreRecord {
            innings: s.innings.iter().map(score_innings_to_record).collect(),
            recent_deliveries: s
                .recent_deliveries
                .as_ref()
                .map(|ds| ds.iter().map(delivery_to_record).collect()),
            next_ball_context: s
                .next_ball_context
                .as_ref()
                .map(next_ball_context_to_record),
            awaiting_next_innings: s.awaiting_next_innings,
        }
    }

    fn score_from_record(rec: &CricketScoreRecord) -> CricketScore {
        CricketScore {
            inner: scoring::CricketScore {
                innings: rec.innings.iter().map(score_innings_from_record).collect(),
                recent_deliveries: rec
                    .recent_deliveries
                    .as_ref()
                    .map(|ds| ds.iter().map(delivery_from_record).collect()),
                next_ball_context: rec
                    .next_ball_context
                    .as_ref()
                    .map(next_ball_context_from_record),
                awaiting_next_innings: rec.awaiting_next_innings,
            },
            // Not stored — `crate::hydrate::hydrate_score_players` fills this afterward (see
            // `CricketScore::players`' doc comment).
            players: HashMap::new(),
        }
    }

    fn format_to_record(f: &CricketFormat) -> CricketFormatRecord {
        CricketFormatRecord {
            overs_per_innings: f.overs_per_innings,
            innings_per_side: f.innings_per_side,
            balls_per_over: f.balls_per_over,
            no_ball_penalty_runs: f.no_ball_penalty_runs,
            wide_penalty_runs: f.wide_penalty_runs,
            wide_is_extra_ball: f.wide_is_extra_ball,
            no_ball_is_extra_ball: f.no_ball_is_extra_ball,
            free_hit_after_no_ball: f.free_hit_after_no_ball,
        }
    }

    fn format_from_record(f: &CricketFormatRecord) -> CricketFormat {
        CricketFormat {
            overs_per_innings: f.overs_per_innings,
            innings_per_side: f.innings_per_side,
            balls_per_over: f.balls_per_over,
            no_ball_penalty_runs: f.no_ball_penalty_runs,
            wide_penalty_runs: f.wide_penalty_runs,
            wide_is_extra_ball: f.wide_is_extra_ball,
            no_ball_is_extra_ball: f.no_ball_is_extra_ball,
            free_hit_after_no_ball: f.free_hit_after_no_ball,
        }
    }

    fn live_event_to_record(event: &CricketLiveEvent) -> CricketLiveEventRecord {
        match event {
            CricketLiveEvent::Delivery(d) => {
                CricketLiveEventRecord::Delivery(delivery_to_record(d))
            }
            CricketLiveEvent::Retire(r) => {
                CricketLiveEventRecord::Retire(CricketRetireEventRecord {
                    batter_player_id: r.batter_player_id.clone(),
                    retired_out: r.retired_out,
                })
            }
            CricketLiveEvent::InningsStart(s) => {
                CricketLiveEventRecord::InningsStart(CricketInningsStartEventRecord {
                    batting_side_id: s.batting_side_id.clone(),
                    bowling_side_id: s.bowling_side_id.clone(),
                })
            }
            CricketLiveEvent::InningsEnd(e) => {
                CricketLiveEventRecord::InningsEnd(CricketInningsEndEventRecord {
                    reason: innings_end_reason_to_record(&e.reason),
                })
            }
        }
    }

    fn live_event_from_record(rec: &CricketLiveEventRecord) -> CricketLiveEvent {
        match rec {
            CricketLiveEventRecord::Delivery(d) => {
                CricketLiveEvent::Delivery(delivery_from_record(d))
            }
            CricketLiveEventRecord::Retire(r) => CricketLiveEvent::Retire(CricketRetireEvent {
                batter_player_id: r.batter_player_id.clone(),
                retired_out: r.retired_out,
            }),
            CricketLiveEventRecord::InningsStart(s) => {
                CricketLiveEvent::InningsStart(CricketInningsStartEvent {
                    batting_side_id: s.batting_side_id.clone(),
                    bowling_side_id: s.bowling_side_id.clone(),
                })
            }
            CricketLiveEventRecord::InningsEnd(e) => {
                CricketLiveEvent::InningsEnd(CricketInningsEndEvent {
                    reason: innings_end_reason_from_record(&e.reason),
                })
            }
        }
    }

    fn side_result_from_record(rec: &CricketSideResultRecord) -> CricketSideResult {
        CricketSideResult {
            runs_for: rec.runs_for,
            wickets_lost: rec.wickets_lost,
            runs_against: rec.runs_against,
            wickets_taken: rec.wickets_taken,
        }
    }

    fn bests_from_record(rec: &CricketBestsRecord) -> CricketBests {
        CricketBests {
            best_runs: rec.runs.as_ref().map(|b| BestFigure {
                value: b.value as i32,
                match_id: b.match_id.clone(),
            }),
            best_bowling: rec.bowling.as_ref().map(|b| BestBowlingFigures {
                wickets: b.wickets as i32,
                runs_conceded: b.runs_conceded as i32,
                overs: balls_to_overs(b.balls_bowled as u32, 6),
                match_id: b.match_id.clone(),
            }),
        }
    }

    fn match_stats_from_record(rec: &CricketMatchStatsRecord) -> CricketMatchStats {
        CricketMatchStats {
            runs: rec.runs,
            wickets: rec.wickets,
            fours: rec.fours,
            sixes: rec.sixes,
            balls_faced: rec.balls_faced,
            dismissals: rec.dismissals,
            catches: rec.catches,
            runs_conceded: rec.runs_conceded,
            balls_bowled: rec.balls_bowled,
        }
    }

    fn stats_from_record(rec: &CricketStatsRecord) -> CricketPlayerStats {
        let strike_rate =
            (rec.balls_faced > 0).then_some((rec.runs as f32 / rec.balls_faced as f32) * 100.0);
        let batting_average =
            (rec.dismissals > 0).then_some(rec.runs as f32 / rec.dismissals as f32);
        let economy = (rec.balls_bowled > 0)
            .then_some(rec.runs_conceded as f32 / (rec.balls_bowled as f32 / 6.0));
        CricketPlayerStats {
            common: generic_stats_from_record(&rec.common),
            runs: rec.runs as i32,
            wickets: rec.wickets as i32,
            fours: rec.fours as i32,
            sixes: rec.sixes as i32,
            balls_faced: rec.balls_faced as i32,
            dismissals: rec.dismissals as i32,
            catches: rec.catches as i32,
            runs_conceded: rec.runs_conceded as i32,
            overs_bowled: balls_to_overs(rec.balls_bowled as u32, 6),
            strike_rate,
            batting_average,
            economy,
            best_runs: rec.best_runs.as_ref().map(best_figure_from_record),
            best_bowling: rec.best_bowling.as_ref().map(best_bowling_from_record),
        }
    }
}

// ---- API types ----------------------------------------------------------

pub use agon_core::cricket::{
    CricketBattingEntry, CricketBowlingEntry, CricketDelivery, CricketDeliveryExtra,
    CricketDeliveryWicket, CricketDismissal, CricketDismissalKind, CricketExtraKind, CricketExtras,
    CricketFallOfWicket, CricketFormat, CricketInningsEndEvent, CricketInningsStartEvent,
    CricketLiveEvent, CricketRetireEvent, CricketScoreInnings, InningsEndReason, NextBallContext,
    Overs, balls_to_overs,
};

/// A cricket score: the shared score plus live name/avatar for every player
/// id referenced anywhere in it — `next_ball_context`'s striker/non-striker/
/// bowler, each innings' batting/bowling/fall-of-wicket entries and
/// `recent_deliveries` — keyed by that same (match-scoped) player id. Look a
/// player up here instead of scanning `Match.players`, which a feed/search
/// card's trimmed match type doesn't carry at all. `score_from_record` and
/// `Sport::from_events` (the DAO-only paths) always leave `players` empty,
/// since neither has access to player records;
/// `crate::hydrate::hydrate_score_players` fills it afterward with one
/// targeted `Dao::batch_get_match_players` lookup for exactly the ids this
/// score references. Not persisted (no counterpart on `ScoreRecord`).
#[derive(Object)]
pub(crate) struct CricketScore {
    #[oai(flatten)]
    pub(crate) inner: scoring::CricketScore,
    players: HashMap<String, crate::models::RosterPreviewPlayer>,
}

impl std::ops::Deref for CricketScore {
    type Target = scoring::CricketScore;
    fn deref(&self) -> &scoring::CricketScore {
        &self.inner
    }
}

impl std::ops::DerefMut for CricketScore {
    fn deref_mut(&mut self) -> &mut scoring::CricketScore {
        &mut self.inner
    }
}

/// A personal-best single-match bowling spell: most wickets taken, plus the
/// runs conceded and overs bowled in that same spell — e.g. "5 wickets for
/// 32 runs off 5.4 overs", not just "5 wickets". Ranked by wickets alone
/// (ties aren't broken by economy). Only ever increases — same reasoning as
/// `BestFigure`.
#[derive(Object)]
pub struct BestBowlingFigures {
    pub wickets: i32,
    pub runs_conceded: i32,
    pub overs: Overs,
    pub match_id: String,
}

/// A team's cricket scoreline summed over a set of matches: runs scored and
/// wickets lost batting, runs conceded and wickets taken bowling, extras
/// included.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct CricketSideResult {
    pub runs_for: u64,
    pub wickets_lost: u64,
    pub runs_against: u64,
    pub wickets_taken: u64,
}

/// Cricket counters summed over a set of matches, for a team or a player.
/// Same meaning as the `CricketPlayerStats` counters of the same name;
/// `balls_bowled` is legal balls, each match's counted in its own over
/// length.
#[derive(Object, Debug, Clone, PartialEq, Eq)]
pub struct CricketMatchStats {
    pub runs: u64,
    pub wickets: u64,
    pub fours: u64,
    pub sixes: u64,
    pub balls_faced: u64,
    pub dismissals: u64,
    pub catches: u64,
    pub runs_conceded: u64,
    pub balls_bowled: u64,
}

/// A player's single-match cricket bests.
#[derive(Object)]
pub struct CricketBests {
    /// Highest score in a single match.
    pub best_runs: Option<BestFigure>,
    /// Best single-match bowling spell: most wickets, fewest runs on a tie.
    pub best_bowling: Option<BestBowlingFigures>,
}

/// Lifetime cricket stats: the common counters plus a batting/bowling summary
/// derived from every confirmed match's box score. `strike_rate`/
/// `batting_average`/`economy` are derived server-side (`None` when their
/// divisor is zero), the same convention as `GenericPlayerStats::
/// win_percentage`.
#[derive(Object)]
pub struct CricketPlayerStats {
    #[oai(flatten)]
    pub common: GenericPlayerStats,
    pub runs: i32,
    pub wickets: i32,
    pub fours: i32,
    pub sixes: i32,
    /// Legal balls faced while batting (career total).
    pub balls_faced: i32,
    /// Times out as a batter — divisor for `batting_average`.
    pub dismissals: i32,
    /// Catches taken.
    pub catches: i32,
    /// Runs conceded while bowling (career total) — divisor for `economy`.
    pub runs_conceded: i32,
    /// Overs bowled (career total). Each contributing match's legal-ball
    /// count is exact (computed from that match's own `balls_per_over`, 5 or
    /// 6 or otherwise, not assumed) — only turning the resulting cross-match
    /// ball total back into an "X overs Y balls" figure uses a fixed
    /// standard 6-ball over, the same convention real-world career bowling
    /// figures are always reported in regardless of which formats
    /// contributed to them.
    pub overs_bowled: Overs,
    /// Runs scored per 100 balls faced. `None` with zero balls faced.
    pub strike_rate: Option<f32>,
    /// Runs scored per dismissal — an undismissed batter has no average to
    /// show. `None` with zero dismissals.
    pub batting_average: Option<f32>,
    /// Runs conceded per over bowled. `None` with zero overs bowled.
    pub economy: Option<f32>,
    /// Highest score in a single match.
    pub best_runs: Option<BestFigure>,
    /// Best single-match bowling spell — `overs` is the exact figure from
    /// that one match (no cross-format approximation needed, unlike
    /// `overs_bowled` above).
    pub best_bowling: Option<BestBowlingFigures>,
}

fn best_bowling_from_record(b: &BestBowlingFiguresRecord) -> BestBowlingFigures {
    BestBowlingFigures {
        wickets: b.wickets as i32,
        runs_conceded: b.runs_conceded as i32,
        // The exact figure from that one match — no conversion/assumption
        // needed, unlike `overs_bowled` (a cross-match total).
        overs: overs_from_record(&b.overs),
        match_id: b.match_id.clone(),
    }
}

// ---- Record mapping helpers ---------------------------------------------

fn overs_to_record(overs: &Overs) -> OversRecord {
    OversRecord {
        overs: overs.overs,
        balls: overs.balls,
    }
}

fn overs_from_record(rec: &OversRecord) -> Overs {
    Overs {
        overs: rec.overs,
        balls: rec.balls,
    }
}

fn dismissal_to_record(d: &CricketDismissal) -> CricketDismissalRecord {
    CricketDismissalRecord {
        kind: dismissal_kind_to_record(&d.kind),
        bowler_player_id: d.bowler_player_id.clone(),
        fielder_player_id: d.fielder_player_id.clone(),
    }
}

fn dismissal_from_record(rec: &CricketDismissalRecord) -> CricketDismissal {
    CricketDismissal {
        kind: dismissal_kind_from_record(&rec.kind),
        bowler_player_id: rec.bowler_player_id.clone(),
        fielder_player_id: rec.fielder_player_id.clone(),
    }
}

fn batting_entry_to_record(b: &CricketBattingEntry) -> CricketBattingEntryRecord {
    CricketBattingEntryRecord {
        player_id: b.player_id.clone(),
        runs: b.runs,
        balls_faced: b.balls_faced,
        fours: b.fours,
        sixes: b.sixes,
        dismissal: b.dismissal.as_ref().map(dismissal_to_record),
        batting_position: b.batting_position,
    }
}

fn batting_entry_from_record(rec: &CricketBattingEntryRecord) -> CricketBattingEntry {
    CricketBattingEntry {
        player_id: rec.player_id.clone(),
        runs: rec.runs,
        balls_faced: rec.balls_faced,
        fours: rec.fours,
        sixes: rec.sixes,
        dismissal: rec.dismissal.as_ref().map(dismissal_from_record),
        batting_position: rec.batting_position,
    }
}

fn bowling_entry_to_record(b: &CricketBowlingEntry) -> CricketBowlingEntryRecord {
    CricketBowlingEntryRecord {
        player_id: b.player_id.clone(),
        overs: overs_to_record(&b.overs),
        maidens: b.maidens,
        runs_conceded: b.runs_conceded,
        wickets: b.wickets,
        wides: b.wides,
        no_balls: b.no_balls,
    }
}

fn bowling_entry_from_record(rec: &CricketBowlingEntryRecord) -> CricketBowlingEntry {
    CricketBowlingEntry {
        player_id: rec.player_id.clone(),
        overs: overs_from_record(&rec.overs),
        maidens: rec.maidens,
        runs_conceded: rec.runs_conceded,
        wickets: rec.wickets,
        wides: rec.wides,
        no_balls: rec.no_balls,
    }
}

fn extras_to_record(e: &CricketExtras) -> CricketExtrasRecord {
    CricketExtrasRecord {
        byes: e.byes,
        leg_byes: e.leg_byes,
        wides: e.wides,
        no_balls: e.no_balls,
        penalty: e.penalty,
    }
}

fn extras_from_record(rec: &CricketExtrasRecord) -> CricketExtras {
    CricketExtras {
        byes: rec.byes,
        leg_byes: rec.leg_byes,
        wides: rec.wides,
        no_balls: rec.no_balls,
        penalty: rec.penalty,
    }
}

fn fall_of_wicket_to_record(f: &CricketFallOfWicket) -> CricketFallOfWicketRecord {
    CricketFallOfWicketRecord {
        wicket: f.wicket,
        runs: f.runs,
        player_id: f.player_id.clone(),
        overs: f.overs.map(|o| overs_to_record(&o)),
    }
}

fn fall_of_wicket_from_record(rec: &CricketFallOfWicketRecord) -> CricketFallOfWicket {
    CricketFallOfWicket {
        wicket: rec.wicket,
        runs: rec.runs,
        player_id: rec.player_id.clone(),
        overs: rec.overs.map(|o| overs_from_record(&o)),
    }
}

fn score_innings_to_record(i: &CricketScoreInnings) -> CricketScoreInningsRecord {
    CricketScoreInningsRecord {
        batting_side_id: i.batting_side_id.clone(),
        bowling_side_id: i.bowling_side_id.clone(),
        runs: i.runs,
        wickets: i.wickets,
        overs: overs_to_record(&i.overs),
        declared: i.declared,
        batting: i
            .batting
            .as_ref()
            .map(|bs| bs.iter().map(batting_entry_to_record).collect()),
        bowling: i
            .bowling
            .as_ref()
            .map(|bs| bs.iter().map(bowling_entry_to_record).collect()),
        fall_of_wickets: i
            .fall_of_wickets
            .as_ref()
            .map(|fs| fs.iter().map(fall_of_wicket_to_record).collect()),
        extras: i.extras.as_ref().map(extras_to_record),
    }
}

fn score_innings_from_record(rec: &CricketScoreInningsRecord) -> CricketScoreInnings {
    CricketScoreInnings {
        batting_side_id: rec.batting_side_id.clone(),
        bowling_side_id: rec.bowling_side_id.clone(),
        runs: rec.runs,
        wickets: rec.wickets,
        overs: overs_from_record(&rec.overs),
        declared: rec.declared,
        batting: rec
            .batting
            .as_ref()
            .map(|bs| bs.iter().map(batting_entry_from_record).collect()),
        bowling: rec
            .bowling
            .as_ref()
            .map(|bs| bs.iter().map(bowling_entry_from_record).collect()),
        fall_of_wickets: rec
            .fall_of_wickets
            .as_ref()
            .map(|fs| fs.iter().map(fall_of_wicket_from_record).collect()),
        extras: rec.extras.as_ref().map(extras_from_record),
    }
}

fn delivery_to_record(d: &CricketDelivery) -> CricketDeliveryRecord {
    CricketDeliveryRecord {
        over: d.over,
        ball: d.ball,
        bowler_player_id: d.bowler_player_id.clone(),
        striker_player_id: d.striker_player_id.clone(),
        non_striker_player_id: d.non_striker_player_id.clone(),
        runs_off_bat: d.runs_off_bat,
        extra: d.extra.as_ref().map(delivery_extra_to_record),
        wicket: d.wicket.as_ref().map(delivery_wicket_to_record),
        occurred_at: d
            .occurred_at
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    }
}

fn delivery_from_record(rec: &CricketDeliveryRecord) -> CricketDelivery {
    CricketDelivery {
        over: rec.over,
        ball: rec.ball,
        bowler_player_id: rec.bowler_player_id.clone(),
        striker_player_id: rec.striker_player_id.clone(),
        non_striker_player_id: rec.non_striker_player_id.clone(),
        runs_off_bat: rec.runs_off_bat,
        extra: rec.extra.as_ref().map(delivery_extra_from_record),
        wicket: rec.wicket.as_ref().map(delivery_wicket_from_record),
        occurred_at: parse_ts_opt(&rec.occurred_at),
    }
}

fn delivery_extra_to_record(e: &CricketDeliveryExtra) -> CricketDeliveryExtraRecord {
    CricketDeliveryExtraRecord {
        kind: extra_kind_to_record(&e.kind),
        runs: e.runs,
    }
}

fn delivery_extra_from_record(rec: &CricketDeliveryExtraRecord) -> CricketDeliveryExtra {
    CricketDeliveryExtra {
        kind: extra_kind_from_record(&rec.kind),
        runs: rec.runs,
    }
}

fn extra_kind_to_record(kind: &CricketExtraKind) -> CricketExtraKindRecord {
    match kind {
        CricketExtraKind::Wide => CricketExtraKindRecord::Wide,
        CricketExtraKind::NoBall => CricketExtraKindRecord::NoBall,
        CricketExtraKind::Bye => CricketExtraKindRecord::Bye,
        CricketExtraKind::LegBye => CricketExtraKindRecord::LegBye,
        CricketExtraKind::Penalty => CricketExtraKindRecord::Penalty,
    }
}

fn extra_kind_from_record(rec: &CricketExtraKindRecord) -> CricketExtraKind {
    match rec {
        CricketExtraKindRecord::Wide => CricketExtraKind::Wide,
        CricketExtraKindRecord::NoBall => CricketExtraKind::NoBall,
        CricketExtraKindRecord::Bye => CricketExtraKind::Bye,
        CricketExtraKindRecord::LegBye => CricketExtraKind::LegBye,
        CricketExtraKindRecord::Penalty => CricketExtraKind::Penalty,
    }
}

fn delivery_wicket_to_record(w: &CricketDeliveryWicket) -> CricketDeliveryWicketRecord {
    CricketDeliveryWicketRecord {
        kind: dismissal_kind_to_record(&w.kind),
        dismissed_player_id: w.dismissed_player_id.clone(),
        bowler_player_id: w.bowler_player_id.clone(),
        fielder_player_id: w.fielder_player_id.clone(),
    }
}

fn delivery_wicket_from_record(rec: &CricketDeliveryWicketRecord) -> CricketDeliveryWicket {
    CricketDeliveryWicket {
        kind: dismissal_kind_from_record(&rec.kind),
        dismissed_player_id: rec.dismissed_player_id.clone(),
        bowler_player_id: rec.bowler_player_id.clone(),
        fielder_player_id: rec.fielder_player_id.clone(),
    }
}

fn dismissal_kind_to_record(kind: &CricketDismissalKind) -> CricketDismissalKindRecord {
    match kind {
        CricketDismissalKind::Bowled => CricketDismissalKindRecord::Bowled,
        CricketDismissalKind::Caught => CricketDismissalKindRecord::Caught,
        CricketDismissalKind::LegBeforeWicket => CricketDismissalKindRecord::LegBeforeWicket,
        CricketDismissalKind::RunOut => CricketDismissalKindRecord::RunOut,
        CricketDismissalKind::Stumped => CricketDismissalKindRecord::Stumped,
        CricketDismissalKind::HitWicket => CricketDismissalKindRecord::HitWicket,
        CricketDismissalKind::RetiredOut => CricketDismissalKindRecord::RetiredOut,
        CricketDismissalKind::RetiredHurt => CricketDismissalKindRecord::RetiredHurt,
    }
}

fn dismissal_kind_from_record(rec: &CricketDismissalKindRecord) -> CricketDismissalKind {
    match rec {
        CricketDismissalKindRecord::Bowled => CricketDismissalKind::Bowled,
        CricketDismissalKindRecord::Caught => CricketDismissalKind::Caught,
        CricketDismissalKindRecord::LegBeforeWicket => CricketDismissalKind::LegBeforeWicket,
        CricketDismissalKindRecord::RunOut => CricketDismissalKind::RunOut,
        CricketDismissalKindRecord::Stumped => CricketDismissalKind::Stumped,
        CricketDismissalKindRecord::HitWicket => CricketDismissalKind::HitWicket,
        CricketDismissalKindRecord::RetiredOut => CricketDismissalKind::RetiredOut,
        CricketDismissalKindRecord::RetiredHurt => CricketDismissalKind::RetiredHurt,
    }
}

fn next_ball_context_to_record(ctx: &NextBallContext) -> NextBallContextRecord {
    NextBallContextRecord {
        striker_player_id: ctx.striker_player_id.clone(),
        non_striker_player_id: ctx.non_striker_player_id.clone(),
        bowler_player_id: ctx.bowler_player_id.clone(),
        over: ctx.over,
        ball: ctx.ball,
        previous_over_bowler_player_id: ctx.previous_over_bowler_player_id.clone(),
        runs_conceded_this_over: ctx.runs_conceded_this_over,
    }
}

fn next_ball_context_from_record(rec: &NextBallContextRecord) -> NextBallContext {
    NextBallContext {
        striker_player_id: rec.striker_player_id.clone(),
        non_striker_player_id: rec.non_striker_player_id.clone(),
        bowler_player_id: rec.bowler_player_id.clone(),
        over: rec.over,
        ball: rec.ball,
        previous_over_bowler_player_id: rec.previous_over_bowler_player_id.clone(),
        runs_conceded_this_over: rec.runs_conceded_this_over,
    }
}

fn innings_end_reason_to_record(reason: &InningsEndReason) -> InningsEndReasonRecord {
    match reason {
        InningsEndReason::AllOut => InningsEndReasonRecord::AllOut,
        InningsEndReason::OversComplete => InningsEndReasonRecord::OversComplete,
        InningsEndReason::Declared => InningsEndReasonRecord::Declared,
        InningsEndReason::TargetReached => InningsEndReasonRecord::TargetReached,
    }
}

fn innings_end_reason_from_record(rec: &InningsEndReasonRecord) -> InningsEndReason {
    match rec {
        InningsEndReasonRecord::AllOut => InningsEndReason::AllOut,
        InningsEndReasonRecord::OversComplete => InningsEndReason::OversComplete,
        InningsEndReasonRecord::Declared => InningsEndReason::Declared,
        InningsEndReasonRecord::TargetReached => InningsEndReason::TargetReached,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod bests_tests {
    use super::*;
    use agon_services_core::sports::bests::BestCount;
    use agon_services_core::sports::cricket::BestSpell;

    #[test]
    fn spell_balls_become_overs_and_balls() {
        let rec = CricketBestsRecord {
            runs: Some(BestCount {
                value: 54,
                match_id: "m1".into(),
            }),
            bowling: Some(BestSpell {
                wickets: 3,
                runs_conceded: 14,
                balls_bowled: 26,
                match_id: "m2".into(),
            }),
        };
        let b = Cricket::bests_from_record(&rec);
        assert_eq!(b.best_runs.unwrap().value, 54);
        let spell = b.best_bowling.unwrap();
        assert_eq!((spell.overs.overs, spell.overs.balls), (4, 2));
    }
}
