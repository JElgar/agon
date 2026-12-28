//! Cricket: the score, event and format types, the live-event fold, and the
//! winner. Plain serde types with no backend dependency; `agon_service` uses
//! them directly as its API types (via the `openapi` feature) and the browser
//! gets generated TypeScript for them (via the `wasm` feature).

use std::collections::HashMap;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::sport::{Overlap, Sport, two_side_winner};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketFormat {
    /// Overs per innings; `None` = unlimited (e.g. a declaration format).
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub overs_per_innings: Option<u32>,
    /// Innings per side — 1 (limited-overs) or 2 (first-class/test-style).
    pub innings_per_side: u32,
    /// Legal deliveries per over — 6 for almost everything, 5 for The
    /// Hundred. Unlike the rest of this struct, this one *is* load-bearing
    /// on the server: it drives the overs-bowled math in this module's event
    /// fold, not just client display.
    pub balls_per_over: u32,
    /// Runs awarded for a no-ball's mandatory penalty (excludes any runs off
    /// the bat, which are recorded separately).
    pub no_ball_penalty_runs: u32,
    /// Runs awarded for a wide.
    pub wide_penalty_runs: u32,
    /// Whether a wide is re-bowled as an extra delivery (the standard rule —
    /// `true`) or simply counts as one of the over's legal balls alongside its
    /// penalty runs (a casual/social variant some sides play to keep overs
    /// moving).
    pub wide_is_extra_ball: bool,
    /// Whether a no-ball is re-bowled as an extra delivery (`true`, the
    /// standard rule) or counts as a legal ball, same trade-off as
    /// `wide_is_extra_ball`. Independent of `free_hit_after_no_ball`: Test
    /// cricket, for instance, plays no-balls as extra balls with no free hit
    /// at all (free hits are a modern limited-overs addition).
    pub no_ball_is_extra_ball: bool,
    /// Whether the delivery after a no-ball is a free hit.
    pub free_hit_after_no_ball: bool,
}

/// How many balls back `CricketScore.recent_deliveries` keeps for the "this
/// over"/recent-balls row — enough to show a bit more than the current over,
/// nowhere near a whole innings.
pub const RECENT_DELIVERIES_LIMIT: usize = 18;

/// What's known about who's at the crease/bowling for the *next* delivery,
/// folded incrementally as events are recorded. A `None` field means the
/// scorer needs to pick someone before the next ball can be recorded —
/// either a fresh innings (nothing bowled yet), a wicket just fell (the
/// dismissed batter's slot is open), or an over just completed (a new
/// bowler is required; the same bowler can't bowl consecutive overs).
///
/// Mirrors `agon_ui/src/lib/cricketScore.ts`'s `NextBallContext` field-for-
/// field and step-for-step — kept in sync by hand. The frontend runs the
/// identical fold offline, against deliveries a device has recorded locally
/// but not yet synced, which is exactly the case this incremental (one
/// delivery at a time) shape is built for: apply one step to the last-known
/// context, don't replay history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct NextBallContext {
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub striker_player_id: Option<String>,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub non_striker_player_id: Option<String>,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub bowler_player_id: Option<String>,
    /// 0-based over index the next delivery belongs to.
    pub over: u32,
    /// 1-based ball number within that over.
    pub ball: u32,
    /// The bowler who just finished an over — excluded from the next-bowler
    /// picker. `None` unless a bowler pick is actually needed.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub previous_over_bowler_player_id: Option<String>,
    /// Runs conceded so far in the *current* over (resets to 0 at each over
    /// boundary) — what decides whether the over that just completed was a
    /// maiden, without needing to look back at the deliveries that made it
    /// up. Also just useful on its own for a live "this over: 4 runs" read.
    pub runs_conceded_this_over: u32,
}

