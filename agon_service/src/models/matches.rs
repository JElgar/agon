use crate::match_format::MatchFormat;
use crate::membership::{MatchPlayerRole, Member, OpenJoinScope, SideOpenJoinPolicy};
use crate::models::{ConfirmedScore, MatchType, PendingScore, Photo, TournamentFormat};
use poem_openapi::{Enum, Object};

/// One side of a match. Carries optional team metadata (a side may be a
/// persistent team or an ad-hoc group of manually picked players) plus the
/// authoritative roster of who actually played for this side. `Score` entries
/// and `winner_side_id` reference `id`.
#[derive(Object)]
pub(crate) struct MatchSide {
    /// Stable id for this side within the match. `Score` entries and
    /// `winner_side_id` reference this; players link to it via `side_id`.
    pub(crate) id: String,
    /// Optional link to a persistent Team (drives "Kent vs Surrey" labelling and
    /// the pick-from-squad UI). None = ad-hoc side with manually picked players.
    pub(crate) team_id: Option<String>,
    /// A team invited to play as this side that hasn't answered yet. Until it
    /// accepts, the side is an ad-hoc one named after the team; accepting
    /// moves this into `team_id`. See `GET /matches/{id}/team-invites`.
    pub(crate) invited_team_id: Option<String>,
    /// The custom name the creator gave this side, or `None`. Clients work
    /// out the display name: this name, else `team_name` (or "Deleted team"
    /// when `team_id` is set without one), else — for a side whose
    /// `max_players` is 2 or less — its players' names from
    /// `roster_preview` ("Sam" or "Sam & Alex"). Create/update validation
    /// requires a name on any other side with no team, so nothing past that
    /// chain is needed for new matches.
    pub(crate) name: Option<String>,
    /// The linked team's logo, resolved fresh alongside `team_name` (see
    /// `crate::hydrate::hydrate_match`) whenever `team_id` is set and that team has one.
    /// `None` for an ad-hoc side, a team with no logo uploaded, or a
    /// not-yet-resolved side — callers fall back to initials (e.g. `Avatar`'s
    /// `name`-derived placeholder) when this is absent.
    pub(crate) team_logo: Option<Photo>,
    /// The linked team's actual name, resolved fresh alongside `team_logo`
    /// whenever `team_id` is set and that team still exists. With no custom
    /// `name` it's the side's display name; with one (e.g. two sides sharing
    /// a club told apart as "1st XI"/"2nd XI") a caller can show it
    /// alongside. `None` for an ad-hoc side or one whose linked team has
    /// since been deleted.
    pub(crate) team_name: Option<String>,
    /// This side's own colour (a hex string, e.g. `"#2952D9"`), set for an
    /// ad-hoc side with no `team_id`, or one sharing its `team_id` with
    /// another side (a derby) — a linked team's colour (once teams have one)
    /// is otherwise the source of truth instead. Required by the
    /// create-match API for a side without a team; the client picks one
    /// automatically (inferring it from a colour name typed into the side's
    /// `name`, where possible) rather than asking the creator to.
    pub(crate) colour: Option<String>,
    /// This side's full roster, when small enough to show directly instead of
    /// just `name`/`team_id`'s logo (1v1, doubles, a small squad). `None`
    /// when the side has more players than that — render `name`/the team's
    /// logo instead. On `Match` this is resolved live from `players`; on a
    /// feed's `FeedMatch` (which never fetches the full roster) it comes from
    /// a denormalized cache refreshed whenever the roster changes, so it can
    /// occasionally lag a just-now roster change.
    pub(crate) roster_preview: Option<Vec<RosterPreviewPlayer>>,
    /// Whether this side is shown by its players' names (from
    /// `roster_preview`) in place of any name: it has no team, and either is
    /// capped at two or fewer, or has no cap in a match that's under way or
    /// over with one or two players on every side.
    pub(crate) identified_by_players: bool,
    /// Total players currently on this side — unlike `roster_preview`, always
    /// present regardless of roster size, so callers can show "4/10" (with
    /// `max_players`) even once there are too many players to list by name.
    /// On `Match` this is resolved live from `players` (see
    /// `crate::hydrate::hydrate_sides`), alongside `roster_preview`; on a feed's
    /// `FeedMatch`/a search hit's `SearchMatch` it comes from the same
    /// denormalized cache as `roster_preview` (`MatchSideRecord::player_count`),
    /// so it can occasionally lag a just-now roster change the same way.
    pub(crate) player_count: u32,
    /// Cap on this side's roster. `None` = uncapped. When every side of a
    /// match has one set, the match's overall cap is their sum rather than a
    /// separate setting — see `Match.allow_unassigned`'s neighboring doc
    /// comments.
    pub(crate) max_players: Option<u32>,
    /// Whether an accepted member of `team_id` may join this side directly.
    /// See `CreateMatchSideInput.team_join_enabled` — not yet read by any
    /// join flow.
    pub(crate) team_join_enabled: bool,
    /// Whether this side takes individual ringers under the match's own
    /// `Match.open_join` policy, when that policy's `mode` is `match_wide`
    /// (meaningless under `per_side`, where `open_join` below governs
    /// instead, and meaningless whenever `Match.open_join` is `None`).
    pub(crate) open_join_enabled: bool,
    /// This side's own open-join policy, present only when `Match.open_join`
    /// is set with `mode: per_side` and this side is open to ringers.
    /// `None` under `match_wide` scope (where `open_join_enabled` above
    /// governs instead) or when this side is closed.
    pub(crate) open_join: Option<SideOpenJoinPolicy>,
    /// Cap on how many ringers this side accepts, independent of the
    /// match-wide `OpenJoinPolicy::max_open_spots`. `None` = uncapped.
    pub(crate) max_open_spots: Option<u32>,
    /// How many of `player_count` arrived as a ringer through open joining
    /// — what `max_open_spots` is enforced against.
    pub(crate) open_joined_count: u32,
    /// Users with `MatchPlayerRole::SideAdmin` over this side — full
    /// authority over just its own ringer settings and inviting people to
    /// it. Set via `PUT /matches/:match_id/sides/:side_id/admins`
    /// (match-admin only); doesn't require being a player on this side, or
    /// anywhere on the roster.
    pub(crate) side_admin_user_ids: Vec<String>,
}

