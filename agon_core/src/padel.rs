//! Padel: its format and event types. It is scored exactly as tennis is (see
//! [`crate::tennis`]), so the score and the fold are tennis's; only the usual
//! format differs.

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::sport::{Overlap, QUICK_PLAY, Sport, point_overlap};
use crate::tennis::{self, TennisFaultEvent, TennisFormat, TennisPointEvent, TennisScore};

/// How a match is scored. By default, best of three sets with a golden point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct PadelFormat {
    /// Sets a side must win to take the match: 2 for best of three.
    pub sets_to_win: u32,
    /// Games a side needs to win a set, by two clear games or via a tiebreak
    /// at `games_per_set` all. Normally 6.
    pub games_per_set: u32,
    /// Golden point: at deuce the next point wins the game.
    pub no_ad: bool,
    /// Points to win a set-ending tiebreak. Normally 7.
    pub tiebreak_points: u32,
    /// Replace the deciding set with a single tiebreak to
    /// `match_tiebreak_points` (a "match tiebreak" or "super tiebreak").
    pub final_set_match_tiebreak: bool,
    /// Points to win a match tiebreak. Normally 10.
    pub match_tiebreak_points: u32,
}

impl Default for PadelFormat {
    fn default() -> Self {
        Self {
            sets_to_win: 2,
            games_per_set: 6,
            no_ad: true,
            tiebreak_points: 7,
            final_set_match_tiebreak: false,
            match_tiebreak_points: 10,
        }
    }
}

impl From<&PadelFormat> for TennisFormat {
    fn from(f: &PadelFormat) -> Self {
        Self {
            sets_to_win: f.sets_to_win,
            games_per_set: f.games_per_set,
            no_ad: f.no_ad,
            tiebreak_points: f.tiebreak_points,
            final_set_match_tiebreak: f.final_set_match_tiebreak,
            match_tiebreak_points: f.match_tiebreak_points,
        }
    }
}

/// Padel live-scoring events, discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Union))]
#[cfg_attr(feature = "openapi", oai(one_of, discriminator_name = "kind"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[serde(tag = "kind")]
pub enum PadelLiveEvent {
    Point(TennisPointEvent),
    /// A first serve missed. A fault while already on a second serve is
    /// ignored: that is a double fault, recorded as a point to the receiver.
    Fault(TennisFaultEvent),
}

/// Padel's [`Sport`] implementation.
pub struct Padel;

impl Sport for Padel {
    type Score = TennisScore;
    type Format = PadelFormat;
    type LiveEvent = PadelLiveEvent;

    fn new_score(_side_ids: &[String]) -> TennisScore {
        TennisScore::new()
    }

    fn apply_event(
        score: &mut TennisScore,
        _occurred_at: DateTime<Utc>,
        event: &PadelLiveEvent,
        format: Option<&PadelFormat>,
    ) {
        match event {
            PadelLiveEvent::Fault(fault) => tennis::apply_fault(score, fault),
            PadelLiveEvent::Point(point) => {
                let format = format.cloned().unwrap_or_default();
                tennis::apply_point(score, point, &(&format).into());
            }
        }
    }

    fn overlap(a: &PadelLiveEvent, b: &PadelLiveEvent, apart: TimeDelta) -> Option<Overlap> {
        use PadelLiveEvent::{Fault, Point};
        match (a, b) {
            (Point(a), Point(b)) => point_overlap(&a.side_id, &b.side_id, apart),
            (Fault(_), Fault(_)) if apart <= QUICK_PLAY => Some(Overlap::Same),
            _ => None,
        }
    }

    fn winner(score: &TennisScore, side_ids: &[String]) -> Option<String> {
        tennis::winner(score, side_ids)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn play(format: Option<&PadelFormat>, points: &[&str]) -> TennisScore {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let events: Vec<_> = points
            .iter()
            .map(|side| {
                let point = TennisPointEvent {
                    side_id: side.to_string(),
                    player_id: None,
                    point_kind: None,
                };
                (at, PadelLiveEvent::Point(point))
            })
            .collect();
        Padel::from_events(&events, format, &[])
    }

    /// Three points each, then one more for "a".
    const DEUCE_THEN_A: [&str; 7] = ["a", "b", "a", "b", "a", "b", "a"];

    #[test]
    fn a_golden_point_decides_deuce_by_default() {
        let score = play(None, &DEUCE_THEN_A);
        assert_eq!(score.sets["a"], vec![1]);
        assert!(score.game_points.is_empty());
    }

    #[test]
    fn advantage_scoring_plays_on_from_deuce() {
        let format = PadelFormat {
            no_ad: false,
            ..PadelFormat::default()
        };
        let score = play(Some(&format), &DEUCE_THEN_A);
        assert_eq!(score.sets["a"], vec![0]);
        assert_eq!(score.game_points["a"], 4);
    }
}
