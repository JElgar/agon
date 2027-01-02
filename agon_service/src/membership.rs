use poem_openapi::{Enum, Object, Union};

use crate::team::AssignableTeamRole;

/// A person in some context (a team, a match side). Modelled as a union so the
/// type enforces what data applies: a linked Agon user has a `user_id` (name and
/// profile resolved from the account), while an external person has only a
/// `display_name`. Both carry an optional `invitation` — even known Agon users
/// accept before they are active. The `id` is stable: when an external member
/// accepts and links/creates an account, the membership flips to `User` while
/// keeping the same `id`, so anything referencing it (e.g. match score events)
/// stays valid.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
pub enum Member {
    User(UserMember),
    External(ExternalMember),
}

#[derive(Object)]
pub struct UserMember {
    /// Stable membership id.
    pub id: String,
    /// The linked Agon account.
    pub user_id: String,
    /// The invitation to this context. Pending until the user accepts (which
    /// they can do in-app). None only if added without an invite.
    pub invitation: Option<Invitation>,
    /// The linked account's display name, hydrated at read time from the
    /// user profile. Empty if the account could no longer be found.
    pub name: String,
    /// The linked account's profile image, if they've set one.
    pub avatar_url: Option<String>,
}

#[derive(Object)]
pub struct ExternalMember {
    /// Stable membership id (survives acceptance / linking to an account).
    pub id: String,
    /// Display name — the only identity we have for someone without an account.
    pub display_name: String,
    /// None = added ad-hoc by name (e.g. a ringer); Some = formally invited.
    pub invitation: Option<Invitation>,
}

/// An invitation to join a context (team or match). A separately tracked,
/// independently addressable entity (e.g. accepted by token, fetched by id).
/// The common fields are flat; `kind` carries the only thing that varies — how
/// acceptance is authorised. Note `kind` is independent of the eventual member
/// variant: an external invitee accepted via token becomes a `User` member, but
/// the invitation stays `Token` — it records how the outreach was issued.
#[derive(Object)]
pub struct Invitation {
    pub id: String,
    pub status: InvitationStatus,
    /// The Agon user who created (sent) this invitation.
    pub invited_by_user_id: String,
    pub invited_at: chrono::DateTime<chrono::Utc>,
    pub responded_at: Option<chrono::DateTime<chrono::Utc>>,
    pub kind: InvitationKind,
    /// (Match invitations only) whether this invite holds a roster slot for
    /// the invitee while still pending — see `AddInvitationsInput.reserve_spot`.
    /// Always `false` for a team invitation.
    pub reserve_spot: bool,
}

/// How an invitation is authorised on acceptance.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
pub enum InvitationKind {
    /// Targets a known Agon user. Accepted by that user (the accepting request's
    /// user id must match `invited_user_id`); no secret needed.
    User(UserInvitation),
    /// Targets someone with no account. Whoever holds `invite_token` may accept
    /// and claim the external identity — the token is the credential.
    Token(TokenInvitation),
}

#[derive(Object)]
pub struct UserInvitation {
    pub invited_user_id: String,
}

#[derive(Object)]
pub struct TokenInvitation {
    pub invite_token: String,
}

/// A reply to an invitation. Distinct from `InvitationStatus` (which includes
/// `pending`) because you can only respond accepted/declined.
#[derive(Enum, Debug)]
#[oai(rename_all = "snake_case")]
pub enum InvitationResponse {
    Accepted,
    Declined,
}

/// A standalone invitation together with what it is an invite *to*. Used by the
/// inbox and fetch-by-id views, where the context isn't otherwise known. The
/// invitation embedded in a team/match member omits this — the context is the
/// team/match being viewed.
#[derive(Object)]
pub struct InvitationDetail {
    pub invitation: Invitation,
    pub context: InvitationContext,
}

#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
pub enum InvitationContext {
    Match(InvitationMatchContext),
    Team(InvitationTeamContext),
    Tournament(InvitationTournamentContext),
}

#[derive(Object)]
pub struct InvitationTournamentContext {
    pub tournament_id: String,
    pub tournament_name: String,
}

#[derive(Object)]
pub struct InvitationMatchContext {
    pub match_id: String,
    pub match_name: String,
    /// Whether the match counts towards ratings — `Match.ranked`, here so an
    /// invitee can be told *before* accepting that playing it starts their
    /// rating in that sport (the by-token accept screen has nothing else to
    /// read it from).
    ///
    /// Read from the match whenever the response is built, never copied onto
    /// the invitation: the organiser can still switch a match to ranked after
    /// inviting people, until the flag locks, and a copy taken at invite time
    /// would then show "friendly" on a ranked match.
    pub ranked: bool,
    /// The ladder a ranked match rates into, e.g. `"tennis"`; `None` for a
    /// friendly. Same as `Match.rating_ladder`.
    pub rating_ladder: Option<String>,
}

