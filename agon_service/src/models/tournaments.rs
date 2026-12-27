use crate::match_format::MatchFormat;
use crate::membership::{MatchPlayerRole, OpenJoinPolicy, OpenJoinPolicyInput};
use crate::models::{ConfirmedScore, Location, MatchSide, MatchStatus, MatchType};
use poem_openapi::{Enum, Object, Union};
use std::collections::HashMap;

/// A tournament's generation format.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub(crate) enum TournamentFormat {
    Knockout,
    League,
    /// Rounds between the same players with the sides reshuffled each round.
    /// No entries or fixtures: it starts in progress and each round is added
    /// as a match, or by converting a live match (`POST /matches/{id}/convert-to-tournament`).
    Rotating,
}

/// Who enters a tournament.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub(crate) enum TournamentEntryAudience {
    Teams,
    Players,
}

/// How entrants are ordered into the bracket/fixture list at `start`.
/// `Manual` reads each entry's `seed`; `Random` shuffles.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub(crate) enum TournamentSeeding {
    Random,
    Manual,
}

/// `ends: Manual`'s payload — empty, only the discriminator.
#[derive(Object)]
pub(crate) struct TournamentGenerationManualInput {}

#[derive(Object)]
pub(crate) struct TournamentGenerationRoundRobinInput {
    /// How many times each entrant plays each other entrant. Must be at
    /// least 1.
    pub(crate) times: u32,
}

/// How a **league** tournament's matches get created — see
/// `TournamentGenerationRecord`'s doc comment. Only accepted (and only
/// meaningful) when `CreateTournamentInput.format` is `"league"`: a
/// knockout tournament always generates its bracket automatically at
/// `start`, with no manual mode.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
pub(crate) enum TournamentGenerationInput {
    Manual(TournamentGenerationManualInput),
    RoundRobin(TournamentGenerationRoundRobinInput),
}

/// `POST /tournaments` input. v1 only supports `entry_audience: "teams"` —
/// a teamless tournament (`"players"` on a team sport, squads reassembled
/// each round) is designed but not yet buildable (see `team_formation`'s doc
/// comment on `TournamentTeamFormationRecord`); this input still accepts the
/// fields so the schema doesn't need to change again once it is.
///
/// `match_format` — Sport-specific format/rules applied to every generated match, same
/// shape as `CreateMatchInput.format`. Optional — omit for each match's
/// own per-sport default; must match `match_type`'s sport if supplied.
///
/// `generation` — Only accepted when `format` is `"league"` — see
/// `TournamentGenerationInput`'s doc comment. Defaults to a single
/// round robin (`RoundRobin { times: 1 }`) when omitted.
#[derive(Object)]
pub(crate) struct CreateTournamentInput {
    pub(crate) match_type: MatchType,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) format: TournamentFormat,
    pub(crate) match_format: Option<MatchFormat>,
    /// Only `Teams` is supported by `start` today.
    pub(crate) entry_audience: TournamentEntryAudience,
    /// `"manual"` | `"auto"` — only meaningful (and only accepted) when
    /// `entry_audience` is `"players"` on a team sport.
    pub(crate) team_formation: Option<String>,
    /// `"wins"` | `"rating"` | `"games_played"` — required when
    /// `team_formation` is `"auto"`.
    pub(crate) team_formation_auto_by: Option<String>,
    /// Players per squad in a teamless tournament; in a rotating one, the
    /// default players per side for each new round.
    pub(crate) squad_size: Option<u32>,
    pub(crate) min_teams: u32,
    pub(crate) max_teams: Option<u32>,
    pub(crate) location: Option<Location>,
    /// "weekly" | "fortnightly" | "monthly" | "yearly". Unused for now —
    /// every generated match starts at `first_round_starts_at` (see
    /// `start_tournament`'s doc comment) — but still stored so a future
    /// auto-cadence feature has somewhere to read it back from. Defaults to
    /// `"weekly"` when omitted.
    pub(crate) frequency: Option<String>,
    /// 0 = Sunday .. 6 = Saturday. Defaults to `first_round_starts_at`'s own
    /// weekday when omitted (and must match it when given, same as before).
    pub(crate) weekday: Option<u8>,
    /// Every generated match's `starts_at`, verbatim — see
    /// `start_tournament`'s doc comment for why this isn't advanced
    /// per-round yet.
    pub(crate) first_round_starts_at: chrono::DateTime<chrono::Utc>,
    pub(crate) timezone: String,
    /// Defaults to 3/1/0 when omitted; irrelevant for knockout.
    pub(crate) points_win: Option<u32>,
    pub(crate) points_draw: Option<u32>,
    pub(crate) points_loss: Option<u32>,
    pub(crate) seeding: TournamentSeeding,
    pub(crate) generation: Option<TournamentGenerationInput>,
    /// Who may enter without an invite or a join link. Omit for a private
    /// tournament, the default. Players tournaments only, with `audience:
    /// individuals`; `max_open_spots` is ignored (`max_teams` caps entries).
    pub(crate) open_join: Option<OpenJoinPolicyInput>,
}

