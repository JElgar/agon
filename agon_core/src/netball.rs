//! Netball: the score, event and format types, the live-event fold, and the
//! winner. Plain serde types with no backend dependency; `agon_service` uses
//! them directly as its API types (via the `openapi` feature) and the browser
//! gets generated TypeScript for them (via the `wasm` feature).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::sport::{Sport, two_side_winner};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct NetballFormat {
    /// Quarters per match — normally 4; some social leagues play 2 longer
    /// halves instead, so this isn't hardcoded to 4.
    pub num_quarters: u32,
    /// Minutes per quarter, e.g. 15 for a standard game or 12 for Fast5.
    pub quarter_length_minutes: u32,
    /// Whether a goal from the two-point zone counts double (Fast5/Netball
    /// Superleague Power Play rules). `false` for standard scoring, where
    /// every goal is worth one regardless of where it's shot from.
    pub two_point_zone: bool,
    /// Whether an extra period is played (typically "first to score" /
    /// golden goal) if the match is level after full time.
    pub extra_time: bool,
}

/// GS/GA are the only positions that can legally shoot, but (same stance as
/// `CricketFormat`'s doc comment) that isn't enforced here — purely
/// descriptive, for stat display.
#[derive(Debug, Clone, PartialEq, Copy, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum NetballPosition {
    GoalShooter,
    GoalAttack,
    WingAttack,
    Centre,
    WingDefence,
    GoalDefence,
    GoalKeeper,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct NetballGoalEvent {
    /// The side this goal counts for.
    pub side_id: String,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub scorer_player_id: Option<String>,
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub scorer_position: Option<NetballPosition>,
    /// Fast5/Power-Play-style two-point zone. `false` for standard scoring,
    /// where every goal is worth one.
    pub two_points: bool,
    /// Free-text minutes-into-the-match, only ever set by a manually logged
    /// historical result (no live clock to timestamp against — see
    /// `agon_ui`'s `NetballScoreFields`). A live-scored goal leaves this
    /// unset; `occurred_at` is its source of truth instead.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub minute: Option<u32>,
    /// When this actually happened, wall-clock — always overwritten by the
    /// server from the live event envelope's own `occurred_at` for anything
    /// recorded through `/live/events` (see `Netball::apply_event`),
    /// ignoring whatever a client sends here. `None` for a manually logged
    /// historical result, same as `minute` above.
    ///
    /// This — not the quarter-relative `minute` — is what the events list
    /// sorts by: `minute` resets every quarter, so sorting on it alone
    /// scrambles a match's later quarters in with its earlier ones. Second
    /// precision (not just minutes) also means two goals recorded a few
    /// seconds apart no longer collide on the same displayed time.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    #[cfg_attr(feature = "wasm", tsify(type = "string"))]
    pub occurred_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, PartialEq, Copy, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum NetballFoulKind {
    Contact,
    Obstruction,
    Footwork,
    Offside,
    HeldBall,
    Other,
}

/// A non-scoring infringement — recorded for stats only, same role as
/// `FootballCardEvent`. Doesn't touch `score`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct NetballFoulEvent {
    /// The side penalised (the conceding side, not the side benefiting).
    pub side_id: String,
    /// The offending player, when tracked — a casual scorer may log fouls
    /// against the side only.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
    /// Named `foul_kind`, not `kind` — `NetballLiveEvent`'s own
    /// discriminator (`Goal`/`Foul`/`Period`) is itself called `kind`, and
    /// nesting a *second*, differently-typed `kind` field inside the `Foul`
    /// variant would collide with it once flattened onto the same JSON
    /// object (the two would fight over one wire key). `NetballGoalEvent`
    /// has no such field, so it doesn't need the same care.
    pub foul_kind: NetballFoulKind,
    /// Same convention as `NetballGoalEvent::minute` — manual entry only.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub minute: Option<u32>,
    /// Same convention as `NetballGoalEvent::occurred_at` — the source of
    /// truth for a live-scored foul's time and sort order.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    #[cfg_attr(feature = "wasm", tsify(type = "string"))]
    pub occurred_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// A netball match's quarters, plus an optional golden-goal-style decider if
/// still level after full time — same shape/role as `FootballPeriod`.
///
/// Each quarter after the first has its own explicit `*Start` marker rather
/// than the *End* marker before it doubling as the next quarter's start —
/// unlike football's, netball's breaks (and half-time) are a real interval
/// of unknown length, not a token gap, so the scorer has to tap "start" once
/// play actually resumes. `ExtraTimeStart` already worked this way (the
/// existing precedent this follows); `Start` itself doesn't need a separate
/// pre-match marker since there's no "break" before the match has begun.
#[derive(Debug, Clone, PartialEq, Copy, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Enum))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum NetballPeriod {
    /// First centre pass — the moment the match clock actually starts.
    Start,
    QuarterOneEnd,
    /// The 2nd quarter actually starting, after the break following
    /// `QuarterOneEnd` — see the enum's doc comment.
    QuarterTwoStart,
    /// = half time.
    QuarterTwoEnd,
    /// The 3rd quarter (2nd half) actually starting, after half-time.
    QuarterThreeStart,
    QuarterThreeEnd,
    /// The 4th quarter actually starting, after the break following
    /// `QuarterThreeEnd`.
    QuarterFourStart,
    FullTime,
    ExtraTimeStart,
    ExtraTimeEnd,
}