/// A player in a side's `roster_preview` — name/avatar only, not the full
/// `MatchPlayer`/`Member` shape (no invitation status; this is a display hint,
/// not the roster management view).
#[derive(Object)]
pub(crate) struct RosterPreviewPlayer {
    /// Present for a linked Agon account; `None` for an unlinked "external"
    /// player (only a display name known).
    pub(crate) user_id: Option<String>,
    pub(crate) name: String,
    pub(crate) avatar_url: Option<String>,
}

/// A player in a match. Held in a flat match-level list (not nested under a
/// side) so an invited player can exist before being assigned to a side. The
/// shared `Member` (Agon user or external, with optional invitation) plus
/// match-specific context. Score events reference the player's `Member` id,
/// which is stable across External -> User acceptance.
#[derive(Object)]
pub(crate) struct MatchPlayer {
    pub(crate) member: Member,
    /// The side this player is on (references `MatchSide.id`). None until they
    /// accept and are assigned a side; once accepted a player must have a side.
    pub(crate) side_id: Option<String>,
    /// True if this player is a member of their side's team; false = a ringer.
    /// None when unassigned or the side has no team.
    pub(crate) is_member_of_team: Option<bool>,
    /// This player's authority on the match — includes who owns it (see
    /// `MatchPlayerRole::Owner`).
    pub(crate) role: MatchPlayerRole,
}

// Each fully-modeled sport's own score/format/live-event/stats types live in
// `crate::sports::<sport>`; `Score`/`MatchType`/`UserStats` above are
// generated from the sport list by `define_score_and_match_type!`.

