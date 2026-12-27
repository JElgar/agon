use crate::match_format::MatchFormat;
use crate::models::{Location, MatchStatus, MatchType, Score};
use poem_openapi::Object;

/// An ad-hoc player to add to a match at update time (e.g. a ringer who turned
/// up but was never invited). No invitation is created.
#[derive(Object)]
pub(crate) struct AddMatchPlayerInput {
    /// Existing Agon user to add, if known.
    pub(crate) user_id: Option<String>,
    /// Display name, for an external person with no account.
    pub(crate) display_name: Option<String>,
    /// The side they played for. None to add them unassigned.
    pub(crate) side_id: Option<String>,
    /// For a guest in a round of a rotating tournament: their entry's id, so
    /// they keep one id across every round. Must name a guest entry of the
    /// match's tournament.
    pub(crate) player_id: Option<String>,
}

/// Reassign an existing player to a side (or correct who played for whom).
#[derive(Object)]
pub(crate) struct SetPlayerSideInput {
    /// The player's member id.
    pub(crate) player_id: String,
    /// The side to place them on. None to unassign.
    pub(crate) side_id: Option<String>,
}

/// Rename an existing side. `name: None` clears any custom name, falling
/// back to the priority chain in `MatchSide::name`'s doc comment (the
/// linked team's name, then a 1-2-player side's player names) — the same
/// validation as at create time applies: a name alongside a `team_id` is
/// only allowed when another side shares that team, and a side with no team
/// can only drop its name while its `max_players` is 2 or less.
#[derive(Object)]
pub(crate) struct UpdateMatchSideNameInput {
    pub(crate) side_id: String,
    pub(crate) name: Option<String>,
}

/// Set an existing side's colour. `colour: None` clears it, which is only
/// valid when the side has a `team_id` (the create/update validation
/// otherwise requires a team-less side to always have one) — the same
/// derby exception as `UpdateMatchSideNameInput`/create-time validation
/// applies: `colour: Some(_)` alongside a `team_id` is only allowed when
/// another side shares that team.
#[derive(Object)]
pub(crate) struct UpdateMatchSideColourInput {
    pub(crate) side_id: String,
    pub(crate) colour: Option<String>,
}

/// A side to create as part of a new match. The server assigns the real side id;
/// `client_id` lets the request reference this side from `invites` and `score`.
#[derive(Object)]
pub(crate) struct CreateMatchSideInput {
    /// Caller-chosen temporary id, unique within the request, used to wire up
    /// invites and score entries to this side before real ids exist.
    pub(crate) client_id: String,
    pub(crate) team_id: Option<String>,
    /// A custom name for this side. Rejected (validation error) alongside a
    /// `team_id` unless another side in the same request shares that team —
    /// the team is normally the source of truth for the side's name, but two
    /// sides sharing one team need a name each to be told apart. Required on
    /// a side with no `team_id` unless its `max_players` is 2 or less, in
    /// which case the side is shown by its players' names instead ("Sam" or
    /// "Sam & Alex").
    pub(crate) name: Option<String>,
    /// This side's colour (a hex string, e.g. `"#2952D9"`). Required unless
    /// `team_id` is set (a linked team is the source of truth for colour
    /// instead) — rejected (validation error) alongside a `team_id` unless
    /// another side in the same request shares that team, the same derby
    /// exception `name` gets (two sides sharing one team need a colour each
    /// to be told apart too).
    pub(crate) colour: Option<String>,
    /// Cap on this side's roster. `None` = uncapped.
    pub(crate) max_players: Option<u32>,
    /// Whether an accepted member of `team_id` may join this side directly,
    /// with no invite or join link. Meaningless without a `team_id`. Omit
    /// for the default (`false`).
    pub(crate) team_join_enabled: Option<bool>,
    /// This side's squad, when the match belongs to a teamless tournament
    /// (`CreateMatchInput.tournament_id` set, and that tournament's
    /// `entry_audience` is `"players"`) — the 0-based squad number entries
    /// are assigned via `POST /tournaments/:id/entries/:entrant_id/squad`.
    /// Mutually exclusive with `team_id`/`name`/`colour`: the server sets
    /// `team_id` to the squad's tournament team (the one `start_tournament`
    /// created), and the side shows that team's name and colour. Rejected
    /// everywhere else.
    pub(crate) tournament_squad: Option<u32>,
}