/// `ToString`/`FromStr` (via `Display`) mirroring the `#[oai(rename_all =
/// "snake_case")]` wire form above — needed so `NetballPeriod` can be used as
/// a `HashMap` key (`period_times`/`period_scores`), which poem-openapi
/// represents as a plain JSON object keyed by this string form. Same
/// convention as `FootballPeriod`.
impl std::fmt::Display for NetballPeriod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NetballPeriod::Start => "start",
            NetballPeriod::QuarterOneEnd => "quarter_one_end",
            NetballPeriod::QuarterTwoStart => "quarter_two_start",
            NetballPeriod::QuarterTwoEnd => "quarter_two_end",
            NetballPeriod::QuarterThreeStart => "quarter_three_start",
            NetballPeriod::QuarterThreeEnd => "quarter_three_end",
            NetballPeriod::QuarterFourStart => "quarter_four_start",
            NetballPeriod::FullTime => "full_time",
            NetballPeriod::ExtraTimeStart => "extra_time_start",
            NetballPeriod::ExtraTimeEnd => "extra_time_end",
        })
    }
}

impl std::str::FromStr for NetballPeriod {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "start" => Ok(NetballPeriod::Start),
            "quarter_one_end" => Ok(NetballPeriod::QuarterOneEnd),
            "quarter_two_start" => Ok(NetballPeriod::QuarterTwoStart),
            "quarter_two_end" => Ok(NetballPeriod::QuarterTwoEnd),
            "quarter_three_start" => Ok(NetballPeriod::QuarterThreeStart),
            "quarter_three_end" => Ok(NetballPeriod::QuarterThreeEnd),
            "quarter_four_start" => Ok(NetballPeriod::QuarterFourStart),
            "full_time" => Ok(NetballPeriod::FullTime),
            "extra_time_start" => Ok(NetballPeriod::ExtraTimeStart),
            "extra_time_end" => Ok(NetballPeriod::ExtraTimeEnd),
            other => Err(format!("unknown netball period: {other}")),
        }
    }
}

