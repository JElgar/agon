//! Rally-point scoring, shared by the sports where every rally scores a
//! point, a game is a race to a target and a match is a race to a number of
//! games: badminton, squash and table tennis. Each sport's own module holds
//! its format and implements [`RallySport`]; the score, the events and the
//! fold live here.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::sport::Sport;

/// What a rally-scored sport decides for itself.
pub trait RallySport: Sport<Score = RallyScore> {
    /// The targets `format` sets.
    fn rules(format: &Self::Format) -> RallyRules;

    /// Who serves the rally after `point`, going by who served `point` and
    /// the state of its `game`. Not asked once the match is decided.
    fn next_serve(point: &RallyPointEvent, game: GameAfterPoint, format: &Self::Format) -> Serve;
}

/// The points and games a side needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RallyRules {
    /// Games a side must win to take the match. `None` when play goes on
    /// until the scorer ends it.
    pub games_to_win: Option<u32>,
    /// Points a side needs to win a game, two clear.
    pub points_per_game: u32,
    /// The score that wins a game without being two clear. `None` when play
    /// goes on until a side is two clear.
    pub point_cap: Option<u32>,
}

impl RallyRules {
    /// Whether a side on `mine` points to `theirs` has won the game.
    fn game_won(&self, mine: u32, theirs: u32) -> bool {
        (mine >= self.points_per_game && mine >= theirs + 2)
            || self.point_cap.is_some_and(|cap| mine >= cap)
    }
}

/// A game as a point leaves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameAfterPoint {
    /// Points of the side that won the rally.
    pub winner: u32,
    /// Points of the side that lost it.
    pub loser: u32,
    /// Whether the point won the game.
    pub over: bool,
}

/// One rally won.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RallyPointEvent {
    /// The side that won the rally.
    pub side_id: String,
    /// Who served it. The scorer says for a game's first rally, and the
    /// score's `next_serve` has it for the rest.
    pub serve: Serve,
    /// The player who won it, when the scorer says.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
}

/// A side serving to another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct Serve {
    /// The side serving.
    pub serving_side_id: String,
    /// The side receiving.
    pub receiving_side_id: String,
}

impl Serve {
    /// The same two sides with the serve the other way round.
    pub fn swapped(&self) -> Self {
        Self {
            serving_side_id: self.receiving_side_id.clone(),
            receiving_side_id: self.serving_side_id.clone(),
        }
    }

    /// The same two sides with `side_id` serving.
    pub fn by(&self, side_id: &str) -> Self {
        if self.serving_side_id == side_id {
            self.clone()
        } else {
            self.swapped()
        }
    }
}

/// A rally-scored match's score, derived from its events.
///
/// Every side's `games` list is index-aligned: the same index is the same
/// game. The last one is the game in progress, at nil-nil as soon as the one
/// before is won, until a side has won the match. So every game but the last
/// is finished, and all of them once there is a winner.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "RallyScoreFields"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RallyScore {
    /// Points per game, per side.
    pub games: HashMap<String, Vec<u32>>,
    /// Who serves the next rally. Before a game's first rally it is only who
    /// the sport expects, for the scorer to confirm. Absent before the first
    /// point and once the match is decided.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub next_serve: Option<Serve>,
    /// Set once a side has won the match.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub winner_side_id: Option<String>,
}

impl RallyScore {
    /// Games finished so far, which is also the index of the game in progress.
    pub fn games_finished(&self) -> usize {
        games_finished(&self.games, self.winner_side_id.is_some())
    }

    /// Games won so far, per side. A game nobody has won yet doesn't count.
    pub fn games_won(&self) -> HashMap<String, u32> {
        games_won(&self.games, self.winner_side_id.is_some())
    }
}

fn games_finished(games: &HashMap<String, Vec<u32>>, decided: bool) -> usize {
    let played = games.values().map(Vec::len).max().unwrap_or(0);
    if decided {
        played
    } else {
        played.saturating_sub(1)
    }
}

/// Games won per side, from a score's `games` and whether the match has been
/// won. See [`RallyScore::games_won`].
pub fn games_won(games: &HashMap<String, Vec<u32>>, decided: bool) -> HashMap<String, u32> {
    let mut won: HashMap<String, u32> = games.keys().map(|id| (id.clone(), 0)).collect();
    for game in 0..games_finished(games, decided) {
        let points = |side: &Vec<u32>| side.get(game).copied().unwrap_or(0);
        if let Some((side, _)) = games.iter().max_by_key(|(_, side)| points(side)) {
            *won.entry(side.clone()).or_default() += 1;
        }
    }
    won
}

/// Folds one point into `score`. Points after the match is decided are
/// ignored.
pub fn apply_point<S: RallySport>(
    score: &mut RallyScore,
    point: &RallyPointEvent,
    format: &S::Format,
) {
    if score.winner_side_id.is_some() {
        return;
    }
    let rules = S::rules(format);
    let side = point.side_id.as_str();
    let loser = point.serve.by(side).receiving_side_id;
    for id in [side, &loser] {
        score.games.entry(id.to_string()).or_default();
    }

    let index = score.games_finished();
    for points in score.games.values_mut() {
        points.resize(index + 1, 0);
    }
    if let Some(points) = score.games.get_mut(side) {
        points[index] += 1;
    }
    let [mine, theirs] = [side, &loser].map(|id| score.games[id][index]);
    let game = GameAfterPoint {
        winner: mine,
        loser: theirs,
        over: rules.game_won(mine, theirs),
    };

    if game.over {
        for points in score.games.values_mut() {
            points.push(0);
        }
        let games_won = score.games_won()[side];
        if rules.games_to_win.is_some_and(|target| games_won >= target) {
            for points in score.games.values_mut() {
                points.pop();
            }
            score.winner_side_id = Some(side.to_string());
            score.next_serve = None;
            return;
        }
    }
    score.next_serve = Some(S::next_serve(point, game, format));
}