/// `TOURNAMENT#<id>` as the API sees it — see `TournamentRecord`'s doc
/// comment for the full lifecycle.
///
/// `generation` — `None` for a knockout tournament — see
/// `TournamentGenerationInput`'s doc comment.
#[derive(Object)]
pub(crate) struct Tournament {
    pub(crate) id: String,
    pub(crate) created_by_user_id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) match_type: MatchType,
    pub(crate) format: TournamentFormat,
    pub(crate) match_format: Option<MatchFormat>,
    /// `"open"` | `"in_progress"` | `"completed"` | `"cancelled"`.
    pub(crate) status: String,
    pub(crate) entry_audience: TournamentEntryAudience,
    pub(crate) team_formation: Option<String>,
    pub(crate) team_formation_auto_by: Option<String>,
    /// Players per squad in a teamless tournament; in a rotating one, the
    /// default players per side for each new round.
    pub(crate) squad_size: Option<u32>,
    pub(crate) min_teams: u32,
    pub(crate) max_teams: Option<u32>,
    pub(crate) location: Option<Location>,
    pub(crate) frequency: String,
    pub(crate) weekday: u8,
    pub(crate) first_round_starts_at: chrono::DateTime<chrono::Utc>,
    pub(crate) timezone: String,
    pub(crate) points_win: u32,
    pub(crate) points_draw: u32,
    pub(crate) points_loss: u32,
    pub(crate) seeding: TournamentSeeding,
    pub(crate) generation: Option<TournamentGenerationInput>,
    pub(crate) entry_count: u64,
    /// A teamless tournament's squad name/colour, keyed by squad index
    /// (as a string), set via `PUT /tournaments/{id}/squads/{squad}`. Every
    /// squad needs one before the tournament can start. On start each squad
    /// becomes a tournament team carrying this name and colour, and match
    /// sides and standings rows refer to it by that team's id. Renaming a
    /// squad after that renames its team.
    pub(crate) squad_labels: HashMap<String, SquadLabel>,
    /// Who may enter without an invite or a join link. `None` is private:
    /// entries come from an admin or a join link. Set with
    /// `PUT /tournaments/{id}/open-join`.
    pub(crate) open_join: Option<OpenJoinPolicy>,
    /// The caller's authority on this tournament (`owner`/`admin`), if any.
    /// Only filled by `GET /tournaments/{id}`.
    pub(crate) viewer_role: Option<MatchPlayerRole>,
    /// The caller's own entry status (`"accepted"`/`"requested"`), if they
    /// have one. Only filled by `GET /tournaments/{id}`.
    pub(crate) viewer_entry_status: Option<String>,
    pub(crate) created_at: chrono::DateTime<chrono::Utc>,
}

/// One squad's organiser-chosen name/colour — same two fields as an ad-hoc
/// match side's.
#[derive(Object, Clone)]
pub(crate) struct SquadLabel {
    pub(crate) name: String,
    pub(crate) colour: String,
}

/// `PUT /tournaments/{id}/squads/{squad}` input.
#[derive(Object)]
pub(crate) struct SetSquadLabelInput {
    pub(crate) name: String,
    pub(crate) colour: String,
}

/// One entrant's place in a tournament (`entrant_id` is a team id when
/// `entry_audience` is `Teams`, a user id when `Players`).
#[derive(Object)]
pub(crate) struct TournamentEntry {
    pub(crate) tournament_id: String,
    pub(crate) entrant_id: String,
    /// `"requested"` (asked to join, awaiting an admin's approval) |
    /// `"accepted"`. Only accepted entries play and count toward
    /// `Tournament.entry_count`.
    pub(crate) status: String,
    pub(crate) seed: Option<u32>,
    /// Which fixed squad (0-based) this entrant belongs to — only set on a
    /// teamless tournament (`entry_audience: "players"`). `None` is
    /// "unassigned", same as a player with no side in an ordinary match;
    /// set it via `POST /tournaments/{id}/entries/{entrant_id}/squad`.
    pub(crate) squad: Option<u32>,
    /// A guest's name: set only for an entrant with no account, whose
    /// `entrant_id` is their id in every match they play.
    pub(crate) display_name: Option<String>,
    pub(crate) added_by_user_id: String,
    pub(crate) created_at: chrono::DateTime<chrono::Utc>,
}

/// One page of `GET /tournaments/{id}/entries`. `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct TournamentEntryPage {
    pub(crate) items: Vec<TournamentEntry>,
    pub(crate) next_cursor: Option<String>,
}

