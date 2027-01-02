use crate::match_format::MatchFormat;
use crate::models::{
    ConfirmedScore, Location, MatchSide, MatchSocial, MatchStatus, MatchTournamentInfo, MatchType,
    PendingScore, Photo, Tournament, TournamentMatchSummary, UserProfile,
};
use poem_openapi::{Enum, Object, Union};

/// A single entry in the feed. Modelled as a union so new item types
/// (member joined, achievements, etc.) can be added without breaking clients.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
pub(crate) enum FeedItem {
    Match(FeedMatch),
    Tournament(FeedTournament),
}

/// A tournament as it appears in the feed: one tile standing in for the
/// tournament's matches that start within 24 hours of its first round. Later
/// matches are separate `FeedMatch` items carrying a `tournament` strip. Built on read from the tournament and
/// its matches, so it is never stale.
#[derive(Object)]
pub(crate) struct FeedTournament {
    /// The tournament's id.
    pub(crate) id: String,
    pub(crate) tournament: Tournament,
    /// The round being played: the earliest with an unfinished match, else
    /// the last one. A completed knockout lists every match, in round order.
    /// Empty while the tournament is still open.
    pub(crate) matches: Vec<TournamentMatchSummary>,
    /// The round after `matches`, at most 3 fixtures, for a knockout.
    pub(crate) upcoming: Vec<TournamentMatchSummary>,
    /// 0-based round of `matches`, if any.
    pub(crate) current_round: Option<u32>,
    /// How many rounds the tournament has so far.
    pub(crate) round_count: u32,
    pub(crate) total_matches: u32,
    pub(crate) completed_matches: u32,
    /// The top three of the table, best first, then the viewer's row if it's
    /// lower. Only for a league or rotating tournament that has started.
    pub(crate) standings: Vec<FeedStandingsRow>,
    /// How many rows share first place.
    pub(crate) leaders_count: u32,
    /// Only for a completed football tournament with scorers recorded.
    pub(crate) top_scorer: Option<FeedTopScorer>,
    /// Who has entered so far (team or player names). Only while open.
    pub(crate) entrant_names: Vec<String>,
    /// The viewer's team, if it has entered. Only while open.
    pub(crate) viewer_team_name: Option<String>,
    /// The sides of `matches` and `upcoming` the viewer plays on.
    pub(crate) viewer_side_ids: Vec<String>,
    /// First names of those on the viewer's squad. Only for a teamless
    /// tournament.
    pub(crate) viewer_squad_mates: Vec<String>,
}

/// The most goals scored by one player in a tournament.
#[derive(Object)]
pub(crate) struct FeedTopScorer {
    pub(crate) name: String,
    pub(crate) goals: u32,
}

/// One row of the table on a completed tournament's tile.
#[derive(Object)]
pub(crate) struct FeedStandingsRow {
    /// As `TournamentStandingsRow::entrant_id`.
    pub(crate) entrant_id: String,
    /// The team's or player's name.
    pub(crate) name: String,
    /// Place in the table; rows level on points and wins share one.
    pub(crate) rank: u32,
    /// The viewer's own row: themselves, or the team they played for.
    pub(crate) is_viewer: bool,
    /// Only for a league in a sport with a goal tally.
    pub(crate) goal_difference: Option<i32>,
    pub(crate) played: u32,
    pub(crate) won: u32,
    pub(crate) drawn: u32,
    pub(crate) lost: u32,
    pub(crate) points: u32,
}