#[derive(Object)]
pub struct InvitationTeamContext {
    pub team_id: String,
    pub team_name: String,
}

/// Invite people to a team or match. Agon users by id; external people by name
/// (the server mints a token invitation for each).
#[derive(Object)]
pub struct AddInvitationsInput {
    pub invited_user_ids: Vec<String>,
    pub invited_external_names: Vec<String>,
    /// (Match invitations only) the side to invite these people to. None invites
    /// them to the match without a side, to be chosen on acceptance. Ignored for
    /// team invitations.
    pub side_id: Option<String>,
    /// (Team invitations only) the role every invitee in this batch gets once
    /// accepted — `Admin` or `Member`, applied uniformly (invite some people as
    /// admin and others as member in one call by sending two calls). None
    /// defaults to `Member`. Ignored for match invitations.
    pub role: Option<AssignableTeamRole>,
    /// (Match invitations only) whether every invitee in this batch holds a
    /// roster slot while their invite is still pending, rather than only once
    /// they accept — e.g. a key player the organiser wants to count on before
    /// filling the rest of the roster. None defaults to `false` (today's
    /// behaviour: an invite reserves nothing until accepted). An admin invite
    /// that reserves a spot is uncapped, same as any other admin roster add —
    /// it can push a side/match over its usual cap. Ignored for team
    /// invitations, which have no capacity concept.
    pub reserve_spot: Option<bool>,
}

#[derive(Object)]
pub struct RespondToInvitationInput {
    pub response: InvitationResponse,
    /// (Match invitations only) the side the invitee is joining. Required when
    /// accepting a match invitation that was not already assigned a side;
    /// ignored otherwise.
    pub side_id: Option<String>,
}

#[derive(Object)]
pub struct RespondByTokenInput {
    pub invite_token: String,
    pub response: InvitationResponse,
    /// (Match invitations only) the side the invitee is joining. Required when
    /// accepting a match invitation that was not already assigned a side;
    /// ignored otherwise.
    pub side_id: Option<String>,
}

#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub enum InvitationStatus {
    Pending,
    Accepted,
    Declined,
}

/// A player's authority on a match — own type, deliberately not a reuse of
/// `TeamRole` (team and match roles may diverge over time). See
/// `MatchPlayer.role`.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub enum MatchPlayerRole {
    /// The match's owner — one at a time, transferable (`POST
    /// /matches/:id/transfer-ownership`, which demotes the outgoing owner to
    /// `Admin`). The playing creator gets this by default.
    Owner,
    /// Full authority over the match short of transferring ownership: manage
    /// `allow_unassigned`/side settings, mint or revoke join-links, invite
    /// people.
    Admin,
    /// Authority over just one side — not which side; see
    /// `MatchSide.side_admin_user_ids` for that. Can configure that side's
    /// own ringer settings and invite people to it, nothing match-wide.
    /// Doesn't require being a player on that side, or anywhere on the
    /// roster.
    SideAdmin,
    /// An ordinary roster member. Can still invite named people (any
    /// participant may), just not the more structural admin actions.
    Player,
}