/// `POST /tournaments/{id}/entries` input: an admin adding an entrant
/// directly. Players add themselves with `POST /tournaments/{id}/join`.
#[derive(Object)]
pub(crate) struct AddTournamentEntryInput {
    /// A team id when the tournament's `entry_audience` is `"teams"`, or a
    /// user id when it is `"players"`. Leave empty when adding a guest.
    pub(crate) entrant_id: String,
    /// Required when the tournament's `seeding` is `"manual"`.
    pub(crate) seed: Option<u32>,
    /// Adds a guest with no account to a players tournament, by name. They
    /// get a fresh `entrant_id`, which is their id in every match they play.
    pub(crate) guest_name: Option<String>,
}

/// `POST /tournaments/{id}/join` input. With `token`, joins through that join
/// link; without, through the tournament's open-join policy.
#[derive(Object)]
pub(crate) struct JoinTournamentInput {
    pub(crate) token: Option<String>,
}

/// A shareable, many-use link that enters whoever opens it into a players
/// tournament, while it's open. `POST /tournaments/{id}/join-links`.
#[derive(Object)]
pub(crate) struct TournamentJoinLink {
    pub(crate) id: String,
    pub(crate) tournament_id: String,
    pub(crate) token: String,
    pub(crate) created_by_user_id: String,
    pub(crate) created_at: chrono::DateTime<chrono::Utc>,
    /// Set once revoked: the link no longer lets anyone join.
    pub(crate) revoked_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Public preview of a tournament join link, readable before sign-in:
/// `GET /tournament-join-links/by-token/{token}`.
#[derive(Object)]
pub(crate) struct TournamentJoinLinkPreview {
    pub(crate) tournament_id: String,
    pub(crate) tournament_name: String,
    pub(crate) match_type: MatchType,
    pub(crate) format: TournamentFormat,
    /// `"open"` while it still takes entries.
    pub(crate) status: String,
    pub(crate) first_round_starts_at: chrono::DateTime<chrono::Utc>,
    pub(crate) location: Option<Location>,
    pub(crate) entry_count: u64,
    pub(crate) max_teams: Option<u32>,
}

/// `POST /tournaments/{id}/entries/{entrant_id}/squad` input — assigns (or
/// reassigns) which fixed squad a teamless entrant plays in, same shape as
/// assigning an unassigned player to a side in an ordinary match.
#[derive(Object)]
pub(crate) struct AssignTournamentEntrySquadInput {
    pub(crate) squad: u32,
}

/// One entrant's standing in a league tournament, computed on read from its
/// generated matches (see `GET /tournaments/{id}/standings`'s doc comment) —
/// never denormalized onto the tournament or entry records.
#[derive(Object)]
pub(crate) struct TournamentStandingsRow {
    /// A team id, or for a rotating tournament the player's user id. A guest
    /// (no account) has no user id, so it's their match player id, which a
    /// conversion keeps the same in every round.
    pub(crate) entrant_id: String,
    /// Set only for a guest in a rotating tournament: the name they were added
    /// under, since there's no account to look it up from.
    pub(crate) display_name: Option<String>,
    pub(crate) played: u32,
    pub(crate) won: u32,
    pub(crate) drawn: u32,
    pub(crate) lost: u32,
    pub(crate) points: u32,
}

/// `GET /tournaments/{id}/standings` — ordered by `points` descending.
#[derive(Object)]
pub(crate) struct TournamentStandings {
    pub(crate) rows: Vec<TournamentStandingsRow>,
}

/// One match within a tournament, as listed by `GET /tournaments/{id}/matches`
/// — just what a bracket/fixtures view needs (sides, score, round/slot),
/// not the full roster `Match` carries (not needed for a list view; link to
/// `GET /matches/{id}` for that).
#[derive(Object)]
pub(crate) struct TournamentMatchSummary {
    pub(crate) id: String,
    /// 0-based (knockout: 0 = the first round with matches, after byes are
    /// resolved; league: 0 = matchday 1).
    pub(crate) round: u32,
    /// Bracket position within the round; always 0 for league.
    pub(crate) slot: u32,
    pub(crate) starts_at: chrono::DateTime<chrono::Utc>,
    pub(crate) status: MatchStatus,
    pub(crate) sides: Vec<MatchSide>,
    pub(crate) confirmed_score: Option<ConfirmedScore>,
}

/// One page of `GET /tournaments/{id}/matches`. `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct TournamentMatchPage {
    pub(crate) items: Vec<TournamentMatchSummary>,
    pub(crate) next_cursor: Option<String>,
}

/// Body of `PUT /tournaments/{id}/max-entries`.
#[derive(Object, Debug)]
pub(crate) struct SetTournamentMaxEntriesInput {
    /// The new cap; `null` removes it.
    pub(crate) max_entries: Option<u32>,
}