/// Lifecycle state of a match. Independent of score confirmation: a `Completed`
/// match may still have an unconfirmed score.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub enum MatchStatus {
    /// Created, not yet played. `starts_at` is in the future.
    Scheduled,
    /// Currently being played (and, optionally, scored live).
    InProgress,
    /// Finished.
    Completed,
    /// Called off.
    Cancelled,
}

/// Sort direction for `GET /matches`'s `starts_at` ordering.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub enum SortOrder {
    /// Soonest/oldest first.
    Asc,
    /// Latest first. The default.
    Desc,
}

/// Where a match is played. `text` is always present and is what's shown to
/// users — free-typed, or (once a Places suggestion is picked) that place's
/// formatted address. `latitude`/`longitude`/`place_id` are only ever set
/// together, when the location was resolved to an actual place — a client
/// should only offer a "get directions" link once one of those is present;
/// free text alone isn't reliable enough to build a maps query from.
#[derive(Object)]
pub(crate) struct Location {
    pub(crate) text: String,
    pub(crate) latitude: Option<f64>,
    pub(crate) longitude: Option<f64>,
    /// Google Place ID, when this resolved to a real place — use it to link
    /// to that place's own listing rather than a bare coordinate pin.
    pub(crate) place_id: Option<String>,
    /// The picked place's formatted address. Set alongside `place_id`, and
    /// kept when `text` is renamed so the real address can still be shown.
    pub(crate) address: Option<String>,
}

/// A match's place within its tournament, carried on `Match`/`FeedMatch`/
/// `SearchMatch` so a client can show a "Tournament name · Round 2" chip and
/// link back to `GET /tournaments/:id` without a second lookup. The
/// tournament fields here (`name`/`format`/`status`) are a snapshot taken
/// when the match was mapped — hydrated via `Dao::batch_get_tournaments`
/// alongside the match page, same pattern as `MatchSide.team_name`/`team_logo`
/// for a team-linked side.
#[derive(Object)]
pub(crate) struct MatchTournamentInfo {
    pub(crate) tournament_id: String,
    pub(crate) tournament_name: String,
    pub(crate) format: TournamentFormat,
    /// `"open"` | `"in_progress"` | `"completed"` | `"cancelled"`.
    pub(crate) status: String,
    /// 0-based. Knockout: 0 is the first round with matches after byes are
    /// resolved. League: 0 is matchday 1.
    pub(crate) round: u32,
    /// Bracket position within the round; meaningful for knockout only
    /// (always 0 for league).
    pub(crate) slot: u32,
}

