//! Rally-point scoring, shared by the sports where every rally scores a
//! point, a game is a race to a target and a match is a race to a number of
//! games: badminton, squash and table tennis. Each sport's own module holds
//! its format and names its [`RallyRules`]; the score, the point event and
//! the fold live here.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What the fold needs from a sport's format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RallyRules {
    /// Games a side must win to take the match.
    pub games_to_win: u32,
    /// Points a side needs to win a game, two clear.
    pub points_per_game: u32,
    /// The score that wins a game without being two clear. `None` when play
    /// goes on until a side is two clear.
    pub point_cap: Option<u32>,
    /// Whether the side that wins a rally serves the next one.
    pub rally_winner_serves: bool,
}

impl RallyRules {
    /// Whether a side on `mine` points to `theirs` has won the game.
    fn game_won(&self, mine: u32, theirs: u32) -> bool {
        (mine >= self.points_per_game && mine >= theirs + 2)
            || self.point_cap.is_some_and(|cap| mine >= cap)
    }
}

/// One rally won.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RallyPointEvent {
    /// The side that won the rally.
    pub side_id: String,
    /// The player who won it, when the scorer says.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
    /// When the point was recorded: always overwritten from the live event
    /// envelope.
    #[cfg_attr(feature = "wasm", tsify(type = "string"))]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub occurred_at: Option<DateTime<Utc>>,
}

/// A rally-scored match's score, derived from its points.
///
/// Every side's `games` list is index-aligned: the same index is the same
/// game, the last one being the game in progress until it is won.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "RallyScoreFields"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RallyScore {
    /// Points per game, per side.
    pub games: HashMap<String, Vec<u32>>,
    /// Games won so far, per side.
    pub games_won: HashMap<String, u32>,
    /// Every point recorded, in order.
    pub points: Vec<RallyPointEvent>,
    /// The side serving next, in a sport where winning a rally wins the
    /// serve. Absent before the first point and once the match is decided.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub server_side_id: Option<String>,
    /// Set once a side has won the match.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub winner_side_id: Option<String>,
}

/// Folds one point into `score`. Points after the match is decided are
/// ignored.
pub fn apply_point(
    score: &mut RallyScore,
    occurred_at: DateTime<Utc>,
    point: &RallyPointEvent,
    rules: RallyRules,
) {
    if score.winner_side_id.is_some() {
        return;
    }
    let side = point.side_id.as_str();
    score.points.push(RallyPointEvent {
        occurred_at: Some(occurred_at),
        ..point.clone()
    });
    score.games.entry(side.to_string()).or_default();

    // The game in progress follows the games already won, so the next game
    // starts with its first point.
    let game = score.games_won.values().sum::<u32>() as usize;
    for points in score.games.values_mut() {
        points.resize(game + 1, 0);
    }
    let mut mine = 0;
    let mut theirs = 0;
    for (id, points) in &mut score.games {
        if id == side {
            points[game] += 1;
            mine = points[game];
        } else {
            theirs = theirs.max(points[game]);
        }
    }

    score.server_side_id = rules.rally_winner_serves.then(|| side.to_string());
    if !rules.game_won(mine, theirs) {
        return;
    }
    let games_won = score.games_won.entry(side.to_string()).or_insert(0);
    *games_won += 1;
    if *games_won >= rules.games_to_win {
        score.winner_side_id = Some(side.to_string());
        score.server_side_id = None;
    }
}

/// The side that has won the match, or the one ahead on games when it was
/// stopped early.
pub fn winner(score: &RallyScore, side_ids: &[String]) -> Option<String> {
    score.winner_side_id.clone().or_else(|| {
        crate::sport::two_side_winner(side_ids, |id| {
            i64::from(score.games_won.get(id).copied().unwrap_or(0))
        })
    })
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    const RULES: RallyRules = RallyRules {
        games_to_win: 2,
        points_per_game: 11,
        point_cap: None,
        rally_winner_serves: true,
    };

    fn play(rules: RallyRules, runs: &[(&str, usize)]) -> RallyScore {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let mut score = RallyScore::default();
        for (side, n) in runs {
            for _ in 0..*n {
                let point = RallyPointEvent {
                    side_id: side.to_string(),
                    player_id: None,
                    occurred_at: None,
                };
                apply_point(&mut score, at, &point, rules);
            }
        }
        score
    }

    #[test]
    fn a_game_needs_two_clear() {
        let s = play(RULES, &[("a", 10), ("b", 10), ("a", 1)]);
        assert!(s.games_won.is_empty());
        let s = play(RULES, &[("a", 10), ("b", 10), ("a", 2)]);
        assert_eq!((&s.games["a"], &s.games["b"]), (&vec![12], &vec![10]));
        assert_eq!(s.games_won["a"], 1);
    }

    #[test]
    fn the_cap_ends_a_game_one_clear() {
        let rules = RallyRules {
            point_cap: Some(13),
            ..RULES
        };
        let level = [("a", 10), ("b", 11), ("a", 2), ("b", 1)];
        let s = play(rules, &level);
        assert_eq!((s.games["a"][0], s.games["b"][0]), (12, 12));
        assert!(s.games_won.is_empty());
        let s = play(rules, &[&level[..], &[("b", 1)]].concat());
        assert_eq!(s.games_won["b"], 1);
    }

    #[test]
    fn the_next_game_starts_with_its_first_point() {
        let s = play(RULES, &[("a", 11)]);
        assert_eq!(s.games["a"], vec![11]);
        let s = play(RULES, &[("a", 11), ("b", 1)]);
        assert_eq!((&s.games["a"], &s.games["b"]), (&vec![11, 0], &vec![0, 1]));
    }

    #[test]
    fn the_match_ends_at_the_games_target_and_ignores_later_points() {
        let sides = ["a".to_string(), "b".to_string()];
        let s = play(RULES, &[("a", 11), ("b", 11), ("a", 11), ("b", 3)]);
        assert_eq!(s.winner_side_id.as_deref(), Some("a"));
        assert_eq!(s.games["b"], vec![0, 11, 0]);
        assert_eq!(s.points.len(), 33);
        assert_eq!(winner(&s, &sides).as_deref(), Some("a"));
    }

    #[test]
    fn a_match_stopped_early_goes_to_the_side_ahead_on_games() {
        let sides = ["a".to_string(), "b".to_string()];
        let s = play(RULES, &[("a", 11), ("b", 5)]);
        assert_eq!(s.winner_side_id, None);
        assert_eq!(winner(&s, &sides).as_deref(), Some("a"));
        assert_eq!(winner(&play(RULES, &[("a", 5)]), &sides), None);
    }

    #[test]
    fn the_rally_winner_serves_only_where_the_sport_says_so() {
        let s = play(RULES, &[("a", 1), ("b", 1)]);
        assert_eq!(s.server_side_id.as_deref(), Some("b"));
        assert_eq!(play(RULES, &[("a", 22)]).server_side_id, None);
        let rules = RallyRules {
            rally_winner_serves: false,
            ..RULES
        };
        assert_eq!(play(rules, &[("a", 1)]).server_side_id, None);
    }
}