/// An invitation to create with the match. `side_client_id` references a
/// `CreateMatchSideInput.client_id` (None = invite without assigning a side).
#[derive(Object)]
pub(crate) struct CreateMatchInviteInput {
    pub(crate) side_client_id: Option<String>,
    /// Real Agon users, referenced by their own (already-known, stable) user
    /// id — a create-time score's goal/card/batting detail can reference one
    /// of these ids directly, no separate client id needed.
    pub(crate) invited_user_ids: Vec<String>,
    /// Guests with no Agon account, each given a caller-chosen temporary id
    /// (unique within the request) so a create-time score's detail can
    /// reference them too, the same way `CreateMatchSideInput.client_id`
    /// lets a score reference a side before it has a real id.
    pub(crate) invited_externals: Vec<CreateMatchExternalInviteInput>,
    /// Whether every invitee in this batch holds a roster slot while their
    /// invite is still pending, instead of only once they accept. Omit for
    /// the default (`false`) — see `AddInvitationsInput::reserve_spot`.
    pub(crate) reserve_spot: Option<bool>,
}

#[derive(Object)]
pub(crate) struct CreateMatchExternalInviteInput {
    pub(crate) client_id: String,
    pub(crate) name: String,
}

/// `score` — If present, the match is created already played (status `Completed`) and
/// the score enters the confirmation flow. `side_id`s reference the created
/// sides' `client_id`s. Absent => an upcoming match.
///
/// `format` — Sport-specific format/rules. Optional — omit for the app's own
/// defaults; must match `match_type`'s sport if supplied.
#[derive(Object)]
pub(crate) struct CreateMatchInput {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) match_type: MatchType,
    /// When the match starts / started. When no `score` is supplied (an
    /// upcoming, Scheduled match) this can be at most 24 hours in the past;
    /// when a `score` is supplied (an already-played, Completed match) it
    /// must be in the past.
    pub(crate) starts_at: chrono::DateTime<chrono::Utc>,
    pub(crate) location: Option<Location>,
    /// The opposing sides. At least two are required.
    pub(crate) sides: Vec<CreateMatchSideInput>,
    /// Players to invite up front. Optional — more can be added later.
    pub(crate) invites: Vec<CreateMatchInviteInput>,
    /// If set, the caller is added to the match as an already-accepted player on
    /// this side (references a `CreateMatchSideInput.client_id`). This is how the
    /// creator opts to play in their own match — no self-invitation is created.
    /// None means the caller creates the match but doesn't play in it.
    pub(crate) creator_side_client_id: Option<String>,
    pub(crate) score: Option<Score>,
    pub(crate) winner_side_id: Option<String>,
    /// Header images for the match. Each references an `Asset` the caller created
    /// via `POST /assets` (purpose `match_header`) and uploaded; the server
    /// rejects any that aren't `Uploaded` and owned by the caller, and resolves
    /// them to stored URLs. Omit/null for no header.
    #[oai(nullable)]
    pub(crate) header_photo_asset_ids: Option<Vec<String>>,
    pub(crate) format: Option<MatchFormat>,
    /// Whether a self-serve joiner may ever land unassigned. Omit for the
    /// default (`true`) — see `Match.allow_unassigned`'s doc comment.
    pub(crate) allow_unassigned: Option<bool>,
    /// Whether the result should count towards everyone's rating. Omit for a
    /// friendly, the default. Refused (400) for a sport with no rating ladder
    /// (`other`).
    ///
    /// Friendly by default because a ranked match is the one that counts:
    /// everybody who plays in one is rated for it, and nothing else moves a
    /// rating. Most games are casual, so ranked is the organiser's explicit
    /// choice rather than something a kickabout falls into.
    ///
    /// **Creation is deliberately unconstrained, including for a match that
    /// has already been played.** This endpoint accepts a completed match with
    /// a score and a past start time, so somebody logging last night's game
    /// picks this flag knowing how it went. The lock on
    /// `UpdateMatchInput.ranked` doesn't cover that and couldn't: logging after
    /// the fact has no moment "before the result was knowable", and refusing
    /// to rate results logged afterwards would refuse most amateur sport — the
    /// ladders' whole input.
    ///
    /// What limits it is confirmation, not this field: nothing is rated
    /// without a confirmed score, so every other side has agreed to the result.
    /// The gap that leaves is real and known — the opponent confirms the
    /// **score**, never the **flag**, so a creator could log their wins ranked
    /// and their losses friendly. The principled fix is making `ranked` part
    /// of what the other side confirms, which changes the confirmation flow
    /// rather than restricting creation, and isn't worth building before
    /// anyone is seen doing it.
    pub(crate) ranked: Option<bool>,
    /// Adds this match to an existing tournament — manual-generation
    /// leagues, or a rotating tournament; a knockout or auto-generated
    /// league tournament's matches are only ever created by
    /// `start_tournament`. The tournament must be `"in_progress"`, and the
    /// caller must be its owner/admin. In a league, each side's `team_id`
    /// (or `tournament_squad`, for a teamless tournament) must reference one
    /// of the tournament's accepted entrants, and the match carries no
    /// `tournament_round` — manually-added matches aren't part of a
    /// round/bracket structure. In a rotating tournament the sides are
    /// ad-hoc (no team or squad) and the match becomes the next numbered
    /// round.
    pub(crate) tournament_id: Option<String>,
}