/// A shareable, many-use join link for a match. Unlike a token `Invitation`
/// (single-use — pre-bound to one specific roster row), any number of
/// different people may join via the same link's token, bounded only by the
/// match's own capacity.
#[derive(Object)]
pub struct JoinLink {
    pub id: String,
    /// What the link joins: a match or a tournament.
    pub context: InvitationContext,
    pub token: String,
    /// Which side(s)/unassigned a match link may join. Absent for a
    /// tournament link.
    pub scope: Option<JoinLinkScope>,
    pub created_by_user_id: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Set once the link has been revoked — a revoked link can no longer be
    /// joined via (`POST /matches/:id/join` / the by-token lookup 404s).
    pub revoked_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Which side(s)/unassigned a join link may join — this link's own rule,
/// independent of any other link on the same match. `None` `side_ids` means
/// any of the match's sides is fine; `Some(vec![])` means none are (the link
/// only ever lands unassigned); `Some([id])` auto-assigns that one side (no
/// choice to make); `Some([...])` (2+) lets the joiner pick among just those.
/// `allow_unassigned` is this link's own preference for whether landing
/// unassigned is also on offer alongside whatever `side_ids` allows — always
/// capped by the match's own `Match.allow_unassigned`, so a link can only
/// ever be *more* restrictive than the match, never less.
#[derive(Object, Debug, Clone, Default)]
pub struct JoinLinkScope {
    pub side_ids: Option<Vec<String>>,
    #[oai(default = "true_default")]
    pub allow_unassigned: bool,
}

fn true_default() -> bool {
    true
}

#[derive(Object)]
pub struct CreateJoinLinkInput {
    pub scope: JoinLinkScope,
}

/// The public, unauthenticated preview of a join link — enough for a client
/// to render "Join Sunday 5-a-side (Team A) — 6/10 joined" before the viewer
/// signs in. Returned by `GET /join-links/by-token/:token`.
#[derive(Object)]
pub struct JoinLinkPreview {
    pub match_id: String,
    pub match_name: String,
    pub starts_at: chrono::DateTime<chrono::Utc>,
    pub scope: JoinLinkScope,
    pub total_player_count: u32,
    /// The match's derived overall cap (see `Match.allow_unassigned`'s doc
    /// comment for the unrelated unassigned-vs-capacity distinction).
    /// `None` = uncapped.
    pub max_players: Option<u32>,
    /// Whether joining means playing a ranked match — `Match.ranked`, here so
    /// the join screen can say that joining starts the viewer's rating in
    /// that sport before they sign in, not after they've joined.
    pub ranked: bool,
    /// The ladder a ranked match rates into; `None` for a friendly. Same as
    /// `Match.rating_ladder`.
    pub rating_ladder: Option<String>,
}

/// Join a match — via a join link's token, or (omitting `token`) by virtue of
/// team membership on a `team_join_enabled` side. `side_id` picks which side
/// to join; omit for unassigned, where the resolved join scope allows it.
#[derive(Object)]
pub struct JoinMatchInput {
    pub token: Option<String>,
    pub side_id: Option<String>,
}

#[derive(Object)]
pub struct TransferMatchOwnershipInput {
    /// The player (by stable player id, as seen on `MatchPlayer.member.id`)
    /// to hand the `Owner` role to. Must already be an accepted player.
    pub player_id: String,
}

/// Promote a player to admin, or demote an admin back to a plain player.
/// Can't be used to set or remove the `Owner` role — that only ever moves
/// via `POST /matches/:match_id/transfer-ownership`.
#[derive(Object)]
pub struct SetMatchPlayerRoleInput {
    pub role: MatchPlayerRole,
}

/// Who may join a match through its open-join policy
/// (`PUT /matches/:match_id/open-join`).
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub enum OpenJoinAudience {
    /// Individuals may join directly onto a side with ringers enabled, or
    /// unassigned.
    Individuals,
    /// A whole outside team may claim an unclaimed side.
    ///
    /// Not yet wired to a join path — stored so an organiser's choice
    /// survives until team claiming ships; setting it today has no effect
    /// beyond what `Individuals` already does.
    Teams,
    Both,
}

/// A match's open-join policy, flattening `dao::records::
/// OpenJoinPolicyRecord`/`SideOpenJoinPolicyRecord`'s `rules` into named
/// fields matching what an organiser actually configures (see
/// `OpenMatchSettings` in the design canvas) rather than exposing the
/// rule-list shape directly. Shared by the match-wide policy (`PUT
/// /matches/:match_id/open-join`) and a side's own policy (`PUT
/// /matches/:match_id/sides/:side_id/open-join`, under `per_side` scope) —
/// same fields either way, `max_open_spots` simply unused at the side level.
#[derive(Object)]
pub struct OpenJoinPolicyInput {
    pub audience: OpenJoinAudience,
    /// Minimum matches already played in this sport. `None` = no minimum.
    pub min_matches_played: Option<u32>,
    /// Ask-to-join first, with an admin approving each request, instead of
    /// seating an eligible candidate immediately. Omitted = `false` =
    /// today's instant join. Orthogonal to `audience`/the eligibility
    /// fields above: it adds a human decision for someone who already
    /// qualifies, it never relaxes who qualifies.
    #[oai(default)]
    pub requires_approval: bool,
    /// Cap on how many open arrivals this match accepts in total, below the
    /// match's own derived capacity if set. `None` = uncapped — open
    /// joining simply fills whatever raw capacity remains. Match-wide scope
    /// only — ignored (and not returned) for a side's own policy, which caps
    /// via `SideOpenJoinInput::max_open_spots` instead.
    pub max_open_spots: Option<u32>,
}

/// The policy as stored, returned by `PUT`/`GET /matches/:match_id/open-join`
/// under `match_wide` scope.
#[derive(Object)]
pub struct OpenJoinPolicy {
    pub audience: OpenJoinAudience,
    pub min_matches_played: Option<u32>,
    pub requires_approval: bool,
    pub max_open_spots: Option<u32>,
}

/// Whether a match's open-join policy applies to the whole match, or is
/// delegated to each side individually — `OpenJoinScopeInput::mode`.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub enum OpenJoinScopeKind {
    /// One policy for the whole match — today's shape. A side still needs
    /// its own `SideOpenJoinInput::enabled` flipped on to actually accept
    /// ringers; the match-wide policy only decides who's eligible and
    /// whether approval is required.
    MatchWide,
    /// No match-wide policy at all — each side sets its own policy via `PUT
    /// /matches/:match_id/sides/:side_id/open-join`. There's no "join
    /// unassigned" option under this scope: a joiner always has to pick one
    /// of the open sides.
    PerSide,
}