/// A netball match's result: the goal tally, plus optional richer detail.
/// See the module doc comment for how the two live-scoring methods
/// (event-by-event, quarter-only) both fold into this one shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(rename = "NetballScoreFields"))]
pub struct NetballScore {
    /// Goal tally, keyed by side id — exactly one entry per side, same
    /// "map, not a list" convention as `FootballScore.score`. In
    /// event-by-event mode this is folded from `goals`; in quarter-only mode
    /// it's just whatever the last `Period` marker said.
    pub score: HashMap<String, u32>,
    /// Every goal scored, if there's a goal-by-goal breakdown to hand over —
    /// `None` for a quarter-only-scored or manually-entered result, which
    /// has no such detail.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub goals: Option<Vec<NetballGoalEvent>>,
    /// Non-scoring infringements, for stat display — same role as
    /// `FootballScore.cards`. `None` for a quarter-only-scored or
    /// manually-entered result.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub fouls: Option<Vec<NetballFoulEvent>>,
    /// The most recent period marker seen, if any. `None` for a result with
    /// no live detail behind it.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub period: Option<NetballPeriod>,
    /// When each period marker was recorded, keyed by kind — same convention
    /// as `FootballScore.period_times`.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub period_times: Option<HashMap<NetballPeriod, chrono::DateTime<chrono::Utc>>>,
    /// The score *as of* each quarter-end marker — this is what lets a
    /// client render "Q1 12-9, Q2 22-18, ..." regardless of which
    /// live-scoring method produced it (see `NetballPeriodEvent::score`'s
    /// doc comment).
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub period_scores: Option<HashMap<NetballPeriod, HashMap<String, u32>>>,
}

/// Netball live-scoring events, nested under the outer sport union
/// (`LiveEventInput::Netball`), discriminated by `kind`. Corrections are
/// handled by directly deleting or amending the stored event (see
/// `DELETE`/`PATCH /matches/:id/live/events/:seq`), not a variant here.
///
/// The same three variants serve both of netball's live-scoring methods —
/// there's no separate vocabulary per method:
///
/// - **Event-by-event**: `Goal`/`Foul` as they happen, plus a `Period`
///   marker at each quarter's end for time-tracking. `NetballScore::score`
///   is folded from `Goal` events; the `Period` marker's own `score` should
///   just agree with that running total (see `NetballPeriodEvent::score`'s
///   doc comment for what happens if it doesn't).
/// - **Quarter-only**: no `Goal`/`Foul` events at all — just a `Period`
///   marker at each quarter's end, each one carrying the score directly.
///   `NetballScore::score` comes *only* from these markers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Union))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[cfg_attr(feature = "openapi", oai(one_of, discriminator_name = "kind"))]
#[serde(tag = "kind")]
pub enum NetballLiveEvent {
    Goal(NetballGoalEvent),
    Foul(NetballFoulEvent),
    Period(NetballPeriodEvent),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct NetballPeriodEvent {
    pub period: NetballPeriod,
    /// Cumulative score per side as of this marker — always present, not
    /// `Option`, unlike `FootballPeriodEvent` (which carries no score at
    /// all, since football's score is always derivable from `Goal` events
    /// alone). This is what lets both of netball's live-scoring methods
    /// share one event vocabulary: for event-by-event scoring this is a
    /// checkpoint that should already agree with the total folded from
    /// `Goal` events; for quarter-only scoring it's the *only* place the
    /// score ever comes from. Either way, `Netball::apply_event`
    /// simply overwrites `score` with this value — it doesn't need to know
    /// which method a given match is using.
    pub score: HashMap<String, u32>,
}

/// Netball's [`Sport`] implementation.
pub struct Netball;

impl Sport for Netball {
    type Score = NetballScore;
    type Format = NetballFormat;
    type LiveEvent = NetballLiveEvent;

    fn new_score(_side_ids: &[String]) -> NetballScore {
        NetballScore {
            score: HashMap::new(),
            goals: Some(Vec::new()),
            fouls: Some(Vec::new()),
            period: None,
            period_times: Some(HashMap::new()),
            period_scores: Some(HashMap::new()),
        }
    }

    fn apply_event(
        score: &mut NetballScore,
        occurred_at: DateTime<Utc>,
        event: &NetballLiveEvent,
        _format: Option<&NetballFormat>,
    ) {
        match event {
            NetballLiveEvent::Goal(g) => {
                *score.score.entry(g.side_id.clone()).or_insert(0) +=
                    if g.two_points { 2 } else { 1 };
                // Stamp with the envelope's own `occurred_at` — the
                // recording device's clock — regardless of whatever (if
                // anything) the client sent in the payload itself. This is
                // what makes `occurred_at`, not the quarter-relative
                // `minute`, the authoritative order for a live-scored goal
                // (see `NetballGoalEvent::occurred_at`'s doc comment).
                let mut g = g.clone();
                g.occurred_at = Some(occurred_at);
                score.goals.get_or_insert_with(Vec::new).push(g);
            }
            NetballLiveEvent::Foul(fo) => {
                let mut fo = fo.clone();
                fo.occurred_at = Some(occurred_at);
                score.fouls.get_or_insert_with(Vec::new).push(fo);
            }
            NetballLiveEvent::Period(p) => {
                score
                    .period_times
                    .get_or_insert_with(HashMap::new)
                    .insert(p.period, occurred_at);
                score
                    .period_scores
                    .get_or_insert_with(HashMap::new)
                    .insert(p.period, p.score.clone());
                // The one line that unifies both live-scoring methods — see
                // `NetballPeriodEvent::score`'s doc comment.
                score.score = p.score.clone();
                score.period = Some(p.period);
            }
        }
    }