/// The organiser's one-stop update for a match: edit metadata, reconcile the
/// actual line-up, and/or record the result — all in one validated, atomic call.
/// All fields optional; only supplied fields take effect. The server validates
/// the *resulting* state (legal status transition, every scored player has a
/// side, a cancelled match can't be scored, etc.) and rejects the whole request
/// on any violation.
///
/// Score handling is set-vs-submission aware: a supplied `score` only creates a
/// new score submission when it differs from the current one — re-sending the
/// same score while editing, say, the time is a no-op for the score. A genuinely
/// new/changed score creates a submission and (re)starts confirmation.
/// Confirming/disputing a submission is a *different actor's* action and lives on
/// its own endpoint, not here.
///
/// `score` — The result. Creates a score submission when changed; for a not-yet-played
/// match this also completes it. `side_id`s reference the match's sides.
/// Required to complete a match — there is no server-side fallback if
/// it's omitted, even for a live-scored match (see `override_live_score`
/// for submitting one the server disagrees with).
///
/// `detailed_score` — A separate, fuller version of `score` to persist as the match's
/// live-scoring record (e.g. attaching a goal-by-goal/ball-by-ball
/// breakdown to a manual entry without it being what `score` itself
/// carries). Writes straight to the same record `GET /matches/:id/score`
/// reads and live scoring incrementally updates — has no bearing on
/// confirmation, which is `score`'s job alone.
///
/// `format` — Replace the match's format/rules. `None` leaves it unchanged; must
/// match the match's sport if supplied.
#[derive(Object)]
pub(crate) struct UpdateMatchInput {
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) starts_at: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) location: Option<Location>,
    /// Move the match through its lifecycle (e.g. cancel).
    pub(crate) status: Option<MatchStatus>,
    /// Ad-hoc players who actually played but weren't invited (e.g. ringers).
    /// They take a spot without being asked anything, so on a match that is
    /// (or this request makes) ranked, every one of them needs an Agon
    /// account: one without is refused (400), and should be invited instead.
    /// Nothing further is asked of them — playing a ranked match is the whole
    /// of the agreement — but a guest has no profile to keep a rating on, and
    /// the pipeline refuses to rate such a match at all rather than rate
    /// around them (see `UnratablePlayers::without_account`).
    #[oai(nullable)]
    pub(crate) added_players: Option<Vec<AddMatchPlayerInput>>,
    /// Reassign existing players to sides (late changes to who played for whom).
    #[oai(nullable)]
    pub(crate) side_assignments: Option<Vec<SetPlayerSideInput>>,
    /// Drop players from the roster entirely, by member id (e.g. someone added
    /// by mistake, or who dropped out before the match). Unlike `side_assignments`
    /// with a `None` side, this removes the player record itself rather than
    /// just unassigning them from a side.
    #[oai(nullable)]
    pub(crate) removed_player_ids: Option<Vec<String>>,
    /// Rename one or more of the match's sides — the custom name given at
    /// creation (or a previous edit here). Only the sides listed are
    /// touched; every other side's name is left alone.
    #[oai(nullable)]
    pub(crate) side_names: Option<Vec<UpdateMatchSideNameInput>>,
    /// Recolour one or more of the match's sides — the colour given at
    /// creation (or a previous edit here). Only the sides listed are
    /// touched; every other side's colour is left alone.
    #[oai(nullable)]
    pub(crate) side_colours: Option<Vec<UpdateMatchSideColourInput>>,
    pub(crate) score: Option<Score>,
    /// For a live-scored football/cricket/netball match: submit `score` even
    /// though it doesn't match what the server derives from the match's own
    /// persisted live detail. Without this, a mismatch is rejected (409)
    /// rather than silently accepted, so `score` staying in sync with live
    /// scoring is the default; this is the explicit escape hatch for a
    /// deliberate correction. Checked whenever the match has live detail
    /// recorded, not just when the submission completes the match — so a
    /// score submitted while live scoring is still in progress (e.g. from
    /// the general result editor instead of finishing the live-scored game)
    /// is held to the same standard. Ignored when there's no live detail to
    /// disagree with.
    pub(crate) override_live_score: Option<bool>,
    pub(crate) winner_side_id: Option<String>,
    pub(crate) detailed_score: Option<Score>,
    /// Replace the match's header images. Each references an `Asset` (purpose
    /// `match_header`) the caller created and uploaded. `Some([])` clears the
    /// headers; `None` leaves them unchanged. Any asset not `Uploaded`/owned by
    /// the caller rejects the whole request.
    #[oai(nullable)]
    pub(crate) header_photo_asset_ids: Option<Vec<String>>,
    pub(crate) format: Option<MatchFormat>,
    /// Change whether a self-serve joiner may ever land unassigned (a hard
    /// ceiling every join link's own `allow_unassigned` is capped by — see
    /// `Match.allow_unassigned`'s doc comment). Gated to a match admin
    /// (owner, an `Admin`-role player, or an admin of a participating team)
    /// — a stricter check than the rest of this input, which any participant
    /// may edit.
    pub(crate) allow_unassigned: Option<bool>,
    /// Change one or more sides' `max_players`/`team_join_enabled`. Omitting
    /// a side from this list leaves both settings untouched; an included
    /// entry sets both together (whole-row replace, not a per-field diff) —
    /// `max_players: None` uncaps that side. Rejected if a new cap would be
    /// below that side's current roster size, or would take a side with no
    /// team and no name above 2 (it needs a name first). Same admin gate as
    /// `allow_unassigned`.
    #[oai(nullable)]
    pub(crate) side_join_settings: Option<Vec<SetSideJoinSettingsInput>>,
    /// Switch the match between ranked and friendly — **only while nobody
    /// could know the result yet**. Refused (400), not ignored, once a score
    /// has been submitted (even one later disputed), the start time has
    /// passed, or the match has left `scheduled`; refused at any time for
    /// switching on a sport with no rating ladder (`other`).
    ///
    /// The lock is a correctness requirement, not a nicety: without it you
    /// could log a game, see that you won, and only *then* put it on the
    /// ladder. It's judged against the match as stored **and** the state this
    /// request would leave it in, because either alone is exploitable in one
    /// call: stored-only lets `{ score, ranked: false }` through on a
    /// not-yet-started match and then records the result, while resulting-only
    /// lets a request push `starts_at` back into the future to unlock a match
    /// that has already been played. So a PATCH that submits a score, moves
    /// the status on, or backdates the start time can't also change this flag
    /// — change the flag first, on its own.
    ///
    /// Re-sending the value the match already has is always accepted, locked
    /// or not: a client that PATCHes its whole edit form mustn't be refused
    /// for mentioning a flag it isn't changing.
    ///
    /// This constrains *changing* the flag only. Choosing it at creation is
    /// unconstrained even for an already-played match; see
    /// `CreateMatchInput.ranked` for why, and for what limits it instead.
    ///
    /// Switching **to** ranked also needs everyone it would rate to be
    /// rateable: every player in a spot must have an Agon account, or it's
    /// refused (400) naming them. Pending invitees don't count — they hold no
    /// spot until they accept — and the waitlist isn't read at all, because a
    /// waitlist entry always names an account and so can never fail this.
    pub(crate) ranked: Option<bool>,
    // Note: no `match_type`. A match's sport is fixed at creation, and a
    // ranked match relies on that: a new sport would move its result to
    // another ladder, or off the ladders altogether. A sport edit, if one is
    // ever added, needs the two checks `ranked` gets in `update_match` —
    // refused on a ranked match while `ranked_lock_reason_for_update` says it
    // is locked, and refused for a ladderless sport whenever it is ranked.
}

#[derive(Object)]
pub(crate) struct SetSideJoinSettingsInput {
    pub(crate) side_id: String,
    pub(crate) max_players: Option<u32>,
    pub(crate) team_join_enabled: bool,
}

/// Converts a match to a round of a rotating tournament (or extends one) by ending the current match
/// as one round and opening the next with different sides.
///
/// `score` — The final score of the round being ended. Leave out for a live-scored
/// match: the server uses the score its live events add up to.
#[derive(Object)]
pub(crate) struct ConvertMatchToTournamentInput {
    /// Who plays on which side in the next round. Players not listed keep
    /// the side they have now, so only the players who change teams need to
    /// be sent. Side ids are this match's own; the next round's sides are
    /// copies of them.
    pub(crate) side_assignments: Vec<SetPlayerSideInput>,
    pub(crate) score: Option<Score>,
    /// The winning side of the round being ended, if `score` doesn't say.
    pub(crate) winner_side_id: Option<String>,
}
