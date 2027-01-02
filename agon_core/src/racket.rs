//! The scoring every racket sport shares: tennis, padel, badminton, squash
//! and table tennis. A game is a race to a number of points, and a match is a
//! race to a number of games, or of sets of games. Which of those, and every
//! number in them, is the match's [`RacketFormat`]; a sport's own module only
//! says what it usually is and how its serve moves. Plain serde types with no
//! backend dependency; `agon_service` uses them as its API types (via the
//! `openapi` feature) and the browser gets generated TypeScript for them (via
//! the `wasm` feature). They are also what gets stored.
//!
//! A live match is a log of points. Games, sets, tiebreaks and the match
//! result are all derived by the fold, so a device that was offline just
//! replays its points.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

use crate::sport::Sport;

/// What a racket sport decides for itself.
pub trait RacketSport {
    /// The format of a match that sets none.
    fn default_format() -> RacketFormat;

    /// Whether the serve goes to the other side after `point`, which `score`
    /// already counts, in a match without sets. `None` when the sport doesn't
    /// track the server from one point to the next. Not asked once the match
    /// is decided.
    fn serve_changes(
        _score: &RacketScore,
        _point: &RacketPointEvent,
        _server_side_id: &str,
        _format: &RacketFormat,
    ) -> Option<bool> {
        None
    }
}

/// How a match is scored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredRacketFormat")]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "RacketFormatFields"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RacketFormat {
    /// Points to win a game, two clear. 4 is a tennis game, which reads 15,
    /// 30, 40.
    pub points_per_game: u32,
    /// The score that wins a game without being two clear: the same as
    /// `points_per_game` for a golden point at deuce. Absent when play goes
    /// on until a side is two clear.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub point_cap: Option<u32>,
    /// Games to win the match, when it has no sets. Absent to play until the
    /// scorer ends it, won by whoever has more games.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub games_to_win: Option<u32>,
    /// Games a side needs to win a set, by two clear games or via a tiebreak
    /// at this many all. Absent for a match without sets.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub games_per_set: Option<u32>,
    /// Sets to win the match, when it has sets.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub sets_to_win: Option<u32>,
    /// Points to win a set-ending tiebreak.
    #[cfg_attr(feature = "openapi", oai(default = "default_tiebreak_points"))]
    pub tiebreak_points: u32,
    /// Replace the deciding set with a single tiebreak to
    /// `match_tiebreak_points` (a "match tiebreak" or "super tiebreak").
    #[cfg_attr(feature = "openapi", oai(default))]
    pub final_set_match_tiebreak: bool,
    /// Points to win a match tiebreak.
    #[cfg_attr(feature = "openapi", oai(default = "default_match_tiebreak_points"))]
    pub match_tiebreak_points: u32,
}

fn default_tiebreak_points() -> u32 {
    7
}

fn default_match_tiebreak_points() -> u32 {
    10
}

impl RacketFormat {
    /// Sets of tennis games: best of three, sets to 6, advantage at deuce.
    pub fn tennis() -> Self {
        Self {
            points_per_game: 4,
            point_cap: None,
            games_to_win: None,
            games_per_set: Some(6),
            sets_to_win: Some(2),
            tiebreak_points: default_tiebreak_points(),
            final_set_match_tiebreak: false,
            match_tiebreak_points: default_match_tiebreak_points(),
        }
    }

    /// Games to `points_per_game` with no sets.
    pub fn games(points_per_game: u32, games_to_win: Option<u32>) -> Self {
        Self {
            points_per_game,
            games_to_win,
            games_per_set: None,
            sets_to_win: None,
            ..Self::tennis()
        }
    }
}

/// A format as it may be stored: a tennis or padel match's can leave out the
/// points in a game and say `no_ad` for a golden point.
#[derive(Deserialize)]
struct StoredRacketFormat {
    points_per_game: Option<u32>,
    point_cap: Option<u32>,
    #[serde(default)]
    no_ad: bool,
    games_to_win: Option<u32>,
    games_per_set: Option<u32>,
    sets_to_win: Option<u32>,
    tiebreak_points: Option<u32>,
    #[serde(default)]
    final_set_match_tiebreak: bool,
    match_tiebreak_points: Option<u32>,
}

