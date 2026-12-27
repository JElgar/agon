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

    /// Whether the serve goes to the other side after `point`, which `score`
    /// already counts. Not asked once the match is decided.
    fn serve_changes(score: &RallyScore, point: &RallyPointEvent, format: &Self::Format) -> bool;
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

/// One rally won.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RallyPointEvent {
    /// The side that won the rally.
    pub side_id: String,
    /// The side that served it. The scorer says for a game's first rally, and
    /// the score's `server_side_id` has it for the rest.
    pub server_side_id: String,
    /// The player who won it, when the scorer says.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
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
    /// The side serving the next rally. Before a game's first rally it is
    /// only who the sport expects, for the scorer to confirm. Absent before
    /// the first point and once the match is decided.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub server_side_id: Option<String>,
    /// Set once a side has won the match.
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub winner_side_id: Option<String>,
}

impl RallyScore {
    /// Nil-nil in the first game between `side_ids`.
    pub fn new(side_ids: &[String]) -> Self {
        Self {
            games: side_ids.iter().map(|id| (id.clone(), vec![0])).collect(),
            ..Self::default()
        }
    }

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
    score.games.entry(side.to_string()).or_default();

    let index = score.games_finished();
    for points in score.games.values_mut() {
        points.resize(index + 1, 0);
    }
    let mut winner_points = 0;
    let mut loser_points = 0;
    for (id, points) in &mut score.games {
        if id == side {
            points[index] += 1;
            winner_points = points[index];
        } else {
            loser_points = points[index];
        }
    }

    if rules.game_won(winner_points, loser_points) {
        for points in score.games.values_mut() {
            points.push(0);
        }
        let games_won = score.games_won()[side];
        if rules.games_to_win.is_some_and(|target| games_won >= target) {
            for points in score.games.values_mut() {
                points.pop();
            }
            score.winner_side_id = Some(side.to_string());
            score.server_side_id = None;
            return;
        }
    }
    score.server_side_id = next_server::<S>(score, point, format);
}

/// The side expected to serve after `point`, which `score` already counts.
fn next_server<S: RallySport>(
    score: &RallyScore,
    point: &RallyPointEvent,
    format: &S::Format,
) -> Option<String> {
    let server = &point.server_side_id;
    if S::serve_changes(score, point, format) {
        score.games.keys().find(|id| *id != server).cloned()
    } else {
        Some(server.clone())
    }
}