    /// A period marker is left to a full fold: it replaces the score, so what
    /// was there before it is gone.
    fn revert_event(
        score: &mut NetballScore,
        event: &NetballLiveEvent,
        _previous: Option<&NetballLiveEvent>,
        _format: Option<&NetballFormat>,
        _side_ids: &[String],
    ) -> bool {
        match event {
            NetballLiveEvent::Goal(g) => {
                let points = if g.two_points { 2 } else { 1 };
                // A side the latest period marker listed stays listed on nil.
                let listed = score
                    .period
                    .and_then(|p| score.period_scores.as_ref()?.get(&p))
                    .is_some_and(|marker| marker.contains_key(&g.side_id));
                let Some(goals) = score.goals.as_mut().filter(|g| !g.is_empty()) else {
                    return false;
                };
                let Some(total) = score.score.get_mut(&g.side_id).filter(|n| **n >= points) else {
                    return false;
                };
                *total -= points;
                if *total == 0 && !listed {
                    score.score.remove(&g.side_id);
                }
                goals.pop();
                true
            }
            NetballLiveEvent::Foul(_) => score.fouls.as_mut().and_then(Vec::pop).is_some(),
            NetballLiveEvent::Period(_) => false,
        }
    }

    fn winner(score: &NetballScore, side_ids: &[String]) -> Option<String> {
        two_side_winner(side_ids, |sid| *score.score.get(sid).unwrap_or(&0) as i64)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::sport::test_support::{Rng, check_reverts};

    #[test]
    fn reverting_an_event_matches_folding_without_it() {
        let sides = ["a".to_string(), "b".to_string()];
        let periods = [
            NetballPeriod::QuarterOneEnd,
            NetballPeriod::QuarterTwoStart,
            NetballPeriod::QuarterTwoEnd,
        ];
        let (mut reverted, mut refused) = (0, 0);
        for seed in 0..300 {
            let mut rng = Rng::new(seed);
            let events: Vec<_> = (0..rng.below(60))
                .map(|i| {
                    let side_id = rng.pick(&sides).clone();
                    let event = match rng.below(10) {
                        // A marker may list either side, both or neither.
                        0 => NetballLiveEvent::Period(NetballPeriodEvent {
                            period: *rng.pick(&periods),
                            score: {
                                let mut score = HashMap::new();
                                for id in &sides {
                                    if rng.below(2) == 0 {
                                        score.insert(id.clone(), rng.below(3) as u32);
                                    }
                                }
                                score
                            },
                        }),
                        1 => NetballLiveEvent::Foul(NetballFoulEvent {
                            side_id,
                            player_id: None,
                            foul_kind: NetballFoulKind::Contact,
                            minute: None,
                            occurred_at: None,
                        }),
                        _ => NetballLiveEvent::Goal(NetballGoalEvent {
                            side_id,
                            scorer_player_id: None,
                            scorer_position: None,
                            two_points: rng.below(4) == 0,
                            minute: None,
                            occurred_at: None,
                        }),
                    };
                    (
                        Utc.timestamp_opt(1_700_000_000 + i as i64, 0).unwrap(),
                        event,
                    )
                })
                .collect();
            let (yes, no) = check_reverts::<Netball>(&events, None, &sides);
            reverted += yes;
            refused += no;
        }
        assert!(
            reverted > refused * 4,
            "{reverted} reverted, {refused} refused"
        );
    }
}