impl From<StoredRacketFormat> for RacketFormat {
    fn from(f: StoredRacketFormat) -> Self {
        let points_per_game = f.points_per_game.unwrap_or(4);
        Self {
            points_per_game,
            point_cap: f.point_cap.or(f.no_ad.then_some(points_per_game)),
            games_to_win: f.games_to_win,
            games_per_set: f.games_per_set,
            sets_to_win: f.sets_to_win,
            tiebreak_points: f.tiebreak_points.unwrap_or_else(default_tiebreak_points),
            final_set_match_tiebreak: f.final_set_match_tiebreak,
            match_tiebreak_points: f
                .match_tiebreak_points
                .unwrap_or_else(default_match_tiebreak_points),
        }
    }
}

/// How a point ended, for stats. Optional: a bare point is just a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    feature = "openapi",
    derive(poem_openapi::Enum),
    oai(rename = "RacketPointKind", rename_all = "snake_case")
)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub enum RacketPointKind {
    Ace,
    DoubleFault,
    Winner,
    UnforcedError,
}

/// One point won.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RacketPointEvent {
    /// The side that won the point.
    pub side_id: String,
    /// The side that served it, for a sport that tracks the server: the
    /// scorer says for a game's first point, and the score's
    /// `server_side_id` has it for the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub server_side_id: Option<String>,
    /// The player who won or lost it, when the scorer says. Aces and winners
    /// are the winning player's, faults and errors the losing player's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
    /// Named `point_kind`, not `kind`: the event union's own `kind`
    /// discriminator would otherwise share this key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub point_kind: Option<RacketPointKind>,
}

/// A first serve that missed: the next serve is a second serve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RacketFaultEvent {
    /// The side that is serving.
    pub side_id: String,
    /// The serving player, when the scorer says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub player_id: Option<String>,
}

/// Racket live-scoring events, discriminated by `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
#[serde(tag = "kind")]
pub enum RacketLiveEvent {
    #[serde(alias = "point")]
    Point(RacketPointEvent),
    /// A first serve missed. A fault while already on a second serve is
    /// ignored: that is a double fault, recorded as a point to the receiver.
    #[serde(alias = "fault")]
    Fault(RacketFaultEvent),
}

/// How often each kind of point went down to one player.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "RacketPlayerStats"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RacketPlayerStats {
    #[serde(default)]
    pub aces: u32,
    #[serde(default)]
    pub double_faults: u32,
    #[serde(default)]
    pub winners: u32,
    #[serde(default)]
    pub unforced_errors: u32,
}

impl RacketPlayerStats {
    fn add(&mut self, kind: RacketPointKind) {
        *self.count_mut(kind) += 1;
    }

    fn remove(&mut self, kind: RacketPointKind) {
        let count = self.count_mut(kind);
        *count = count.saturating_sub(1);
    }

    fn count_mut(&mut self, kind: RacketPointKind) -> &mut u32 {
        match kind {
            RacketPointKind::Ace => &mut self.aces,
            RacketPointKind::DoubleFault => &mut self.double_faults,
            RacketPointKind::Winner => &mut self.winners,
            RacketPointKind::UnforcedError => &mut self.unforced_errors,
        }
    }
}