/// Takes `point`, the last in the log, back off `score`. `previous` is the
/// point before it, which decides who is expected to serve again. See
/// [`Sport::revert_event`].
///
/// Refuses once the match is decided: points after that are ignored, so the
/// score doesn't say whether `point` was one of them or the one that won it.
pub fn revert_point<S: RallySport>(
    score: &mut RallyScore,
    point: &RallyPointEvent,
    previous: Option<&RallyPointEvent>,
    format: &S::Format,
    side_ids: &[String],
) -> bool {
    let Some(previous) = previous else {
        *score = RallyScore::new(side_ids);
        return true;
    };
    if score.winner_side_id.is_some() || !side_ids.contains(&point.side_id) {
        return false;
    }
    // A game at nil-nil was opened by `point` winning the one before.
    let won_a_game = score.games.values().all(|g| g.last() == Some(&0));
    let index = score
        .games_finished()
        .saturating_sub(usize::from(won_a_game));
    let has_the_point = score
        .games
        .get(&point.side_id)
        .and_then(|g| g.get(index))
        .is_some_and(|points| *points > 0);
    if !has_the_point {
        return false;
    }
    for (side, games) in &mut score.games {
        games.truncate(index + 1);
        if *side == point.side_id {
            games[index] -= 1;
        }
    }
    score.server_side_id = next_server::<S>(score, previous, format);
    true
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
    use crate::sport::test_support::{Rng, check_reverts};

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

        fn new_score(side_ids: &[String]) -> RallyScore {
            RallyScore::new(side_ids)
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

        fn serve_changes(_: &RallyScore, point: &RallyPointEvent, _: &RallyRules) -> bool {
            point.side_id != point.server_side_id
        }
    }

    fn sides() -> [String; 2] {
        ["a".into(), "b".into()]
    }

    fn play(rules: RallyRules, runs: &[(&str, usize)]) -> RallyScore {
        let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let mut score = TestSport::new_score(&sides());
        for (side, n) in runs {
            for _ in 0..*n {
                let point = RallyPointEvent {
                    side_id: side.to_string(),
                    server_side_id: "a".into(),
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
        let sides = sides();
        let s = play(RULES, &[("a", 11), ("b", 11), ("a", 11), ("b", 3)]);
        assert_eq!(s.winner_side_id.as_deref(), Some("a"));
        assert_eq!(s.games["b"], vec![0, 11, 0]);
        assert_eq!(s.games_won(), [("a".into(), 2), ("b".into(), 1)].into());
        assert_eq!(winner(&s, &sides).as_deref(), Some("a"));
    }

    #[test]
    fn a_match_stopped_early_goes_to_the_side_ahead_on_games() {
        let sides = sides();
        let s = play(RULES, &[("a", 11), ("b", 5)]);
        assert_eq!(s.winner_side_id, None);
        assert_eq!(winner(&s, &sides).as_deref(), Some("a"));
        assert_eq!(winner(&play(RULES, &[("a", 5)]), &sides), None);
    }

    #[test]
    fn without_a_games_target_play_goes_on_until_the_scorer_ends_it() {
        let sides = sides();
        let rules = RallyRules {
            games_to_win: None,
            ..RULES
        };
        let s = play(rules, &[("a", 44), ("b", 5)]);
        assert_eq!((s.games_won()["a"], &s.winner_side_id), (4, &None));
        assert_eq!(s.server_side_id.as_deref(), Some("b"));
        assert_eq!(winner(&s, &sides).as_deref(), Some("a"));
        let level = play(rules, &[("a", 11), ("b", 11), ("a", 9)]);
        assert_eq!(level.games_won(), [("a".into(), 1), ("b".into(), 1)].into());
        assert_eq!(winner(&level, &sides), None);
    }

    #[test]
    fn the_score_names_the_next_server_until_the_match_is_decided() {
        assert_eq!(play(RULES, &[]).server_side_id, None);
        let s = play(RULES, &[("a", 1), ("b", 1)]);
        assert_eq!(s.server_side_id.as_deref(), Some("b"));
        assert_eq!(play(RULES, &[("a", 22)]).server_side_id, None);
    }

    /// Every rally sport's reverts, against random matches. The scorer picks
    /// the server for a game's first point, and now and then names one the
    /// score didn't expect.
    #[test]
    fn reverting_a_point_matches_folding_without_it() {
        use crate::badminton::{Badminton, BadmintonFormat, BadmintonLiveEvent};
        use crate::squash::{Squash, SquashFormat, SquashLiveEvent};
        use crate::table_tennis::{TableTennis, TableTennisFormat, TableTennisLiveEvent};

        fn check<S: RallySport>(
            format: &S::Format,
            wrap: impl Fn(RallyPointEvent) -> S::LiveEvent,
        ) {
            let at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
            let sides = sides();
            let (mut reverted, mut refused) = (0, 0);
            for seed in 0..300 {
                let mut rng = Rng::new(seed);
                let mut score = S::new_score(&sides);
                let mut events = Vec::new();
                // A couple of points are still sent once a match is decided.
                let mut after_the_end = 2;
                for _ in 0..rng.below(120) {
                    if score.winner_side_id.is_some() {
                        if after_the_end == 0 {
                            break;
                        }
                        after_the_end -= 1;
                    }
                    let server_side_id = match score.server_side_id.clone() {
                        Some(server) if rng.below(10) > 0 => server,
                        _ => rng.pick(&sides).clone(),
                    };
                    let event = wrap(RallyPointEvent {
                        side_id: rng.pick(&sides).clone(),
                        server_side_id,
                        player_id: None,
                    });
                    S::apply_event(&mut score, at, &event, Some(format));
                    events.push((at, event));
                }
                let (yes, no) = check_reverts::<S>(&events, Some(format), &sides);
                reverted += yes;
                refused += no;
            }
            assert!(
                reverted > refused * 4,
                "{reverted} reverted, {refused} refused"
            );
        }

        for games_to_win in [Some(2), None] {
            check::<Badminton>(
                &BadmintonFormat {
                    games_to_win,
                    points_per_game: 5,
                    point_cap: 7,
                },
                BadmintonLiveEvent::Point,
            );
            check::<Squash>(
                &SquashFormat {
                    games_to_win,
                    points_per_game: 5,
                },
                SquashLiveEvent::Point,
            );
            check::<TableTennis>(
                &TableTennisFormat {
                    games_to_win,
                    points_per_game: 5,
                },
                TableTennisLiveEvent::Point,
            );
        }
    }

    #[test]
    fn a_new_score_has_both_sides_at_nil() {
        let s = play(RULES, &[]);
        assert_eq!(s.games, sides().map(|id| (id, vec![0])).into());
        assert_eq!(s.games_finished(), 0);
    }
}