/// The side that has won the match, or the one ahead on games when it ended
/// without a side reaching a target. Level on games is a draw, and a game
/// nobody has won doesn't count.
pub fn winner(score: &RallyScore, side_ids: &[String]) -> Option<String> {
    score.winner_side_id.clone().or_else(|| {
        let games_won = score.games_won();
        crate::sport::two_side_winner(side_ids, |id| {
            i64::from(games_won.get(id).copied().unwrap_or(0))
        })
    })
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeZone, Utc};

    use super::*;

    const RULES: RallyRules = RallyRules {
        games_to_win: Some(2),
        points_per_game: 11,
        point_cap: None,
    };

    /// A sport whose format is the rules themselves.
    struct TestSport;

    impl Sport for TestSport {
        type Score = RallyScore;
        type Format = RallyRules;
        type LiveEvent = RallyPointEvent;

        fn new_score() -> RallyScore {
            RallyScore::default()
        }

        fn apply_event(
            score: &mut RallyScore,
            _: DateTime<Utc>,
            point: &RallyPointEvent,
            format: Option<&RallyRules>,
        ) {
            apply_point::<Self>(score, point, format.unwrap_or(&RULES));
        }

        fn winner(score: &RallyScore, side_ids: &[String]) -> Option<String> {
            winner(score, side_ids)
        }
    }

    impl RallySport for TestSport {
        fn rules(format: &RallyRules) -> RallyRules {
            *format
        }

        fn next_serve(point: &RallyPointEvent, _: GameAfterPoint, _: &RallyRules) -> Serve {
            point.serve.by(&point.side_id)
        }
    }

    fn serve(serving: &str, receiving: &str) -> Serve {
        Serve {
            serving_side_id: serving.into(),
            receiving_side_id: receiving.into(),
        }
    }

    fn play(rules: RallyRules, runs: &[(&str, usize)]) -> RallyScore {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let mut score = RallyScore::default();
        for (side, n) in runs {
            for _ in 0..*n {
                let point = RallyPointEvent {
                    side_id: side.to_string(),
                    serve: serve("a", "b"),
                    player_id: None,
                };
                TestSport::apply_event(&mut score, at, &point, Some(&rules));
            }
        }
        score
    }

    #[test]
    fn a_game_needs_two_clear() {
        let s = play(RULES, &[("a", 10), ("b", 10), ("a", 1)]);
        assert_eq!(s.games_finished(), 0);
        let s = play(RULES, &[("a", 10), ("b", 10), ("a", 2)]);
        assert_eq!((&s.games["a"], &s.games["b"]), (&vec![12, 0], &vec![10, 0]));
        assert_eq!(s.games_won()["a"], 1);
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
        assert_eq!(s.games_finished(), 0);
        let s = play(rules, &[&level[..], &[("b", 1)]].concat());
        assert_eq!(s.games_won()["b"], 1);
    }

    #[test]
    fn winning_a_game_opens_the_next() {
        let s = play(RULES, &[("a", 11)]);
        assert_eq!(s.games["a"], vec![11, 0]);
        let s = play(RULES, &[("a", 11), ("b", 1)]);
        assert_eq!((&s.games["a"], &s.games["b"]), (&vec![11, 0], &vec![0, 1]));
    }

    #[test]
    fn the_match_ends_at_the_games_target_and_ignores_later_points() {
        let sides = ["a".to_string(), "b".to_string()];
        let s = play(RULES, &[("a", 11), ("b", 11), ("a", 11), ("b", 3)]);
        assert_eq!(s.winner_side_id.as_deref(), Some("a"));
        assert_eq!(s.games["b"], vec![0, 11, 0]);
        assert_eq!(s.games_won(), [("a".into(), 2), ("b".into(), 1)].into());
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
    fn without_a_games_target_play_goes_on_until_the_scorer_ends_it() {
        let sides = ["a".to_string(), "b".to_string()];
        let rules = RallyRules {
            games_to_win: None,
            ..RULES
        };
        let s = play(rules, &[("a", 44), ("b", 5)]);
        assert_eq!((s.games_won()["a"], &s.winner_side_id), (4, &None));
        assert_eq!(s.next_serve, Some(serve("b", "a")));
        assert_eq!(winner(&s, &sides).as_deref(), Some("a"));
        let level = play(rules, &[("a", 11), ("b", 11), ("a", 9)]);
        assert_eq!(level.games_won(), [("a".into(), 1), ("b".into(), 1)].into());
        assert_eq!(winner(&level, &sides), None);
    }

    #[test]
    fn the_sport_names_the_next_server_until_the_match_is_decided() {
        assert_eq!(play(RULES, &[]).next_serve, None);
        let s = play(RULES, &[("a", 1), ("b", 1)]);
        assert_eq!(s.next_serve, Some(serve("b", "a")));
        assert_eq!(play(RULES, &[("a", 22)]).next_serve, None);
    }

    #[test]
    fn the_first_point_puts_both_sides_on_the_score() {
        let s = play(RULES, &[("b", 1)]);
        assert_eq!(
            s.games,
            [("a".into(), vec![0]), ("b".into(), vec![1])].into()
        );
    }
}