/// A racket match's score, derived from its events.
///
/// Every side's per-game or per-set vectors are index-aligned: the same index
/// is the same game or set.
///
/// A match without sets fills `games` with each game's points. The last one
/// is the game in progress, at nil-nil as soon as the one before is won,
/// until a side has won the match.
///
/// A match with sets fills `sets` with each set's games, and `game_points`
/// with the game in progress. A set decided by a tiebreak counts the winner's
/// extra game, so 7-6. A match tiebreak in place of the deciding set is a set
/// of its own whose entries are the tiebreak points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(poem_openapi::Object))]
#[cfg_attr(feature = "openapi", oai(rename = "RacketScoreFields"))]
#[cfg_attr(feature = "wasm", derive(tsify_next::Tsify))]
#[cfg_attr(feature = "wasm", tsify(into_wasm_abi, from_wasm_abi))]
pub struct RacketScore {
    /// Points per game per side, in a match without sets.
    #[serde(default)]
    pub games: HashMap<String, Vec<u32>>,
    /// Games per set per side, including the set in progress, in a match with
    /// sets. Compatible with the generic sets score a result entered by hand
    /// uses.
    #[serde(default)]
    pub sets: HashMap<String, Vec<u32>>,
    /// Sets won so far, per side.
    #[serde(default)]
    pub sets_won: HashMap<String, u32>,
    /// Points in the game (or tiebreak) in progress of a match with sets, per
    /// side. Raw counts: in a tennis game 0, 1, 2, 3 are love, 15, 30, 40.
    #[serde(default)]
    pub game_points: HashMap<String, u32>,
    /// Whether the game in progress is a tiebreak.
    #[serde(default)]
    pub tiebreak: bool,
    /// Points won over the whole match, per side.
    #[serde(default)]
    pub points_won: HashMap<String, u32>,
    /// Counts per player, from the points that name both a player and how
    /// they ended. Some stored scores have the match's list of `points` here
    /// instead, which is counted up on read.
    #[serde(default, alias = "points", deserialize_with = "player_stats_or_points")]
    pub player_stats: HashMap<String, RacketPlayerStats>,
    /// Whether the next serve is a second serve: a fault has been recorded
    /// since the last point.
    #[serde(default)]
    pub second_serve: bool,
    /// The side serving next: in a sport that tracks it, before the next
    /// point, and otherwise only while `second_serve` is set. Before a game's
    /// first point it is only who the sport expects, for the scorer to
    /// confirm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub server_side_id: Option<String>,
    /// Set once a side has won the match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "wasm", tsify(optional))]
    pub winner_side_id: Option<String>,
}

fn player_stats_or_points<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<HashMap<String, RacketPlayerStats>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        PlayerStats(HashMap<String, RacketPlayerStats>),
        Points(Vec<RacketPointEvent>),
    }
    let points = match Stored::deserialize(deserializer)? {
        Stored::PlayerStats(stats) => return Ok(stats),
        Stored::Points(points) => points,
    };
    let mut out: HashMap<String, RacketPlayerStats> = HashMap::new();
    for point in points {
        if let (Some(player), Some(kind)) = (point.player_id, point.point_kind) {
            out.entry(player).or_default().add(kind);
        }
    }
    Ok(out)
}

impl RacketScore {
    /// Nil-nil between `side_ids`.
    pub fn new(side_ids: &[String]) -> Self {
        Self {
            games: side_ids.iter().map(|id| (id.clone(), vec![0])).collect(),
            ..Self::default()
        }
    }

    /// Whether this is the score of a match with sets.
    pub fn has_sets(&self) -> bool {
        !self.sets.is_empty()
    }

    /// Games finished so far in a match without sets, which is also the index
    /// of the game in progress.
    pub fn games_finished(&self) -> usize {
        games_finished(&self.games, self.winner_side_id.is_some())
    }

