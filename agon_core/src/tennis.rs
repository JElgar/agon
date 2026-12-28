//! Tennis: the score, event and format types, the point-by-point fold, and
//! the winner. Plain serde types with no backend dependency; `agon_service`
//! uses them directly as its API types (via the `openapi` feature) and the
//! browser gets generated TypeScript for them (via the `wasm` feature).
//!
//! A live match is a log of points. Games, sets, tiebreaks and the match
//! result are all derived by the fold, so a device that was offline just
//! replays its points.

use std::collections::HashMap;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::sport::{Overlap, QUICK_PLAY, Sport};

/// How a match is scored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "TennisFormat"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct TennisFormat {
    /// Sets a side must win to take the match: 2 for best of three, 3 for
    /// best of five.
    pub sets_to_win: u32,
    /// Games a side needs to win a set, by two clear games or via a tiebreak
    /// at `games_per_set` all. Normally 6.
    pub games_per_set: u32,
    /// No-ad scoring: at deuce the next point wins the game.
    pub no_ad: bool,
    /// Points to win a set-ending tiebreak. Normally 7.
    pub tiebreak_points: u32,
    /// Replace the deciding set with a single tiebreak to
    /// `match_tiebreak_points` (a "match tiebreak" or "super tiebreak").
    pub final_set_match_tiebreak: bool,
    /// Points to win a match tiebreak. Normally 10.
    pub match_tiebreak_points: u32,
}

impl Default for TennisFormat {
    fn default() -> Self {
        Self {
            sets_to_win: 2,
            games_per_set: 6,
            no_ad: false,
            tiebreak_points: 7,
            final_set_match_tiebreak: false,
            match_tiebreak_points: 10,
        }
    }
}

/// How a point ended, for stats. Optional: a bare point is just a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    feature = "openapi",
    derive(poem_openapi::Enum),
    oai(rename = "TennisPointKind", rename_all = "snake_case")
)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub enum TennisPointKind {
    Ace,
    DoubleFault,
    Winner,
    UnforcedError,
}

/// One point won.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "TennisPointEvent"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct TennisPointEvent {
    /// The side that won the point.
    pub side_id: String,
    /// The player who won or lost it, when the scorer says. Aces and winners
    /// are the winning player's, faults and errors the losing player's.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
    /// Named `point_kind`, not `kind`: the event union's own `kind`
    /// discriminator would otherwise share this key.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub point_kind: Option<TennisPointKind>,
}

/// A first serve that missed: the next serve is a second serve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "TennisFaultEvent"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct TennisFaultEvent {
    /// The side that is serving.
    pub side_id: String,
    /// The serving player, when the scorer says.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
}

/// Tennis live-scoring events, discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Union))]
#[cfg_attr(
    feature = "openapi",
    oai(rename = "TennisLiveEvent", one_of, discriminator_name = "kind")
)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[serde(tag = "kind")]
pub enum TennisLiveEvent {
    Point(TennisPointEvent),
    /// A first serve missed. A fault while already on a second serve is
    /// ignored: that is a double fault, recorded as a point to the receiver.
    Fault(TennisFaultEvent),
}

/// How often each kind of point went down to one player.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "TennisPlayerStats"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct TennisPlayerStats {
    pub aces: u32,
    pub double_faults: u32,
    pub winners: u32,
    pub unforced_errors: u32,
}

impl TennisPlayerStats {
    fn add(&mut self, kind: TennisPointKind) {
        *match kind {
            TennisPointKind::Ace => &mut self.aces,
            TennisPointKind::DoubleFault => &mut self.double_faults,
            TennisPointKind::Winner => &mut self.winners,
            TennisPointKind::UnforcedError => &mut self.unforced_errors,
        } += 1;
    }
}