/// A match's open-join scope, set via `PUT /matches/:match_id/open-join`.
/// `policy` is required when `mode` is `match_wide` and ignored (should be
/// omitted) when `mode` is `per_side` — a `per_side` match carries no
/// match-level policy; each side's own policy is set separately via `PUT
/// /matches/:match_id/sides/:side_id/open-join`.
#[derive(Object)]
pub struct OpenJoinScopeInput {
    pub mode: OpenJoinScopeKind,
    pub policy: Option<OpenJoinPolicyInput>,
}

/// The scope as stored, returned by `PUT`/`GET /matches/:match_id/open-join`.
#[derive(Object)]
pub struct OpenJoinScope {
    pub mode: OpenJoinScopeKind,
    pub policy: Option<OpenJoinPolicy>,
}

/// A side's own open-join policy, under `per_side` scope — part of the
/// response from `PUT /matches/:match_id/sides/:side_id/open-join`. Same
/// shape as `OpenJoinPolicy` minus `max_open_spots`, which is a match-wide
/// concept; a side caps itself via `SideOpenJoinInput::max_open_spots`
/// instead.
#[derive(Object)]
pub struct SideOpenJoinPolicy {
    pub audience: OpenJoinAudience,
    pub min_matches_played: Option<u32>,
    pub requires_approval: bool,
}

/// Open or close one side to individual ringers, and optionally cap how many
/// it takes — `PUT /matches/:match_id/sides/:side_id/open-join`. Settable
/// independently of the match's own open-join scope (an organiser can
/// prepare a side's settings before opening the match, or after), but which
/// fields matter depends on that scope:
/// - Under `match_wide`: `enabled` toggles whether this side takes ringers
///   under the match-wide policy (the policy itself decides who's eligible).
///   `side_policy` is ignored.
/// - Under `per_side`: `side_policy` *is* this side's policy (`None` closes
///   the side to ringers); `enabled` is ignored.
#[derive(Object)]
pub struct SideOpenJoinInput {
    #[oai(default)]
    pub enabled: bool,
    pub side_policy: Option<OpenJoinPolicyInput>,
    /// Cap on this side's own arrivals, independent of the match-wide
    /// `OpenJoinPolicyInput::max_open_spots` (under `match_wide` scope).
    /// `None` = uncapped.
    pub max_open_spots: Option<u32>,
}

/// Request to join a match through its open-join policy, when that policy
/// requires approval (`OpenJoinPolicyInput::requires_approval`) —
/// `POST /matches/:match_id/join-requests`. When it doesn't, join directly
/// via `POST /matches/:match_id/join` instead.
#[derive(Object)]
pub struct JoinRequestInput {
    /// The side to request, if any — must have ringers enabled. Omit for
    /// unassigned.
    pub side_id: Option<String>,
}

/// The decision state of a join request.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub enum JoinRequestStatus {
    Pending,
    Approved,
    Declined,
}

/// A request to join a match through its open-join policy — see
/// `dao::records::MatchJoinRequestRecord`. Lighter than `MatchPlayer`, same
/// reasoning as `WaitlistEntry`: a request is always a real account.
#[derive(Object)]
pub struct JoinRequest {
    pub user_id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub side_id: Option<String>,
    pub requested_at: chrono::DateTime<chrono::Utc>,
    pub status: JoinRequestStatus,
    pub decided_at: Option<chrono::DateTime<chrono::Utc>>,
}