    /// Games won so far per side in a match without sets. A game nobody has
    /// won yet doesn't count.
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
/// won. See [`RacketScore::games_won`].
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

/// Whether a side on `mine` points to `theirs` has won a game or tiebreak to
/// `target` points, two clear, or by reaching `cap`.
fn won_points(mine: u32, theirs: u32, target: u32, cap: Option<u32>) -> bool {
    (mine >= target && mine >= theirs + 2) || cap.is_some_and(|cap| mine >= cap)
}

/// A first serve that missed.
fn apply_fault(score: &mut RacketScore, fault: &RacketFaultEvent) {
    if score.winner_side_id.is_some() || score.second_serve {
        return;
    }
    score.second_serve = true;
    score.server_side_id = Some(fault.side_id.clone());
}

/// One point won, and whatever game, set or match it completes. Points after
/// the match is decided are ignored.
fn apply_point<S: RacketSport>(
    score: &mut RacketScore,
    point: &RacketPointEvent,
    format: &RacketFormat,
) {
    if score.winner_side_id.is_some() {
        return;
    }
    score.second_serve = false;
    score.server_side_id = None;
    if let (Some(player), Some(kind)) = (&point.player_id, point.point_kind) {
        score
            .player_stats
            .entry(player.clone())
            .or_default()
            .add(kind);
    }
    *score.points_won.entry(point.side_id.clone()).or_insert(0) += 1;

    match format.games_per_set {
        Some(games_per_set) => apply_set_point(score, point, games_per_set, format),
        None => {
            apply_game_point(score, point, format);
            score.server_side_id = next_server::<S>(score, point, format);
        }
    }
}

/// The side expected to serve after `point`, which `score` already counts, in
/// a match without sets. `None` once the match is decided, or in a sport that
/// doesn't track the server.
fn next_server<S: RacketSport>(
    score: &RacketScore,
    point: &RacketPointEvent,
    format: &RacketFormat,
) -> Option<String> {
    let (None, Some(server)) = (&score.winner_side_id, &point.server_side_id) else {
        return None;
    };
    S::serve_changes(score, point, server, format).and_then(|changes| {
        if changes {
            score.games.keys().find(|id| *id != server).cloned()
        } else {
            Some(server.clone())
        }
    })
}

/// Takes `event`, the last in the log, back off the score of a match without
/// sets. See [`Sport::revert_event`].
///
/// Refuses a match with sets, where winning a game throws away its points,
/// and a match that is decided: events after that are ignored, so the score
/// doesn't say whether `event` was one of them.
fn revert<S: RacketSport>(
    score: &mut RacketScore,
    event: &RacketLiveEvent,
    previous: Option<&RacketLiveEvent>,
    format: &RacketFormat,
    side_ids: &[String],
) -> bool {
    let Some(previous) = previous else {
        *score = RacketScore::new(side_ids);
        return true;
    };
    if score.winner_side_id.is_some() || score.has_sets() || format.games_per_set.is_some() {
        return false;
    }
    match (event, previous) {
        // A second fault in a row changed nothing.
        (RacketLiveEvent::Fault(_), RacketLiveEvent::Fault(_)) => true,
        (RacketLiveEvent::Fault(_), RacketLiveEvent::Point(previous)) => {
            score.second_serve = false;
            score.server_side_id = next_server::<S>(score, previous, format);
            true
        }
        (RacketLiveEvent::Point(point), RacketLiveEvent::Point(previous)) => {
            if !side_ids.contains(&point.side_id) || !revert_game_point(score, point) {
                return false;
            }
            score.server_side_id = next_server::<S>(score, previous, format);
            true
        }
        // The fault before may itself have been ignored, so who was on a
        // second serve takes the events before it to tell.
        (RacketLiveEvent::Point(_), RacketLiveEvent::Fault(_)) => false,
    }
}

/// Takes `point` off the games and the counts. `false`, changing nothing, if
/// the score doesn't have it.
fn revert_game_point(score: &mut RacketScore, point: &RacketPointEvent) -> bool {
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
    if !has_the_point || count(&score.points_won, &point.side_id) == 0 {
        return false;
    }
    for (side, games) in &mut score.games {
        games.truncate(index + 1);
        if *side == point.side_id {
            games[index] -= 1;
        }
    }
    // The counts only list sides and players with something to count.
    if let Some(won) = score.points_won.get_mut(&point.side_id) {
        *won -= 1;
        if *won == 0 {
            score.points_won.remove(&point.side_id);
        }
    }
    if let (Some(player), Some(kind)) = (&point.player_id, point.point_kind)
        && let Some(stats) = score.player_stats.get_mut(player)
    {
        stats.remove(kind);
        if *stats == RacketPlayerStats::default() {
            score.player_stats.remove(player);
        }
    }
    true
}

/// A point in a match without sets, where the games are the match.
fn apply_game_point(score: &mut RacketScore, point: &RacketPointEvent, format: &RacketFormat) {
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

    if !won_points(
        winner_points,
        loser_points,
        format.points_per_game,
        format.point_cap,
    ) {
        return;
    }
    for points in score.games.values_mut() {
        points.push(0);
    }
    let games_won = score.games_won()[side];
    if format
        .games_to_win
        .is_some_and(|target| games_won >= target)
    {
        for points in score.games.values_mut() {
            points.pop();
        }
        score.winner_side_id = Some(side.to_string());
    }
}

/// A point in a match with sets.
fn apply_set_point(
    score: &mut RacketScore,
    point: &RacketPointEvent,
    games_per_set: u32,
    format: &RacketFormat,
) {
    let side = point.side_id.as_str();
    score.games.clear();
    score.sets.entry(point.side_id.clone()).or_default();

    // The set in progress follows the sets already won.
    let set = score.sets_won.values().sum::<u32>() as usize;
    for games in score.sets.values_mut() {
        games.resize(set + 1, 0);
    }

    let deciding_set = format.final_set_match_tiebreak
        && format.sets_to_win.is_some_and(|sets| {
            let needed = sets.saturating_sub(1);
            needed > 0 && score.sets_won.values().filter(|n| **n >= needed).count() >= 2
        });
    let in_tiebreak = deciding_set || score.tiebreak || {
        let mine = score.sets[side][set];
        let theirs = score
            .sets
            .iter()
            .filter(|(id, _)| id.as_str() != side)
            .map(|(_, g)| g[set])
            .max()
            .unwrap_or(0);
        mine == games_per_set && theirs == games_per_set
    };
    score.tiebreak = in_tiebreak;

    let mine = {
        let n = score.game_points.entry(point.side_id.clone()).or_insert(0);
        *n += 1;
        *n
    };
    let theirs = opponent_max(&score.game_points, side);

    let (target, cap) = match (deciding_set, in_tiebreak) {
        (true, _) => (format.match_tiebreak_points, None),
        (false, true) => (format.tiebreak_points, None),
        (false, false) => (format.points_per_game, format.point_cap),
    };
    let game_won = won_points(mine, theirs, target, cap);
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
    let set_won = games >= games_per_set
        && (games >= their_games + 2 || (in_tiebreak && games == games_per_set + 1));
    if !set_won {
        return;
    }

    let sets_won = {
        let n = score.sets_won.entry(point.side_id.clone()).or_insert(0);
        *n += 1;
        *n
    };
    // Otherwise the next set starts with the next point.
    if format.sets_to_win.is_some_and(|target| sets_won >= target) {
        score.winner_side_id = Some(point.side_id.clone());
    }
}

/// The side that has won the match, or the one ahead on sets (or on games,
/// without sets) when it ended without a side reaching a target. Level is a
/// draw, and a set or game nobody has won doesn't count.
pub fn winner(score: &RacketScore, side_ids: &[String]) -> Option<String> {
    score.winner_side_id.clone().or_else(|| {
        let won = if score.has_sets() {
            score.sets_won.clone()
        } else {
            score.games_won()
        };
        crate::sport::two_side_winner(side_ids, |id| i64::from(count(&won, id)))
    })
}

impl<S: RacketSport> Sport for S {
    type Score = RacketScore;
    type Format = RacketFormat;
    type LiveEvent = RacketLiveEvent;