/// A tennis match's score, derived from its points.
///
/// Every side's per-set vectors are index-aligned: the same index is the same
/// set. A set decided by a tiebreak counts the winner's extra game, so 7-6.
/// A match tiebreak in place of the deciding set is a set of its own whose
/// entries are the tiebreak points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "TennisScoreFields"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct TennisScore {
    /// Games per set per side, including the set in progress. Compatible with
    /// the generic sets score a result entered by hand uses.
    pub sets: HashMap<String, Vec<u32>>,
    /// Sets won so far, per side.
    pub sets_won: HashMap<String, u32>,
    /// Points in the game (or tiebreak) in progress, per side. Raw counts:
    /// 0, 1, 2, 3 are love, 15, 30, 40.
    pub game_points: HashMap<String, u32>,
    /// Whether the game in progress is a tiebreak.
    pub tiebreak: bool,
    /// Points won over the whole match, per side.
    pub points_won: HashMap<String, u32>,
    /// Counts per player, from the points that name both a player and how
    /// they ended.
    #[serde(default)]
    pub player_stats: HashMap<String, TennisPlayerStats>,
    /// Whether the next serve is a second serve: a fault has been recorded
    /// since the last point.
    #[serde(default)]
    pub second_serve: bool,
    /// The side serving the second serve, while `second_serve` is set.
    #[serde(default)]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub server_side_id: Option<String>,
    /// Set once a side has won the match.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub winner_side_id: Option<String>,
}

impl TennisScore {
    pub fn new() -> Self {
        Self {
            sets: HashMap::new(),
            sets_won: HashMap::new(),
            game_points: HashMap::new(),
            tiebreak: false,
            points_won: HashMap::new(),
            player_stats: HashMap::new(),
            second_serve: false,
            server_side_id: None,
            winner_side_id: None,
        }
    }
}

impl Default for TennisScore {
    fn default() -> Self {
        Self::new()
    }
}

/// The highest count among every side but `side`.
fn opponent_max(map: &HashMap<String, u32>, side: &str) -> u32 {
    map.iter()
        .filter(|(id, _)| id.as_str() != side)
        .map(|(_, n)| *n)
        .max()
        .unwrap_or(0)
}

fn count(map: &HashMap<String, u32>, side: &str) -> u32 {
    map.get(side).copied().unwrap_or(0)
}

/// Whether `side`, on `mine` points to `theirs`, has won a game or tiebreak
/// to `target` points (a normal game is to 4).
fn won_points(mine: u32, theirs: u32, target: u32, no_ad: bool) -> bool {
    if no_ad {
        mine >= target
    } else {
        mine >= target && mine >= theirs + 2
    }
}

/// Tennis's [`Sport`] implementation.
pub struct Tennis;

impl Sport for Tennis {
    type Score = TennisScore;
    type Format = TennisFormat;
    type LiveEvent = TennisLiveEvent;

    fn new_score(_side_ids: &[String]) -> TennisScore {
        TennisScore::new()
    }

    fn apply_event(
        score: &mut TennisScore,
        _occurred_at: DateTime<Utc>,
        event: &TennisLiveEvent,
        format: Option<&TennisFormat>,
    ) {
        if score.winner_side_id.is_some() {
            return;
        }
        let point = match event {
            TennisLiveEvent::Fault(fault) => {
                if !score.second_serve {
                    score.second_serve = true;
                    score.server_side_id = Some(fault.side_id.clone());
                }
                return;
            }
            TennisLiveEvent::Point(point) => point,
        };
        score.second_serve = false;
        score.server_side_id = None;
        let default = TennisFormat::default();
        let format = format.unwrap_or(&default);
        let side = point.side_id.as_str();

        if let (Some(player), Some(kind)) = (&point.player_id, point.point_kind) {
            score
                .player_stats
                .entry(player.clone())
                .or_default()
                .add(kind);
        }
        *score.points_won.entry(point.side_id.clone()).or_insert(0) += 1;
        score.sets.entry(point.side_id.clone()).or_default();

        // The set in progress follows the sets already won.
        let set = score.sets_won.values().sum::<u32>() as usize;
        for games in score.sets.values_mut() {
            games.resize(set + 1, 0);
        }

        let deciding_set = {
            let needed = format.sets_to_win.saturating_sub(1);
            format.final_set_match_tiebreak
                && needed > 0
                && score.sets_won.values().filter(|n| **n >= needed).count() >= 2
        };
        let in_tiebreak = deciding_set || score.tiebreak || {
            let mine = score.sets[side][set];
            let theirs = score
                .sets
                .iter()
                .filter(|(id, _)| id.as_str() != side)
                .map(|(_, g)| g[set])
                .max()
                .unwrap_or(0);
            mine == format.games_per_set && theirs == format.games_per_set
        };
        score.tiebreak = in_tiebreak;

        let mine = {
            let n = score.game_points.entry(point.side_id.clone()).or_insert(0);
            *n += 1;
            *n
        };
        let theirs = opponent_max(&score.game_points, side);

        let target = match (deciding_set, in_tiebreak) {
            (true, _) => format.match_tiebreak_points,
            (false, true) => format.tiebreak_points,
            (false, false) => 4,
        };
        let game_won = won_points(mine, theirs, target, format.no_ad && !in_tiebreak);
        if !game_won {
            return;
        }

        score.game_points.clear();
        score.tiebreak = false;

        if deciding_set {
            // The match tiebreak is the whole set: its points are the entries.
            for (id, games) in score.sets.iter_mut() {
                games[set] = if id == side { mine } else { theirs };
            }
            *score.sets_won.entry(point.side_id.clone()).or_insert(0) += 1;
            score.winner_side_id = Some(point.side_id.clone());
            return;
        }

        let games = {
            let g = &mut score.sets.get_mut(side).expect("side has a set")[set];
            *g += 1;
            *g
        };
        let their_games = score
            .sets
            .iter()
            .filter(|(id, _)| id.as_str() != side)
            .map(|(_, g)| g[set])
            .max()
            .unwrap_or(0);
        let set_won = games >= format.games_per_set
            && (games >= their_games + 2 || (in_tiebreak && games == format.games_per_set + 1));
        if !set_won {
            return;
        }

        let sets_won = {
            let n = score.sets_won.entry(point.side_id.clone()).or_insert(0);
            *n += 1;
            *n
        };
        // Otherwise the next set starts with the next point.
        if sets_won >= format.sets_to_win {
            score.winner_side_id = Some(point.side_id.clone());
        }
    }