impl NextBallContext {
    /// The state before any delivery has been recorded in an innings.
    pub fn opening() -> Self {
        NextBallContext {
            striker_player_id: None,
            non_striker_player_id: None,
            bowler_player_id: None,
            over: 0,
            ball: 1,
            previous_over_bowler_player_id: None,
            runs_conceded_this_over: 0,
        }
    }
}

/// A count of overs bowled/faced: whole overs plus balls into the current
/// (not yet complete) over — not a single float like `19.4`, which only
/// works by coincidence for a standard 6-ball over. A float can't safely
/// represent a ball count that doesn't fit in one decimal digit (a
/// hypothetical over of 10+ balls collides with itself: 10 balls and 1 ball
/// both read as `.10`/`.1`), and an exact count has no business being a
/// float in the first place.
#[derive(Debug, Clone, PartialEq, Copy, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct Overs {
    /// Completed overs.
    pub overs: u32,
    /// Balls into the current over (0..balls_per_over).
    pub balls: u32,
}

/// A single delivery (ball) in an innings. The atomic unit of in-app scoring.
/// Also the live-scoring "delivery" event payload verbatim (see
/// `CricketLiveEvent::Delivery`) — a live match's ball-by-ball log *is* a
/// sequence of these, folded incrementally instead of submitted whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketDelivery {
    /// Over number, 0-based.
    pub over: u32,
    /// Legal-ball number within the over (1-6). Extras may add deliveries that
    /// do not advance this count (wides, no-balls).
    pub ball: u32,
    pub bowler_player_id: String,
    /// Batter on strike for this delivery.
    pub striker_player_id: String,
    /// Batter at the non-striker's end.
    pub non_striker_player_id: String,
    /// Runs scored off the bat (excludes extras).
    pub runs_off_bat: u32,
    /// Extra (wide / no-ball / bye / leg-bye / penalty), if this was one.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub extra: Option<CricketDeliveryExtra>,
    /// Wicket that fell on this delivery, if any.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub wicket: Option<CricketDeliveryWicket>,
    /// When this actually happened, wall-clock — always overwritten by the
    /// server from the live event envelope's own `occurred_at`, ignoring
    /// whatever a client sends here. `None` for a manually logged result.
    /// Cricket orders deliveries by over/ball rather than a clock, so unlike
    /// `NetballGoalEvent::occurred_at`/`FootballGoalEvent::occurred_at` this
    /// doesn't fix an ordering bug — it's stored for consistency with the
    /// other sports and for any future pace-of-play-style stat, not read by
    /// anything today.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub occurred_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketDeliveryExtra {
    pub kind: CricketExtraKind,
    /// Extra runs awarded for this delivery.
    pub runs: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum CricketExtraKind {
    Wide,
    NoBall,
    Bye,
    LegBye,
    Penalty,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketDeliveryWicket {
    pub kind: CricketDismissalKind,
    /// The batter dismissed (usually the striker, but run-outs can be either).
    pub dismissed_player_id: String,
    /// Bowler credited (none for run outs / retired).
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub bowler_player_id: Option<String>,
    /// Fielder involved: catcher, stumper, run-out thrower.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub fielder_player_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketBattingEntry {
    pub player_id: String,
    pub runs: u32,
    pub balls_faced: u32,
    pub fours: u32,
    pub sixes: u32,
    /// How the batter was dismissed. None if not out.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub dismissal: Option<CricketDismissal>,
    /// Batting order position (1 = opener).
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub batting_position: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketDismissal {
    pub kind: CricketDismissalKind,
    /// Bowler credited with the wicket (none for run outs / retired).
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub bowler_player_id: Option<String>,
    /// Fielder involved: catcher, stumper, run-out thrower.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub fielder_player_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum CricketDismissalKind {
    Bowled,
    Caught,
    LegBeforeWicket,
    RunOut,
    Stumped,
    HitWicket,
    /// Left the field (injury/illness) and did not return. Counts as a
    /// wicket, unlike `RetiredHurt`. Recorded via a live `Retire` event with
    /// `retired_out: true`.
    RetiredOut,
    /// Left the field (injury/illness) but may return — the same
    /// `player_id` simply reappears on a later delivery. Does not count as a
    /// wicket. Recorded via a live `Retire` event with `retired_out: false`.
    RetiredHurt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketBowlingEntry {
    pub player_id: String,
    /// Overs bowled, e.g. 4 overs + 0 balls, or 3 overs + 2 balls.
    pub overs: Overs,
    pub maidens: u32,
    pub runs_conceded: u32,
    pub wickets: u32,
    pub wides: u32,
    pub no_balls: u32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketExtras {
    pub byes: u32,
    pub leg_byes: u32,
    pub wides: u32,
    pub no_balls: u32,
    pub penalty: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketFallOfWicket {
    /// Wicket number (1 = first wicket to fall).
    pub wicket: u32,
    /// Team score when this wicket fell.
    pub runs: u32,
    /// Batter dismissed.
    pub player_id: String,
    /// Overs completed when the wicket fell, if recorded.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub overs: Option<Overs>,
}

/// Cricket scoring rules encoded by `apply_delivery`:
/// - A delivery is *legal* (counts toward overs and balls faced) unless it is a
///   wide or no-ball.
/// - `runs_off_bat` is credited to the striker and the team total.
/// - Wides and no-balls are charged to the bowler; byes, leg-byes and penalties
///   are added to the team total but NOT charged to the bowler.
/// - A bowler is credited with a wicket only for bowled, caught, LBW, stumped,
///   or hit-wicket; run-outs and retirements are not.
/// - A maiden is an over in which the bowler concedes no runs (byes/leg-byes do
///   not count against the bowler, so they do not break a maiden).
fn dismissal_credited_to_bowler(kind: &CricketDismissalKind) -> bool {
    matches!(
        kind,
        CricketDismissalKind::Bowled
            | CricketDismissalKind::Caught
            | CricketDismissalKind::LegBeforeWicket
            | CricketDismissalKind::Stumped
            | CricketDismissalKind::HitWicket
    )
}

/// True if the delivery counts as a legal ball (advances the over). Wides and
/// no-balls are illegal (re-bowled as an extra delivery) under the standard
/// rules, but a match format can configure either one to just count as one of
/// the over's legal balls instead (see `CricketFormat::wide_is_extra_ball` /
/// `no_ball_is_extra_ball`).
fn is_legal_delivery(
    delivery: &CricketDelivery,
    wide_is_extra_ball: bool,
    no_ball_is_extra_ball: bool,
) -> bool {
    match delivery.extra.as_ref().map(|e| &e.kind) {
        Some(CricketExtraKind::Wide) => !wide_is_extra_ball,
        Some(CricketExtraKind::NoBall) => !no_ball_is_extra_ball,
        _ => true,
    }
}

/// Runs charged to the bowler for a delivery: runs off the bat plus wides and
/// no-balls. Byes, leg-byes and penalties are not the bowler's responsibility.
fn runs_charged_to_bowler(delivery: &CricketDelivery) -> u32 {
    let extra = delivery
        .extra
        .as_ref()
        .filter(|e| matches!(e.kind, CricketExtraKind::Wide | CricketExtraKind::NoBall))
        .map(|e| e.runs)
        .unwrap_or(0);
    delivery.runs_off_bat + extra
}

/// Converts a count of legal balls into whole overs + balls, e.g. 13 balls
/// -> 2 overs + 1 ball, given how many legal deliveries make an over (6 for
/// almost everything, 5 for The Hundred).
pub fn balls_to_overs(balls: u32, balls_per_over: u32) -> Overs {
    Overs {
        overs: balls / balls_per_over,
        balls: balls % balls_per_over,
    }
}

/// One innings' totals, plus optional per-player detail. The totals
/// (`runs`/`wickets`/`overs`/`declared`) are always present — enough for a
/// completed-match tile — while `batting`/`bowling`/`fall_of_wickets`/
/// `extras` are `None` for a result with no per-player detail to hand over
/// (a manually-entered result with no card, or one that doesn't include
/// fall-of-wickets) and populated for a live-scored (or backfilled) match.
/// Never includes ball-by-ball deliveries — that stays in the live event log
/// for a match that wants it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketScoreInnings {
    /// The batting side for this innings (references MatchSide.id).
    pub batting_side_id: String,
    /// The bowling/fielding side for this innings.
    pub bowling_side_id: String,
    /// Total runs scored in the innings.
    pub runs: u32,
    /// Wickets lost (0-10).
    pub wickets: u32,
    /// Overs bowled, e.g. 19 overs + 4 balls into the 20th.
    pub overs: Overs,
    /// Whether the innings was declared closed rather than bowled/timed out.
    pub declared: bool,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub batting: Option<Vec<CricketBattingEntry>>,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub bowling: Option<Vec<CricketBowlingEntry>>,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub fall_of_wickets: Option<Vec<CricketFallOfWicket>>,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub extras: Option<CricketExtras>,
}

impl CricketScoreInnings {
    /// The state before any delivery has been recorded in this innings —
    /// only ever constructed on a live-scoring path (`InningsStart`), so the
    /// optional card fields start populated (`Some`, empty) rather than
    /// `None`: there's a live innings behind this from the moment it exists,
    /// even before its first ball.
    pub fn opening(batting_side_id: String, bowling_side_id: String) -> Self {
        CricketScoreInnings {
            batting_side_id,
            bowling_side_id,
            runs: 0,
            wickets: 0,
            overs: Overs { overs: 0, balls: 0 },
            declared: false,
            batting: Some(Vec::new()),
            bowling: Some(Vec::new()),
            fall_of_wickets: Some(Vec::new()),
            extras: Some(CricketExtras::default()),
        }
    }
}

/// One entry per innings played, in the order they were played, plus the
/// live-scoring state: `recent_deliveries`/`next_ball_context`/
/// `awaiting_next_innings`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename = "CricketScoreFields"))]
pub struct CricketScore {
    pub innings: Vec<CricketScoreInnings>,
    /// The current/most recent innings' recent-ball window, for a "this
    /// over"/recent-balls read. `None` once there isn't a current innings
    /// (between innings, or the match is over) or for a result with no
    /// ball-by-ball detail behind it — there's nothing to show. Bounded
    /// (`RECENT_DELIVERIES_LIMIT`), not the whole innings — a finished
    /// match's complete ball-by-ball history reads the live event log
    /// directly (paginated — `GET /matches/:id/live/events`) instead of this
    /// field.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub recent_deliveries: Option<Vec<CricketDelivery>>,
    /// What's known about who's at the crease/bowling for the *next*
    /// delivery. `None` once there isn't a next delivery to give context for
    /// (between innings, match over, or no live detail at all).
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub next_ball_context: Option<NextBallContext>,
    /// True once the log's last innings has ended and no following one has
    /// started yet (i.e. between innings, or nothing's been recorded).
    /// `None` for a result with no live log behind it.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub awaiting_next_innings: Option<bool>,
}

/// Cricket live-scoring events, nested under the outer sport union
/// (`LiveEventInput::Cricket`), discriminated by `kind`. Corrections are
/// handled by directly deleting or amending the stored event (see
/// `DELETE`/`PATCH /matches/:id/live/events/:seq`), not a variant here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Union))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(one_of, discriminator_name = "kind"))]
#[serde(tag = "kind")]
pub enum CricketLiveEvent {
    /// One ball. Reuses `CricketDelivery` verbatim — a live innings'
    /// ball-by-ball log *is* that log, built up one delivery at a time
    /// instead of submitted whole at the end.
    Delivery(CricketDelivery),
    Retire(CricketRetireEvent),
    InningsStart(CricketInningsStartEvent),
    InningsEnd(CricketInningsEndEvent),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketRetireEvent {
    pub batter_player_id: String,
    /// True: counts as a wicket (fall-of-wickets, team tally) and the batter
    /// does not return. False: "retired hurt" — doesn't touch the wicket
    /// count, and the same `player_id` can simply reappear on a later
    /// delivery to resume batting (no separate "resume" event needed).
    pub retired_out: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketInningsStartEvent {
    pub batting_side_id: String,
    pub bowling_side_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum InningsEndReason {
    AllOut,
    OversComplete,
    Declared,
    TargetReached,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct CricketInningsEndEvent {
    pub reason: InningsEndReason,
}

fn batter<'a>(
    batting: &'a mut Vec<CricketBattingEntry>,
    player_id: &str,
) -> &'a mut CricketBattingEntry {
    if let Some(pos) = batting.iter().position(|b| b.player_id == player_id) {
        &mut batting[pos]
    } else {
        batting.push(CricketBattingEntry {
            player_id: player_id.to_string(),
            runs: 0,
            balls_faced: 0,
            fours: 0,
            sixes: 0,
            dismissal: None,
            batting_position: Some(batting.len() as u32 + 1),
        });
        batting.last_mut().unwrap()
    }
}

fn bowler<'a>(
    bowling: &'a mut Vec<CricketBowlingEntry>,
    player_id: &str,
) -> &'a mut CricketBowlingEntry {
    if let Some(pos) = bowling.iter().position(|b| b.player_id == player_id) {
        &mut bowling[pos]
    } else {
        bowling.push(CricketBowlingEntry {
            player_id: player_id.to_string(),
            overs: Overs { overs: 0, balls: 0 },
            maidens: 0,
            runs_conceded: 0,
            wickets: 0,
            wides: 0,
            no_balls: 0,
        });
        bowling.last_mut().unwrap()
    }
}

/// Folds one delivery into an innings already in progress — updates totals,
/// the batting/bowling cards, extras, and fall-of-wickets in place — and
/// returns the next-ball context that follows it. The whole incremental
/// step: called once per new delivery on the append path, and repeatedly
/// from `CricketCricketScoreInnings::opening`/`NextBallContext::opening` to
/// bootstrap or recover a `CricketScore` from the full event log (see
/// `Sport::from_events`) — one implementation either way, so the two
/// paths can't disagree. The card fields (`batting`/`bowling`/`extras`/
/// `fall_of_wickets`) are always `Some` by the time this runs — `opening()`
/// populates them empty rather than `None` — but every access still goes
/// through `get_or_insert_with` defensively, since the same fields are
/// `None` for a bare manually-entered result and it costs nothing here to
/// not assume otherwise.
///
/// Strike rotates on an odd number of the ball's rotating runs (off the bat,
/// or byes/leg-byes — wides/no-balls don't rotate strike) and always at the
/// end of an over — including when one slot is already vacant from a wicket
/// on that same ball (e.g. dismissed on the over's final ball): the swap
/// still applies to whichever slot the survivor occupies, so the vacancy
/// lands in the correct slot for the next ball rather than always defaulting
/// to "striker". A maiden is credited to whoever bowled the over that just
/// completed, using `runs_conceded_this_over` — tracked alongside the
/// context rather than recomputed by scanning deliveries.
fn apply_delivery(
    innings: &mut CricketScoreInnings,
    context: &NextBallContext,
    d: &CricketDelivery,
    balls_per_over: u32,
    wide_is_extra_ball: bool,
    no_ball_is_extra_ball: bool,
) -> NextBallContext {
    let legal = is_legal_delivery(d, wide_is_extra_ball, no_ball_is_extra_ball);
    let charged = runs_charged_to_bowler(d);
    let extra_runs = d.extra.as_ref().map(|e| e.runs).unwrap_or(0);

    innings.runs += d.runs_off_bat + extra_runs;
    if legal {
        let legal_balls = innings.overs.overs * balls_per_over + innings.overs.balls + 1;
        innings.overs = balls_to_overs(legal_balls, balls_per_over);
    }

    // Batting: striker is credited runs off the bat and faces legal balls
    // and no-balls (but not wides).
    {
        let b = batter(
            innings.batting.get_or_insert_with(Vec::new),
            &d.striker_player_id,
        );
        b.runs += d.runs_off_bat;
        let faced_ball = !matches!(
            d.extra.as_ref().map(|e| &e.kind),
            Some(CricketExtraKind::Wide)
        );
        if faced_ball {
            b.balls_faced += 1;
        }
        match d.runs_off_bat {
            4 => b.fours += 1,
            6 => b.sixes += 1,
            _ => {}
        }
    }

    // Bowling figures.
    {
        let bw = bowler(
            innings.bowling.get_or_insert_with(Vec::new),
            &d.bowler_player_id,
        );
        bw.runs_conceded += charged;
        if let Some(extra) = &d.extra {
            match extra.kind {
                CricketExtraKind::Wide => bw.wides += 1,
                CricketExtraKind::NoBall => bw.no_balls += 1,
                _ => {}
            }
        }
        if legal {
            let legal_balls = bw.overs.overs * balls_per_over + bw.overs.balls + 1;
            bw.overs = balls_to_overs(legal_balls, balls_per_over);
        }
    }

    // Extras breakdown.
    if let Some(extra) = &d.extra {
        let extras = innings.extras.get_or_insert_with(CricketExtras::default);
        match extra.kind {
            CricketExtraKind::Bye => extras.byes += extra.runs,
            CricketExtraKind::LegBye => extras.leg_byes += extra.runs,
            CricketExtraKind::Wide => extras.wides += extra.runs,
            CricketExtraKind::NoBall => extras.no_balls += extra.runs,
            CricketExtraKind::Penalty => extras.penalty += extra.runs,
        }
    }

    // Wicket.
    if let Some(wicket) = &d.wicket {
        innings.wickets += 1;
        innings
            .fall_of_wickets
            .get_or_insert_with(Vec::new)
            .push(CricketFallOfWicket {
                wicket: innings.wickets,
                runs: innings.runs,
                player_id: wicket.dismissed_player_id.clone(),
                overs: Some(innings.overs),
            });
        if dismissal_credited_to_bowler(&wicket.kind) {
            bowler(
                innings.bowling.get_or_insert_with(Vec::new),
                &d.bowler_player_id,
            )
            .wickets += 1;
        }
        let b = batter(
            innings.batting.get_or_insert_with(Vec::new),
            &wicket.dismissed_player_id,
        );
        b.dismissal = Some(CricketDismissal {
            kind: wicket.kind.clone(),
            bowler_player_id: wicket.bowler_player_id.clone(),
            fielder_player_id: wicket.fielder_player_id.clone(),
        });
    }

    // Next-ball context, folded from the previous one.
    let mut striker = Some(d.striker_player_id.clone());
    let mut non_striker = Some(d.non_striker_player_id.clone());
    let mut bowler_id = Some(d.bowler_player_id.clone());
    let mut previous_over_bowler: Option<String> = None;
    let mut legal_in_over = context.ball.saturating_sub(1);
    let mut over = context.over;
    let mut runs_conceded_this_over = context.runs_conceded_this_over + charged;

    if let Some(wicket) = &d.wicket {
        if striker.as_deref() == Some(wicket.dismissed_player_id.as_str()) {
            striker = None;
        } else if non_striker.as_deref() == Some(wicket.dismissed_player_id.as_str()) {
            non_striker = None;
        }
    }

    if legal {
        legal_in_over += 1;
        let rotating_runs = d.runs_off_bat
            + match d.extra.as_ref().map(|e| &e.kind) {
                Some(CricketExtraKind::Bye) | Some(CricketExtraKind::LegBye) => extra_runs,
                _ => 0,
            };
        if rotating_runs % 2 == 1 {
            std::mem::swap(&mut striker, &mut non_striker);
        }
        if legal_in_over == balls_per_over {
            std::mem::swap(&mut striker, &mut non_striker);
            if runs_conceded_this_over == 0
                && let Some(over_bowler_id) = &bowler_id
            {
                bowler(innings.bowling.get_or_insert_with(Vec::new), over_bowler_id).maidens += 1;
            }
            previous_over_bowler = bowler_id.take();
            over += 1;
            legal_in_over = 0;
            runs_conceded_this_over = 0;
        }
    }

    NextBallContext {
        striker_player_id: striker,
        non_striker_player_id: non_striker,
        bowler_player_id: bowler_id,
        over,
        ball: legal_in_over + 1,
        previous_over_bowler_player_id: previous_over_bowler,
        runs_conceded_this_over,
    }
}

/// A cricket match's configured over length and extra-ball rules — standard
/// rules (a 6-ball over, wides/no-balls re-bowled as extras) unless the match
/// configured something else (e.g. The Hundred's 5-ball over). The only
/// pieces of match format the DAO-agnostic scoring math actually needs, so
/// callers thread these three through as plain arguments rather than the
/// whole format.
pub fn format_args(format: Option<&CricketFormat>) -> (u32, bool, bool) {
    format.map_or((6, true, true), |f| {
        (
            f.balls_per_over,
            f.wide_is_extra_ball,
            f.no_ball_is_extra_ball,
        )
    })
}

/// Cricket's [`Sport`] implementation.
pub struct Cricket;

impl Sport for Cricket {
    type Score = CricketScore;
    type Format = CricketFormat;
    type LiveEvent = CricketLiveEvent;

    fn new_score(_side_ids: &[String]) -> CricketScore {
        CricketScore {
            innings: Vec::new(),
            recent_deliveries: None,
            next_ball_context: None,
            awaiting_next_innings: Some(true),
        }
    }

    /// Only `Delivery` reads `occurred_at` (see `CricketDelivery::occurred_at`).
    fn apply_event(
        score: &mut CricketScore,
        occurred_at: DateTime<Utc>,
        event: &CricketLiveEvent,
        format: Option<&CricketFormat>,
    ) {
        let (balls_per_over, wide_is_extra_ball, no_ball_is_extra_ball) = format_args(format);
        match event {
            CricketLiveEvent::InningsStart(start) => {
                score.innings.push(CricketScoreInnings::opening(
                    start.batting_side_id.clone(),
                    start.bowling_side_id.clone(),
                ));
                score.recent_deliveries = Some(Vec::new());
                score.next_ball_context = Some(NextBallContext::opening());
                score.awaiting_next_innings = Some(false);
            }
            CricketLiveEvent::Delivery(d) => {
                let Some(current) = score.innings.last_mut() else {
                    // A delivery with no open innings is malformed input —
                    // there's nothing to fold it into.
                    return;
                };
                let context = score
                    .next_ball_context
                    .clone()
                    .unwrap_or_else(NextBallContext::opening);
                let next_context = apply_delivery(
                    current,
                    &context,
                    d,
                    balls_per_over,
                    wide_is_extra_ball,
                    no_ball_is_extra_ball,
                );
                score.next_ball_context = Some(next_context);

                // Stamp with the envelope's own `occurred_at` before storing
                // — see `CricketDelivery::occurred_at`'s doc comment. Stats
                // are already folded above off the un-stamped `d`, so this
                // only affects what gets stored/returned.
                let mut d = d.clone();
                d.occurred_at = Some(occurred_at);
                let deliveries = score.recent_deliveries.get_or_insert_with(Vec::new);
                deliveries.push(d);
                if deliveries.len() > RECENT_DELIVERIES_LIMIT {
                    deliveries.remove(0);
                }
            }
            CricketLiveEvent::Retire(r) => {
                let Some(current) = score.innings.last_mut() else {
                    return;
                };
                let Some(entry) = current
                    .batting
                    .get_or_insert_with(Vec::new)
                    .iter_mut()
                    .find(|b| b.player_id == r.batter_player_id)
                else {
                    // Retired without ever facing a ball — no batting-card
                    // row exists yet to annotate. Rare enough not to
                    // synthesize one.
                    return;
                };
                if entry.dismissal.is_some() {
                    // A later real dismissal (from a delivery) always takes
                    // precedence over an earlier retirement note — and by
                    // the time we're processing events in order, that's
                    // already reflected here.
                    return;
                }
                entry.dismissal = Some(CricketDismissal {
                    kind: if r.retired_out {
                        CricketDismissalKind::RetiredOut
                    } else {
                        CricketDismissalKind::RetiredHurt
                    },
                    bowler_player_id: None,
                    fielder_player_id: None,
                });
                if r.retired_out {
                    current.wickets += 1;
                    current.fall_of_wickets.get_or_insert_with(Vec::new).push(
                        CricketFallOfWicket {
                            wicket: current.wickets,
                            runs: current.runs,
                            player_id: r.batter_player_id.clone(),
                            overs: Some(current.overs),
                        },
                    );
                }
                if let Some(ctx) = &mut score.next_ball_context {
                    if ctx.striker_player_id.as_deref() == Some(r.batter_player_id.as_str()) {
                        ctx.striker_player_id = None;
                    } else if ctx.non_striker_player_id.as_deref()
                        == Some(r.batter_player_id.as_str())
                    {
                        ctx.non_striker_player_id = None;
                    }
                }
            }
            CricketLiveEvent::InningsEnd(end) => {
                if let Some(current) = score.innings.last_mut() {
                    current.declared = matches!(end.reason, InningsEndReason::Declared);
                }
                score.recent_deliveries = None;
                score.next_ball_context = None;
                score.awaiting_next_innings = Some(true);
            }
        }
    }

    /// Compares summed match totals (two-innings formats add up both).
    fn overlap(a: &CricketLiveEvent, b: &CricketLiveEvent, apart: TimeDelta) -> Option<Overlap> {
        // A wide or no-ball is bowled again under the same number, so the
        // number alone doesn't settle it.
        let same_ball = apart <= TimeDelta::seconds(20);
        let near = apart <= TimeDelta::minutes(10);
        let same = match (a, b) {
            (CricketLiveEvent::Delivery(a), CricketLiveEvent::Delivery(b)) => {
                if !same_ball || (a.over, a.ball) != (b.over, b.ball) {
                    return None;
                }
                let kind = |d: &CricketDelivery| d.wicket.as_ref().map(|w| w.kind.clone());
                if (a.runs_off_bat, &a.extra, kind(a)) != (b.runs_off_bat, &b.extra, kind(b)) {
                    return Some(Overlap::Differs);
                }
                true
            }
            (CricketLiveEvent::Retire(a), CricketLiveEvent::Retire(b)) => {
                near && a.batter_player_id == b.batter_player_id
            }
            (CricketLiveEvent::InningsStart(a), CricketLiveEvent::InningsStart(b)) => {
                near && a.batting_side_id == b.batting_side_id
            }
            (CricketLiveEvent::InningsEnd(_), CricketLiveEvent::InningsEnd(_)) => near,
            _ => false,
        };
        same.then_some(Overlap::Same)
    }

    fn winner(score: &CricketScore, side_ids: &[String]) -> Option<String> {
        let mut totals: HashMap<&str, u32> = HashMap::new();
        for i in &score.innings {
            *totals.entry(i.batting_side_id.as_str()).or_insert(0) += i.runs;
        }
        two_side_winner(side_ids, |sid| *totals.get(sid).unwrap_or(&0) as i64)
    }
}