/// A match as it appears in the feed — everything [`Match`] has except the
/// full roster (`players`), which the feed never renders and so never fetches
/// (see `Dao::batch_get_match_summaries`). In its place, `known_participants`:
/// a capped, denormalized hint ("people you follow are playing") computed at
/// fan-out time. For the full roster, fetch the match itself via
/// `GET /matches/:match_id`.
#[derive(Object)]
pub(crate) struct FeedMatch {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) match_type: MatchType,
    pub(crate) status: MatchStatus,
    /// When the match starts / started.
    pub(crate) starts_at: chrono::DateTime<chrono::Utc>,
    pub(crate) location: Option<Location>,
    pub(crate) header_photos: Vec<Photo>,
    /// The opposing sides (always present — score needs them).
    pub(crate) sides: Vec<MatchSide>,
    /// Up to a few participants the viewer follows, so the card can show
    /// "you know who's playing" without the full roster. Always populated
    /// with `is_followed_by_me: true` (that's why they're on the list) —
    /// empty if the viewer doesn't follow any participant directly (e.g. they
    /// only follow an involved team), or for the viewer's own matches.
    pub(crate) known_participants: Vec<UserProfile>,
    /// How many of the match's participants the viewer follows, in total.
    /// `known_participants` itself is capped (see
    /// `agon_services_core::dao::audience::MAX_KNOWN_PLAYERS`), so this is what a
    /// client uses to render "+N more" beyond the hydrated list.
    pub(crate) known_participants_count: u32,
    /// The side *the caller themselves* plays on, if they're a participant in
    /// this match — `None` if they're not playing (they're seeing this card
    /// via a follow) or not yet assigned a side. Lets a client resolve the
    /// score confirm/dispute prompt without the full roster `Match` carries.
    /// NOT the right field for "is the caller going" — see `viewer_is_going`.
    pub(crate) viewer_side_id: Option<String>,
    /// Whether the caller themselves is a participant in this match, playing
    /// or not yet assigned a side — unlike `viewer_side_id`, this is `true`
    /// for an unassigned participant (a match with `allow_unassigned`), so
    /// it's the right field for a feed card's RSVP state ("Going"/"I'm in").
    pub(crate) viewer_is_going: bool,
    /// Whether the caller has a pending (not yet responded to) invitation to
    /// this match. Lets "Coming up" surface a match the caller hasn't
    /// accepted yet, distinct from `viewer_is_going`.
    pub(crate) viewer_invitation_pending: bool,
    /// Side ids the caller could join directly via an accepted membership on
    /// that side's team (`MatchSide.team_join_enabled`) — the feed's
    /// cheaper, denormalized counterpart to `Match.viewer_team_join_side_ids`
    /// (computed per-viewer at fan-out time rather than per-request, since a
    /// feed page can't afford a team lookup per match). Empty, not `None`,
    /// when there's nothing to join — simpler for a client to check
    /// `is_empty()` than unwrap an option.
    pub(crate) viewer_can_join_side_ids: Vec<String>,
    pub(crate) confirmed_score: Option<ConfirmedScore>,
    pub(crate) pending_score: Option<PendingScore>,
    pub(crate) social: MatchSocial,
    pub(crate) format: Option<MatchFormat>,
    /// How many players take a spot on the match in total — every side plus
    /// anyone still unassigned. Unlike summing `MatchSide.player_count`
    /// across `sides`, this also covers unassigned players, so it's the
    /// right figure for a card's "N going" (see `MatchRecord::total_player_count`).
    pub(crate) total_player_count: u32,
    /// The tournament this match was generated by and its place in it, if
    /// any — see `Match.tournament`.
    pub(crate) tournament: Option<MatchTournamentInfo>,
    /// Whether this match counts towards its players' ratings — the same
    /// field as [`Match::ranked`], carried here so a feed card can mark a
    /// ranked match. Without it a ranked match and a friendly are
    /// indistinguishable everywhere except the match's own page, which
    /// undercuts a model whose whole point is that the choice is made up
    /// front and visible.
    pub(crate) ranked: bool,
    /// The ladder the result counts towards — [`Match::rating_ladder`],
    /// derived rather than stored, `Some` exactly when `ranked`.
    pub(crate) rating_ladder: Option<String>,
}

/// One page of the feed. `next_cursor` is an opaque token; when it is
/// absent/null the client has reached the end of the feed.
#[derive(Object)]
pub(crate) struct FeedPage {
    pub(crate) items: Vec<FeedItem>,
    pub(crate) next_cursor: Option<String>,
}

/// A queried `participant`'s result in a match — resolved from the search
/// index's outcome buckets (see `agon_services_core::opensearch::matches::search_matches`),
/// no extra lookup.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum MatchOutcome {
    Won,
    Lost,
    Draw,
}

/// Participation in a confirmed match when searching your own history.
/// No pending or declined invites, even on sides too large for a roster preview.
#[derive(Object)]
pub(crate) struct ViewerLineup {
    pub(crate) side_id: String,
    pub(crate) teammate_user_ids: Vec<String>,
}

/// A trimmed match for discovery, without the full roster.
#[derive(Object)]
pub(crate) struct SearchMatch {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) match_type: MatchType,
    pub(crate) status: MatchStatus,
    pub(crate) starts_at: chrono::DateTime<chrono::Utc>,
    pub(crate) location: Option<Location>,
    pub(crate) header_photos: Vec<Photo>,
    pub(crate) sides: Vec<MatchSide>,
    /// The `participant` query parameter's result in this match — `None` if
    /// no `participant` filter was supplied, or if the match has no
    /// confirmed result yet (not a draw, just undecided).
    pub(crate) outcome: Option<MatchOutcome>,
    /// Only available when participant is the authenticated user.
    pub(crate) viewer_lineup: Option<ViewerLineup>,
    pub(crate) confirmed_score: Option<ConfirmedScore>,
    pub(crate) pending_score: Option<PendingScore>,
    pub(crate) social: MatchSocial,
    pub(crate) format: Option<MatchFormat>,
    /// The tournament this match was generated by and its place in it, if
    /// any — see `Match.tournament`.
    pub(crate) tournament: Option<MatchTournamentInfo>,
    /// Whether this match counts towards its players' ratings — see
    /// [`FeedMatch::ranked`]. Search backs the profile's and sport page's
    /// match lists as well as discovery, so without it a player's own list
    /// of ranked games can't be told apart from their friendlies.
    pub(crate) ranked: bool,
    /// The ladder the result counts towards — [`Match::rating_ladder`].
    pub(crate) rating_ladder: Option<String>,
}

/// One page of matches from discovery/search. `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct MatchPage {
    pub(crate) items: Vec<SearchMatch>,
    pub(crate) next_cursor: Option<String>,
}