#[derive(Object)]
pub(crate) struct Match {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) match_type: MatchType,
    pub(crate) status: MatchStatus,
    /// When the match starts / started. Used as the scheduled time for upcoming
    /// matches and the played time for past ones.
    pub(crate) starts_at: chrono::DateTime<chrono::Utc>,
    /// Where the match is / was played. Optional.
    pub(crate) location: Option<Location>,
    pub(crate) header_photos: Vec<Photo>,
    /// The opposing sides (always present — score needs them).
    pub(crate) sides: Vec<MatchSide>,
    /// Flat roster of everyone in the match. Each player links to a side via
    /// `side_id` (None while invited but not yet assigned).
    pub(crate) players: Vec<MatchPlayer>,
    /// The agreed, official result. Present once a submission is fully
    /// confirmed; None until then.
    pub(crate) confirmed_score: Option<ConfirmedScore>,
    /// A submitted score awaiting confirmation, shown to participants as a
    /// "confirm this result?" prompt. May be present alongside `confirmed_score`
    /// when a correction to an already-agreed score has been proposed.
    pub(crate) pending_score: Option<PendingScore>,
    /// Like/comment counts and the viewer's own like state, so feed and detail
    /// cards render without extra requests.
    pub(crate) social: MatchSocial,
    /// Sport-specific format/rules (half length, overs limit, penalty runs,
    /// ...), if configured. `None` means the creator didn't set one — clients
    /// should fall back to their own sensible per-sport defaults.
    pub(crate) format: Option<MatchFormat>,
    /// Whether a self-serve joiner (a join link, or a team member via
    /// `MatchSide.team_join_enabled`) may ever land unassigned rather than
    /// on a specific side. A hard ceiling, not a default: a join link's own
    /// `JoinLinkScope.allow_unassigned` is capped by this one, never the
    /// other way round.
    pub(crate) allow_unassigned: bool,
    /// The requesting user's own role on this match, if they're an accepted
    /// player — `None` if they're not playing (not on the roster, or still a
    /// pending invitee). Server-computed (see `caller_match_role`) so a
    /// client never has to re-derive it by scanning `players` itself — the
    /// same reasoning as `MatchSocial.i_liked`/`FeedMatch.viewer_side_id`.
    pub(crate) viewer_role: Option<MatchPlayerRole>,
    /// Side ids the viewer may join directly, by virtue of an accepted
    /// membership on that side's team (`MatchSide.team_join_enabled`) —
    /// `None` if they're already a participant, no side offers this, or
    /// they don't belong to any of the teams that do. Two or more ids means
    /// an intra-squad match where they're eligible via more than one side —
    /// `POST /matches/:id/join` with no `token` resolves that the same way a
    /// join link naming multiple sides does (pick one, or unassigned if
    /// `allow_unassigned`). Only computed by `GET /matches/:id` (the view
    /// that decides whether to show a "join" affordance at all) — `None` on
    /// every other `Match`-returning response, not because it doesn't
    /// apply, just because nothing reads it there.
    pub(crate) viewer_team_join_side_ids: Option<Vec<String>>,
    /// This match's open-join scope and policy, set via `PUT
    /// /matches/:match_id/open-join`. `None` means invite/link/team-only —
    /// as every match was before open joining existed.
    pub(crate) open_join: Option<OpenJoinScope>,
    /// The recurring series this match was generated from, if any
    /// (`GET /match-series/:id` fetches the series itself).
    pub(crate) series_id: Option<String>,
    /// The tournament this match was generated by and its place in it, if
    /// any (`GET /tournaments/:id` fetches the tournament itself).
    pub(crate) tournament: Option<MatchTournamentInfo>,
    /// Whether this match counts towards its players' ratings; `false` is a
    /// friendly, which is what every match is unless its organiser chose
    /// ranked. Can only change until the result could be known — see
    /// `UpdateMatchInput.ranked`.
    pub(crate) ranked: bool,
    /// The rating ladder this match's result counts towards, e.g. `"tennis"`
    /// — `Some` exactly when `ranked`. Ladders are per sport and this is
    /// derived from `match_type` on every read, so a client never maps sports
    /// to ladders itself.
    pub(crate) rating_ladder: Option<String>,
    /// What this match did to **the caller's own** rating, as the number
    /// they were shown on the day (`RatingMovementRecord::display_delta`) —
    /// the "+14" on the match page.
    ///
    /// Only ever the caller's own, never another player's: a participant
    /// still in placements would otherwise have their movement read off
    /// somebody else's screen.
    ///
    /// `None` covers every reason there is nothing to show, deliberately
    /// without distinguishing them — the match is a friendly, the caller
    /// didn't play in it, it hasn't been rated yet, or **the caller's own
    /// rating on this ladder is still in placements**. That last one is the
    /// placements rule, not an omission: a delta is not a position, but
    /// deltas sum from a known origin, so a player who can see every one of
    /// them can add up the number being withheld. Withheld and absent look
    /// identical here for the same reason they do on
    /// `GET /users/:id/ratings/:ladder/history`.
    pub(crate) viewer_rating_delta: Option<i32>,
}

/// Social engagement summary for a match. Counts plus whether the requesting
/// user has liked it, for rendering feed/detail cards in one fetch.
#[derive(Object)]
pub(crate) struct MatchSocial {
    pub(crate) like_count: u32,
    pub(crate) comment_count: u32,
    /// Whether the requesting user has liked this match.
    pub(crate) i_liked: bool,
}