    fn overlap(a: &TennisLiveEvent, b: &TennisLiveEvent, apart: TimeDelta) -> Option<Overlap> {
        if apart > QUICK_PLAY {
            return None;
        }
        match (a, b) {
            (TennisLiveEvent::Point(a), TennisLiveEvent::Point(b)) => {
                Some(if a.side_id == b.side_id {
                    Overlap::Same
                } else {
                    Overlap::Differs
                })
            }
            (TennisLiveEvent::Fault(_), TennisLiveEvent::Fault(_)) => Some(Overlap::Same),
            _ => None,
        }
    }

    fn winner(score: &TennisScore, side_ids: &[String]) -> Option<String> {
        if let Some(winner) = &score.winner_side_id {
            return Some(winner.clone());
        }
        let [a, b] = side_ids else { return None };
        let (a_sets, b_sets) = (count(&score.sets_won, a), count(&score.sets_won, b));
        match a_sets.cmp(&b_sets) {
            std::cmp::Ordering::Greater => Some(a.clone()),
            std::cmp::Ordering::Less => Some(b.clone()),
            std::cmp::Ordering::Equal => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn at() -> DateTime<Utc> {
        Utc.timestamp_opt(1_700_000_000, 0).unwrap()
    }

    fn point(side: &str) -> TennisLiveEvent {
        TennisLiveEvent::Point(TennisPointEvent {
            side_id: side.into(),
            player_id: None,
            point_kind: None,
        })
    }

    fn fault(side: &str) -> TennisLiveEvent {
        TennisLiveEvent::Fault(TennisFaultEvent {
            side_id: side.into(),
            player_id: None,
        })
    }

    #[test]
    fn a_fault_puts_the_next_serve_on_second_and_a_point_clears_it() {
        let f = TennisFormat::default();
        let s = Tennis::from_events(&[(at(), fault("a"))], Some(&f), &[]);
        assert!(s.second_serve);
        assert_eq!(s.server_side_id.as_deref(), Some("a"));
        assert!(s.points_won.is_empty());
        let s = Tennis::from_events(&[(at(), fault("a")), (at(), point("a"))], Some(&f), &[]);
        assert!(!s.second_serve);
        assert_eq!(s.server_side_id, None);
        assert_eq!(s.game_points["a"], 1);
    }

    #[test]
    fn a_second_fault_is_ignored() {
        let f = TennisFormat::default();
        let s = Tennis::from_events(&[(at(), fault("a")), (at(), fault("b"))], Some(&f), &[]);
        assert_eq!(s.server_side_id.as_deref(), Some("a"));
    }

    #[test]
    fn a_fault_after_the_match_is_decided_is_ignored() {
        let f = TennisFormat {
            sets_to_win: 1,
            games_per_set: 1,
            ..TennisFormat::default()
        };
        let mut ev: Vec<_> = rep("a", 8).iter().map(|s| (at(), point(s))).collect();
        ev.push((at(), fault("b")));
        let s = Tennis::from_events(&ev, Some(&f), &[]);
        assert!(s.winner_side_id.is_some());
        assert!(!s.second_serve);
    }

    fn play(format: &TennisFormat, points: &[&str]) -> TennisScore {
        let events: Vec<_> = points.iter().map(|s| (at(), point(s))).collect();
        Tennis::from_events(&events, Some(format), &[])
    }

    fn rep(side: &'static str, n: usize) -> Vec<&'static str> {
        vec![side; n]
    }

    /// `n` games to love for `side`.
    fn games(side: &'static str, n: usize) -> Vec<&'static str> {
        rep(side, 4 * n)
    }

    #[test]
    fn a_game_is_won_at_four_points_two_clear() {
        let f = TennisFormat::default();
        let s = play(&f, &["a", "a", "a", "b", "b", "b", "a"]);
        assert_eq!(s.sets["a"], vec![0]);
        assert_eq!(s.game_points["a"], 4);
        let s = play(&f, &["a", "a", "a", "b", "b", "b", "a", "a"]);
        assert_eq!(s.sets["a"], vec![1]);
        assert!(s.game_points.is_empty());
    }

    #[test]
    fn deuce_continues_until_two_clear() {
        let f = TennisFormat::default();
        let s = play(
            &f,
            &["a", "a", "a", "b", "b", "b", "a", "b", "a", "b", "b", "b"],
        );
        assert_eq!(s.sets["b"], vec![1]);
    }

    #[test]
    fn no_ad_decides_the_game_at_deuce() {
        let f = TennisFormat {
            no_ad: true,
            ..TennisFormat::default()
        };
        let s = play(&f, &["a", "a", "a", "b", "b", "b", "b"]);
        assert_eq!(s.sets["b"], vec![1]);
    }

    #[test]
    fn a_set_is_six_games_two_clear() {
        let f = TennisFormat::default();
        let mut pts = games("a", 5);
        pts.extend(games("b", 5));
        pts.extend(games("a", 1));
        let s = play(&f, &pts);
        // 6-5: not yet a set.
        assert_eq!(s.sets["a"], vec![6]);
        assert_eq!(s.sets_won.get("a"), None);
        pts.extend(games("a", 1));
        let s = play(&f, &pts);
        assert_eq!(s.sets["a"], vec![7]);
    }

    #[test]
    fn six_all_goes_to_a_tiebreak_won_seven_six() {
        let f = TennisFormat::default();
        let mut pts = Vec::new();
        for _ in 0..5 {
            pts.extend(games("a", 1));
            pts.extend(games("b", 1));
        }
        pts.extend(games("a", 1));
        pts.extend(games("b", 1));
        let s = play(&f, &pts);
        assert!(!s.tiebreak);
        assert_eq!(
            (s.sets["a"].clone(), s.sets["b"].clone()),
            (vec![6], vec![6])
        );
        // First point of the tiebreak flags it.
        pts.push("a");
        assert!(play(&f, &pts).tiebreak);
        pts.extend(rep("a", 6));
        let s = play(&f, &pts);
        assert_eq!(s.sets["a"], vec![7]);
        assert_eq!(s.sets["b"], vec![6]);
        assert_eq!(s.sets_won["a"], 1);
        assert!(!s.tiebreak);
    }

    #[test]
    fn a_tiebreak_needs_two_clear() {
        let f = TennisFormat::default();
        let mut pts = Vec::new();
        for _ in 0..6 {
            pts.extend(games("a", 1));
            pts.extend(games("b", 1));
        }
        for _ in 0..6 {
            pts.push("a");
            pts.push("b");
        }
        pts.extend(["a", "a"]);
        let s = play(&f, &pts);
        assert_eq!(s.sets["a"], vec![7]);
        pts.pop();
        assert_eq!(play(&f, &pts).sets["a"], vec![6]);
    }

    #[test]
    fn winning_the_required_sets_ends_the_match_and_ignores_later_points() {
        let f = TennisFormat::default();
        let mut pts = games("a", 6);
        pts.extend(games("a", 6));
        let s = play(&f, &pts);
        assert_eq!(s.winner_side_id.as_deref(), Some("a"));
        assert_eq!(s.sets["a"], vec![6, 6]);
        let before = s.clone();
        pts.push("b");
        let s = play(&f, &pts);
        assert_eq!(s, before);
        assert_eq!(
            Tennis::winner(&s, &["a".into(), "b".into()]).as_deref(),
            Some("a")
        );
    }

    #[test]
    fn a_new_set_starts_with_the_next_point() {
        let f = TennisFormat::default();
        let mut pts = games("a", 6);
        pts.push("b");
        let s = play(&f, &pts);
        assert_eq!(s.sets["a"], vec![6, 0]);
        assert_eq!(s.sets["b"], vec![0, 0]);
    }

    #[test]
    fn a_match_tiebreak_replaces_the_deciding_set() {
        let f = TennisFormat {
            final_set_match_tiebreak: true,
            ..TennisFormat::default()
        };
        let mut pts = games("a", 6);
        pts.extend(games("b", 6));
        // 1-1 in sets: the next point is the match tiebreak.
        pts.extend(rep("a", 9));
        pts.extend(rep("b", 9));
        let s = play(&f, &pts);
        assert!(s.tiebreak);
        assert!(s.winner_side_id.is_none());
        pts.extend(["a", "a"]);
        let s = play(&f, &pts);
        assert_eq!(s.winner_side_id.as_deref(), Some("a"));
        assert_eq!(s.sets["a"], vec![6, 0, 11]);
        assert_eq!(s.sets["b"], vec![0, 6, 9]);
    }

    #[test]
    fn a_point_kind_survives_beside_the_event_discriminator() {
        let event = TennisLiveEvent::Point(TennisPointEvent {
            side_id: "a".into(),
            player_id: Some("p1".into()),
            point_kind: Some(TennisPointKind::Ace),
        });
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["kind"], "Point");
        assert_eq!(json["point_kind"], "ace");
        assert_eq!(
            serde_json::from_value::<TennisLiveEvent>(json).unwrap(),
            event
        );
    }

    #[test]
    fn points_are_counted_per_side() {
        let f = TennisFormat::default();
        let s = play(&f, &["a", "b", "a"]);
        assert_eq!(s.points_won["a"], 2);
        assert_eq!(s.points_won["b"], 1);
    }

    #[test]
    fn point_kinds_are_counted_per_player() {
        let point = |side: &str, player: Option<&str>, kind| {
            let event = TennisLiveEvent::Point(TennisPointEvent {
                side_id: side.into(),
                player_id: player.map(Into::into),
                point_kind: kind,
            });
            (at(), event)
        };
        let s = Tennis::from_events(
            &[
                point("a", Some("p1"), Some(TennisPointKind::Ace)),
                point("b", Some("p1"), Some(TennisPointKind::DoubleFault)),
                point("a", Some("p1"), Some(TennisPointKind::Ace)),
                point("b", Some("p2"), Some(TennisPointKind::Winner)),
                // Neither says enough to count.
                point("a", Some("p3"), None),
                point("a", None, Some(TennisPointKind::Ace)),
            ],
            None,
            &[],
        );
        let p1 = TennisPlayerStats {
            aces: 2,
            double_faults: 1,
            ..Default::default()
        };
        let p2 = TennisPlayerStats {
            winners: 1,
            ..Default::default()
        };
        assert_eq!(
            s.player_stats,
            [("p1".into(), p1), ("p2".into(), p2)].into()
        );
    }

    #[test]
    fn incremental_and_full_fold_agree() {
        let f = TennisFormat::default();
        let pts = ["a", "b", "a", "a", "b", "b", "a", "b", "a", "a"];
        let events: Vec<_> = pts.iter().map(|s| (at(), point(s))).collect();
        let full = Tennis::from_events(&events, Some(&f), &[]);
        let mut inc = Tennis::new_score(&[]);
        for (t, e) in &events {
            Tennis::apply_event(&mut inc, *t, e, Some(&f));
        }
        assert_eq!(full, inc);
    }

    #[test]
    fn winner_falls_back_to_sets_when_unfinished() {
        let f = TennisFormat {
            sets_to_win: 3,
            ..TennisFormat::default()
        };
        let s = play(&f, &games("a", 6));
        assert!(s.winner_side_id.is_none());
        assert_eq!(
            Tennis::winner(&s, &["a".into(), "b".into()]).as_deref(),
            Some("a")
        );
    }
}