    fn new_score(side_ids: &[String]) -> RacketScore {
        RacketScore::new(side_ids)
    }

    fn apply_event(
        score: &mut RacketScore,
        _occurred_at: DateTime<Utc>,
        event: &RacketLiveEvent,
        format: Option<&RacketFormat>,
    ) {
        match event {
            RacketLiveEvent::Fault(fault) => apply_fault(score, fault),
            RacketLiveEvent::Point(point) => {
                let format = format.cloned().unwrap_or_else(S::default_format);
                apply_point::<S>(score, point, &format);
            }
        }
    }

    fn revert_event(
        score: &mut RacketScore,
        event: &RacketLiveEvent,
        previous: Option<&RacketLiveEvent>,
        format: Option<&RacketFormat>,
        side_ids: &[String],
    ) -> bool {
        let format = format.cloned().unwrap_or_else(S::default_format);
        revert::<S>(score, event, previous, &format, side_ids)
    }

    fn winner(score: &RacketScore, side_ids: &[String]) -> Option<String> {
        winner(score, side_ids)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::badminton::Badminton;
    use crate::padel::Padel;
    use crate::sport::test_support::{Rng, check_reverts};
    use crate::squash::Squash;
    use crate::table_tennis::TableTennis;
    use crate::tennis::Tennis;

    fn at() -> DateTime<Utc> {
        Utc.timestamp_opt(1_700_000_000, 0).unwrap()
    }

    fn point(side: &str) -> RacketLiveEvent {
        RacketLiveEvent::Point(RacketPointEvent {
            side_id: side.into(),
            server_side_id: None,
            player_id: None,
            point_kind: None,
        })
    }

    fn fault(side: &str) -> RacketLiveEvent {
        RacketLiveEvent::Fault(RacketFaultEvent {
            side_id: side.into(),
            player_id: None,
        })
    }

    /// Random matches of one sport, reverting every event. The scorer picks
    /// the server for a game's first point, and now and then names one the
    /// score didn't expect. Returns how many events were reverted and how
    /// many were left to a full fold.
    fn play_and_revert<S: RacketSport>(format: &RacketFormat) -> (usize, usize) {
        let sides = ["a".to_string(), "b".to_string()];
        let players = ["p".to_string(), "q".to_string()];
        let kinds = [
            RacketPointKind::Ace,
            RacketPointKind::Winner,
            RacketPointKind::UnforcedError,
        ];
        let (mut reverted, mut refused) = (0, 0);
        for seed in 0..300 {
            let mut rng = Rng::new(seed);
            let mut score = S::new_score(&sides);
            let mut events = Vec::new();
            // A couple of events are still sent once a match is decided.
            let mut after_the_end = 2;
            for _ in 0..rng.below(120) {
                if score.winner_side_id.is_some() {
                    if after_the_end == 0 {
                        break;
                    }
                    after_the_end -= 1;
                }
                let event = if rng.below(10) == 0 {
                    RacketLiveEvent::Fault(RacketFaultEvent {
                        side_id: rng.pick(&sides).clone(),
                        player_id: None,
                    })
                } else {
                    let server_side_id = match score.server_side_id.clone() {
                        Some(server) if rng.below(10) > 0 => server,
                        _ => rng.pick(&sides).clone(),
                    };
                    RacketLiveEvent::Point(RacketPointEvent {
                        side_id: rng.pick(&sides).clone(),
                        server_side_id: Some(server_side_id),
                        player_id: (rng.below(2) == 0).then(|| rng.pick(&players).clone()),
                        point_kind: (rng.below(2) == 0).then(|| *rng.pick(&kinds)),
                    })
                };
                S::apply_event(&mut score, at(), &event, Some(format));
                events.push((at(), event));
            }
            let (yes, no) = check_reverts::<S>(&events, Some(format), &sides);
            reverted += yes;
            refused += no;
        }
        (reverted, refused)
    }

    #[test]
    fn reverting_an_event_matches_folding_without_it() {
        fn check<S: RacketSport>() {
            for games_to_win in [Some(2), None] {
                let format = RacketFormat {
                    points_per_game: 5,
                    point_cap: S::default_format().point_cap.map(|_| 7),
                    games_to_win,
                    games_per_set: None,
                    sets_to_win: None,
                    ..S::default_format()
                };
                let (reverted, refused) = play_and_revert::<S>(&format);
                assert!(
                    reverted > refused * 3,
                    "{reverted} reverted, {refused} refused"
                );
            }
        }
        check::<Badminton>();
        check::<Squash>();
        check::<TableTennis>();
        check::<Tennis>();
        check::<Padel>();
    }

    #[test]
    fn a_match_with_sets_is_left_to_a_full_fold() {
        // Only a log's first event is reverted, to the new score.
        let (reverted, refused) = play_and_revert::<Tennis>(&RacketFormat::tennis());
        assert!(
            refused > reverted * 10,
            "{reverted} reverted, {refused} refused"
        );
    }

    #[test]
    fn a_fault_puts_the_next_serve_on_second_and_a_point_clears_it() {
        let f = RacketFormat::tennis();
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
        let f = RacketFormat::tennis();
        let s = Tennis::from_events(&[(at(), fault("a")), (at(), fault("b"))], Some(&f), &[]);
        assert_eq!(s.server_side_id.as_deref(), Some("a"));
    }

    #[test]
    fn a_fault_after_the_match_is_decided_is_ignored() {
        let f = RacketFormat {
            sets_to_win: Some(1),
            games_per_set: Some(1),
            ..RacketFormat::tennis()
        };
        let mut ev: Vec<_> = rep("a", 8).iter().map(|s| (at(), point(s))).collect();
        ev.push((at(), fault("b")));
        let s = Tennis::from_events(&ev, Some(&f), &[]);
        assert!(s.winner_side_id.is_some());
        assert!(!s.second_serve);
    }

    fn play(format: &RacketFormat, points: &[&str]) -> RacketScore {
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
        let f = RacketFormat::tennis();
        let s = play(&f, &["a", "a", "a", "b", "b", "b", "a"]);
        assert_eq!(s.sets["a"], vec![0]);
        assert_eq!(s.game_points["a"], 4);
        let s = play(&f, &["a", "a", "a", "b", "b", "b", "a", "a"]);
        assert_eq!(s.sets["a"], vec![1]);
        assert!(s.game_points.is_empty());
    }

    #[test]
    fn deuce_continues_until_two_clear() {
        let f = RacketFormat::tennis();
        let s = play(
            &f,
            &["a", "a", "a", "b", "b", "b", "a", "b", "a", "b", "b", "b"],
        );
        assert_eq!(s.sets["b"], vec![1]);
    }

    #[test]
    fn no_ad_decides_the_game_at_deuce() {
        let f = RacketFormat {
            point_cap: Some(4),
            ..RacketFormat::tennis()
        };
        let s = play(&f, &["a", "a", "a", "b", "b", "b", "b"]);
        assert_eq!(s.sets["b"], vec![1]);
    }

    #[test]
    fn a_set_is_six_games_two_clear() {
        let f = RacketFormat::tennis();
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
        let f = RacketFormat::tennis();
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
        let f = RacketFormat::tennis();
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
        let f = RacketFormat::tennis();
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
        let f = RacketFormat::tennis();
        let mut pts = games("a", 6);
        pts.push("b");
        let s = play(&f, &pts);
        assert_eq!(s.sets["a"], vec![6, 0]);
        assert_eq!(s.sets["b"], vec![0, 0]);
    }

    #[test]
    fn a_match_tiebreak_replaces_the_deciding_set() {
        let f = RacketFormat {
            final_set_match_tiebreak: true,
            ..RacketFormat::tennis()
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
        let event = RacketLiveEvent::Point(RacketPointEvent {
            side_id: "a".into(),
            server_side_id: None,
            player_id: Some("p1".into()),
            point_kind: Some(RacketPointKind::Ace),
        });
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["kind"], "Point");
        assert_eq!(json["point_kind"], "ace");
        assert_eq!(
            serde_json::from_value::<RacketLiveEvent>(json).unwrap(),
            event
        );
    }

    #[test]
    fn points_are_counted_per_side() {
        let f = RacketFormat::tennis();
        let s = play(&f, &["a", "b", "a"]);
        assert_eq!(s.points_won["a"], 2);
        assert_eq!(s.points_won["b"], 1);
    }

    #[test]
    fn point_kinds_are_counted_per_player() {
        let point = |side: &str, player: Option<&str>, kind| {
            let event = RacketLiveEvent::Point(RacketPointEvent {
                side_id: side.into(),
                server_side_id: None,
                player_id: player.map(Into::into),
                point_kind: kind,
            });
            (at(), event)
        };
        let s = Tennis::from_events(
            &[
                point("a", Some("p1"), Some(RacketPointKind::Ace)),
                point("b", Some("p1"), Some(RacketPointKind::DoubleFault)),
                point("a", Some("p1"), Some(RacketPointKind::Ace)),
                point("b", Some("p2"), Some(RacketPointKind::Winner)),
                // Neither says enough to count.
                point("a", Some("p3"), None),
                point("a", None, Some(RacketPointKind::Ace)),
            ],
            None,
            &[],
        );
        let p1 = RacketPlayerStats {
            aces: 2,
            double_faults: 1,
            ..Default::default()
        };
        let p2 = RacketPlayerStats {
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
        let f = RacketFormat::tennis();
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
        let f = RacketFormat {
            sets_to_win: Some(3),
            ..RacketFormat::tennis()
        };
        let s = play(&f, &games("a", 6));
        assert!(s.winner_side_id.is_none());
        assert_eq!(
            Tennis::winner(&s, &["a".into(), "b".into()]).as_deref(),
            Some("a")
        );
    }

    /// Three points each, then one more for "a".
    const DEUCE_THEN_A: [&str; 7] = ["a", "b", "a", "b", "a", "b", "a"];

    #[test]
    fn padel_decides_deuce_with_a_golden_point_by_default() {
        let events: Vec<_> = DEUCE_THEN_A.iter().map(|s| (at(), point(s))).collect();
        let score = Padel::from_events(&events, None, &[]);
        assert_eq!(score.sets["a"], vec![1]);
        assert!(score.game_points.is_empty());
    }

    #[test]
    fn a_star_point_caps_deuce_after_two_advantages() {
        let format = RacketFormat {
            point_cap: Some(6),
            ..RacketFormat::tennis()
        };
        let mut points = ["a", "b"].repeat(5);
        assert_eq!(play(&format, &points).game_points["a"], 5);
        points.push("a");
        assert_eq!(play(&format, &points).sets["a"], vec![1]);
    }

    #[test]
    fn a_match_can_be_a_single_game_to_seven() {
        let format = RacketFormat::games(7, Some(1));
        let events: Vec<_> = ["a", "b"]
            .repeat(6)
            .iter()
            .map(|s| (at(), point(s)))
            .collect();
        let sides = ["a".to_string(), "b".to_string()];
        let mut score = Padel::from_events(&events, Some(&format), &sides);
        assert_eq!((&score.games["a"], &score.games["b"]), (&vec![6], &vec![6]));
        for _ in 0..2 {
            assert_eq!(score.winner_side_id, None);
            Padel::apply_event(&mut score, at(), &point("a"), Some(&format));
        }
        assert_eq!(score.games["a"], vec![8]);
        assert_eq!(score.winner_side_id.as_deref(), Some("a"));
    }

    #[test]
    fn stored_tennis_shapes_still_read() {
        let format: RacketFormat = serde_json::from_value(serde_json::json!({
            "sets_to_win": 2, "games_per_set": 6, "no_ad": true, "tiebreak_points": 7,
            "final_set_match_tiebreak": false, "match_tiebreak_points": 10,
        }))
        .unwrap();
        assert_eq!(
            format,
            RacketFormat {
                point_cap: Some(4),
                ..RacketFormat::tennis()
            }
        );
        let event: RacketLiveEvent = serde_json::from_value(serde_json::json!({
            "kind": "point", "side_id": "a", "occurred_at": "2026-12-20T10:00:00.000Z",
        }))
        .unwrap();
        assert_eq!(event, point("a"));
        let score: RacketScore = serde_json::from_value(serde_json::json!({
            "sets": {"a": [6]}, "points": [
                {"side_id": "a", "player_id": "p1", "point_kind": "ace"},
                {"side_id": "a", "point_kind": "ace"},
            ],
        }))
        .unwrap();
        assert_eq!(score.player_stats["p1"].aces, 1);
    }
}

/// Games without sets, as badminton, squash and table tennis usually play.
#[cfg(test)]
mod game_tests {
    use chrono::{DateTime, TimeZone, Utc};

    use super::*;

    const RULES: (u32, Option<u32>, Option<u32>) = (11, Some(2), None);

    /// Winner serves next.
    struct Rally;

    impl RacketSport for Rally {
        fn default_format() -> RacketFormat {
            format(RULES)
        }

        fn serve_changes(
            _: &RacketScore,
            point: &RacketPointEvent,
            server_side_id: &str,
            _: &RacketFormat,
        ) -> Option<bool> {
            Some(point.side_id != server_side_id)
        }
    }

    fn format((points, games, point_cap): (u32, Option<u32>, Option<u32>)) -> RacketFormat {
        RacketFormat {
            point_cap,
            ..RacketFormat::games(points, games)
        }
    }

    fn sides() -> [String; 2] {
        ["a".into(), "b".into()]
    }

    fn play(rules: (u32, Option<u32>, Option<u32>), runs: &[(&str, usize)]) -> RacketScore {
        let at: DateTime<Utc> = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let mut score = Rally::new_score(&sides());
        for (side, points) in runs {
            for _ in 0..*points {
                let event = RacketLiveEvent::Point(RacketPointEvent {
                    side_id: side.to_string(),
                    server_side_id: Some("a".into()),
                    player_id: None,
                    point_kind: None,
                });
                Rally::apply_event(&mut score, at, &event, Some(&format(rules)));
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
        let rules = (11, Some(2), Some(13));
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
        let rules = (11, None, None);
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

    #[test]
    fn a_new_score_has_both_sides_at_nil() {
        let s = play(RULES, &[]);
        assert_eq!(s.games, sides().map(|id| (id, vec![0])).into());
        assert_eq!(s.games_finished(), 0);
    }
}
