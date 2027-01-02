import type { components } from '@/types/api'

type Member = components['schemas']['Member']
type MatchPlayer = components['schemas']['MatchPlayer']
type MatchSide = components['schemas']['MatchSide']
type Match = components['schemas']['Match']
type FeedMatch = components['schemas']['FeedMatch']
type SearchMatch = components['schemas']['SearchMatch']
type Invitation = components['schemas']['Invitation']
type TeamMember = components['schemas']['TeamMember']
export type MatchPlayerRole = components['schemas']['MatchPlayerRole']
/** Name/avatar only, not the full `Member` shape — a side's `roster_preview`
 *  entry, or a resolved id in a cricket/football score's `players` map (see
 *  `CricketScore.players`'s backend doc comment). */
export type RosterPreviewPlayer = components['schemas']['RosterPreviewPlayer']
/** A cricket or football score's resolved-name lookup (`CricketScore.players`
 *  / `FootballScore.players`), keyed by match-scoped player id — what
 *  `playerNameFor` (both sports' versions) checks before falling back to
 *  scanning the match's full roster, which a feed/search card doesn't carry
 *  at all. */
export type ScorePlayers = Record<string, RosterPreviewPlayer>
// The generated `invitation.kind` type erases the discriminant (`Omit<…,"type">
// & unknown`), so `.type` won't narrow. Use the real union for token extraction.
type InvitationKind = components['schemas']['InvitationKind']

/**
 * Anything with an optional `players` list: a full `Match`, a locally-built
 * draft (e.g. `FootballScoreFields`' not-yet-created match), or one of the
 * trimmed shapes with no `players` field at all — a feed's `FeedMatch` (see
 * `known_participants`/`viewer_side_id`) or search/profile-activity's
 * `SearchMatch`.
 *
 * The `FeedMatch`/`SearchMatch` branches are listed explicitly (rather than
 * relying on `{ players?: ... }` alone) because TypeScript's weak-type check
 * rejects such an argument against an all-optional object type on its own:
 * it shares literally no properties with `{ players?: ... }`. Narrow with
 * `'players' in match`.
 */
type MatchLike = { players?: MatchPlayer[] } | FeedMatch | SearchMatch

/**
 * The bearer invite token for a member with a pending token-invitation, else
 * null. Only token-kind invitations (external people invited by name) carry a
 * shareable link; user-kind invites are accepted in-app by the target account.
 */
export function memberInviteToken(member: Member): string | null {
  const invitation = member.invitation
  if (!invitation || invitation.status !== 'pending') return null
  const kind = invitation.kind as InvitationKind
  return kind.type === 'Token' ? kind.invite_token : null
}

/**
 * Absolute invite-link URL for a token, matching the `/invite/:token` route.
 *
 * This is the plain SPA URL — not a separate "share" URL — so a link copied
 * from here is identical to one copied straight out of the browser's address
 * bar. Both unfurl the same way: `agon_ui/nginx.conf` recognizes a
 * link-preview crawler's user agent (WhatsApp/Slack/etc.) and transparently
 * proxies *any* app route to `agon_service`'s server-rendered `/share/...`
 * page instead of the SPA shell (see `agon_service/src/share.rs`) — a real
 * visitor's browser is never redirected or otherwise affected.
 */
export function inviteLink(token: string): string {
  return `${window.location.origin}/invite/${encodeURIComponent(token)}`
}

/** Absolute join-link URL for a token, matching the `/join/:token` route —
 *  `inviteLink`'s counterpart for a many-use `JoinLink` token rather than a
 *  single-use `Invitation` one. Same nginx-level unfurling. */
export function joinLink(token: string): string {
  return `${window.location.origin}/join/${encodeURIComponent(token)}`
}

/** Brief on-screen confirmation that a link was copied, for share actions
 *  that have no button of their own to show "Copied!" on. */
export function showCopiedNotice(message = 'Link copied') {
  const el = document.createElement('div')
  el.setAttribute('role', 'status')
  el.textContent = message
  el.className =
    'fixed bottom-24 left-1/2 z-[100] -translate-x-1/2 rounded-full bg-foreground px-4 py-2 text-sm font-semibold text-background shadow-lg'
  document.body.appendChild(el)
  setTimeout(() => el.remove(), 2000)
}

/** Absolute URL for a tournament join link's token, matching the
 *  `/join-tournament/:token` route. */
export function tournamentJoinLink(token: string): string {
  return `${window.location.origin}/join-tournament/${encodeURIComponent(token)}`
}

/**
 * Share `url` via the native share sheet where available, else copy it to
 * the clipboard, else fall back to a `prompt` so the user can copy it by
 * hand (e.g. clipboard blocked in an insecure context). Returns whether it
 * ended up on the clipboard — `CopyInviteButton` uses that to show its
 * transient "Copied!" state; a share-sheet or prompt completion doesn't need
 * one, since each already confirms itself.
 */
export async function shareOrCopyLink(url: string): Promise<boolean> {
  if (navigator.share) {
    try {
      await navigator.share({ title: 'Join me on Agon', url })
      return false
    } catch {
      // User dismissed the sheet, or share failed — fall through to copy.
    }
  }
  try {
    await navigator.clipboard.writeText(url)
    return true
  } catch {
    window.prompt('Copy this invite link:', url)
    return false
  }
}

/**
 * The viewer's own pending invitation to a match, if they've been invited (as a
 * known Agon user) and haven't yet responded — else null. Lets match views show
 * the viewer their invite and an accept/decline action, mirroring the inbox.
 * Only user-kind invites apply: the viewer is a signed-in account, matched by id.
 *
 * Also accepts a feed's `FeedMatch`, which never carries the full roster —
 * always `null` there, which is correct: an invitee has no feed row for a
 * match until they accept (see the server's fan-out doc comments), so a feed
 * card never has a pending invitation to show in the first place.
 */
export function myPendingInvitation(
  match: MatchLike,
  currentUserId: string | undefined,
): Invitation | null {
  const players = ('players' in match && match.players) || []
  return pendingInvitationFor(players, currentUserId)
}

/**
 * The viewer's own pending invitation to a team, if they've been invited (as
 * a known Agon user) and haven't yet responded — else null. Mirrors
 * `myPendingInvitation`'s match version, so a team's page can show the same
 * accept/decline entry point as a match's. Only sees pages of `GET
 * /teams/{team_id}/members` actually fetched so far (see `TeamPage`'s
 * `isAdmin` comment for the same caveat).
 */
export function myPendingTeamInvitation(
  members: TeamMember[],
  currentUserId: string | undefined,
): Invitation | null {
  return pendingInvitationFor(members, currentUserId)
}

/**
 * Shared scan behind `myPendingInvitation`/`myPendingTeamInvitation`: find the
 * viewer's own `{ member }` entry (a match player or team member — both wrap
 * the same `Member` union) and return its pending invitation, if any.
 */
function pendingInvitationFor(
  items: { member: Member }[],
  currentUserId: string | undefined,
): Invitation | null {
  if (!currentUserId) return null
  for (const item of items) {
    if (item.member.type !== 'User') continue
    if (item.member.user_id !== currentUserId) continue
    const invitation = item.member.invitation
    if (invitation && invitation.status === 'pending') return invitation
  }
  return null
}

/**
 * Return a copy of `match` with the given user's invitation marked with a new
 * status — used to optimistically reflect an accept/decline before the server
 * confirms, so the invite banner/badge update the instant the user clicks
 * (mirroring the feed's immediate-update behaviour). Leaves the match untouched
 * if the user has no matching player. Immutable: builds new player objects so
 * react-query change-detection re-renders consumers.
 */
export function withInvitationStatus(
  match: Match,
  userId: string,
  status: Invitation['status'],
): Match {
  return {
    ...match,
    players: match.players.map((player) => {
      if (player.member.type !== 'User') return player
      if (player.member.user_id !== userId) return player
      if (!player.member.invitation) return player
      return {
        ...player,
        member: {
          ...player.member,
          invitation: { ...player.member.invitation, status },
        },
      }
    }),
  }
}

/**
 * `withInvitationStatus`'s team-members counterpart, for one page's worth of
 * members. `GET /teams/{team_id}/members` is paginated (`useInfiniteQuery`),
 * so a caller updating the whole cached list maps this over every fetched
 * page. Leaves a member untouched if it isn't the given user's row.
 */
export function withTeamMemberInvitationStatus(
  members: TeamMember[],
  userId: string,
  status: Invitation['status'],
): TeamMember[] {
  return members.map((member) => {
    if (member.member.type !== 'User') return member
    if (member.member.user_id !== userId) return member
    if (!member.member.invitation) return member
    return {
      ...member,
      member: {
        ...member.member,
        invitation: { ...member.member.invitation, status },
      },
    }
  })
}

/**
 * Whether the viewer is a participant in the match — a linked player who was
 * either added ad-hoc (no invitation) or has accepted. Mirrors the server's
 * `caller_is_participant`. Editing the match, inviting others, and recording
 * the result are all gated to a match admin instead (see `canManageMatch`) —
 * a plain participant's own action is `POST /matches/:match_id/leave` (see
 * `LeaveMatchDialog`). Pending/declined invitees are not participants.
 *
 * Also accepts a feed's `FeedMatch` (see `myPendingInvitation`'s doc comment)
 * — always `false` there; check `FeedMatch.viewer_is_going` instead if you
 * need "is the viewer playing" from a feed card (NOT `viewer_side_id`, which
 * is `undefined`/`null` for a participant who hasn't been assigned a side).
 */
export function isParticipant(
  match: MatchLike,
  currentUserId: string | undefined,
): boolean {
  if (!currentUserId) return false
  const players = ('players' in match && match.players) || []
  return players.some((player) => {
    if (player.member.type !== 'User') return false
    if (player.member.user_id !== currentUserId) return false
    const invitation = player.member.invitation
    return !invitation || invitation.status === 'accepted'
  })
}

/**
 * The viewer's role on the match, if they're an accepted (or not-yet-invited,
 * i.e. added ad-hoc) player — else undefined. Reads the server-computed
 * `viewer_role` directly (resolved by `caller_match_role` off the same
 * aggregate the response was built from — see `Match.viewer_role`'s doc
 * comment) rather than re-deriving it by scanning `players` here too: the
 * server has already done the work, and re-scanning client-side risks
 * disagreeing with it (e.g. a permission check silently loosening if the two
 * ever drift).
 *
 * Takes a full `Match` specifically, not the wider `MatchLike` union
 * `isParticipant`/`mySideId` accept: `FeedMatch`/`SearchMatch` don't carry
 * `viewer_role` (or a roster to derive it from), so there's nothing this
 * could return for either — a feed card checking "is the viewer playing"
 * should use `FeedMatch.viewer_side_id` directly instead.
 */
export function myMatchRole(
  match: Match,
  currentUserId: string | undefined,
): MatchPlayerRole | undefined {
  if (!currentUserId) return undefined
  return match.viewer_role ?? undefined
}

/**
 * Whether the viewer may manage the match: edit its details/format/roster/
 * score/status (including cancelling it), invite people, record live
 * events, and the join-link tier — join-link creation/revocation,
 * `allow_unassigned`, per-side `max_players`/`team_join_enabled`. All of
 * these are gated to the same tier server-side (`caller_is_match_admin`) —
 * an ordinary player is read-only on the match itself; `POST
 * /matches/:match_id/leave` is the one action left to them (see
 * `LeaveMatchDialog`).
 *
 * Mirrors `caller_is_match_admin` minus the team-admin-bridge and
 * non-playing-creator fallback: neither is client-checkable (`Match` doesn't
 * expose `created_by_user_id` or the team roles behind a side's `team_id`),
 * so those stay server-enforced only — a viewer who qualifies solely via one
 * of those just won't see the button, the same gap `isParticipant` already
 * has for the equivalent server-side creator fallback.
 */
export function canManageMatch(
  match: Match,
  currentUserId: string | undefined,
): boolean {
  const role = myMatchRole(match, currentUserId)
  return role === 'owner' || role === 'admin'
}

/** Whether the viewer owns the match — see `MatchPlayerRole`'s doc comment. */
export function isMatchOwner(
  match: Match,
  currentUserId: string | undefined,
): boolean {
  return myMatchRole(match, currentUserId) === 'owner'
}

/**
 * The side, if any, the viewer holds `side_admin` authority over
 * (`MatchSide.side_admin_user_ids`) — doesn't require them to be a player on
 * it, or anywhere on the roster. A side admin may manage that one side's own
 * ringer settings and invite people to it (`caller_can_manage_side`
 * server-side), but — unlike `canManageMatch` — not the match's other
 * settings, and not who holds the role itself.
 */
export function mySideAdminSideId(
  match: Match,
  currentUserId: string | undefined,
): string | undefined {
  if (!currentUserId) return undefined
  return match.sides.find((s) => s.side_admin_user_ids.includes(currentUserId))?.id
}

/**
 * The side the viewer themselves plays on, if they're a participant — so
 * match views can put the viewer's own side on the left regardless of the
 * order the server happens to store `sides` in (see `orderSidesForViewer`).
 *
 * A feed's `FeedMatch` already resolves this server-side (`viewer_side_id`,
 * cheaper there than a roster scan — see its backend doc comment); a full
 * `Match` carries the roster to look it up directly, mirroring
 * `isParticipant`'s accepted/no-invitation check. `SearchMatch` has neither,
 * so this is always `undefined` there — search/profile-activity cards keep
 * the server's stored side order.
 */
export function mySideId(
  match: MatchLike,
  currentUserId: string | undefined,
): string | undefined {
  if (!currentUserId) return undefined
  if ('viewer_side_id' in match) return match.viewer_side_id ?? undefined
  const players = ('players' in match && match.players) || []
  for (const player of players) {
    if (player.member.type !== 'User') continue
    if (player.member.user_id !== currentUserId) continue
    const invitation = player.member.invitation
    if (invitation && invitation.status !== 'accepted') continue
    if (player.side_id) return player.side_id
  }
  return undefined
}

/**
 * `sides` reordered so the viewer's own side (`mySideId`) comes first —
 * "my team on the left" in the feed card and match detail score boxes.
 * Everything downstream (headline/score lookups, scorer columns, roster
 * columns) keys off side id rather than array position, so reordering here
 * is enough to flip the whole view. Falls back to the given order when the
 * viewer has no resolvable side (not a participant, not yet assigned, or a
 * `SearchMatch` with nothing to resolve from).
 */
export function orderSidesForViewer(
  sides: MatchSide[],
  viewerSideId: string | undefined,
): MatchSide[] {
  if (!viewerSideId) return sides
  const index = sides.findIndex((s) => s.id === viewerSideId)
  if (index <= 0) return sides
  const reordered = [...sides]
  const [mine] = reordered.splice(index, 1)
  reordered.unshift(mine)
  return reordered
}

/** The largest side cap at which a side with no team or name is shown by
 *  its players' names (mirrors the server's `has_roster_identity`, which
 *  requires a name on any bigger side with no team). */
export const ROSTER_IDENTITY_MAX_PLAYERS = 2

/** "Sam" for one player, "Sam & Alex" for two; `undefined` otherwise. */
export function rosterIdentityName(names: string[]): string | undefined {
  if (names.length === 1) return names[0]
  if (names.length === 2) return `${names[0]} & ${names[1]}`
  return undefined
}

/** Whether a cap is small enough for a side with no team to be shown by its
 *  players' names (what the forms go by, before there's a match to ask). */
export function isSmallSide(maxPlayers: number | null | undefined): boolean {
  return maxPlayers != null && maxPlayers <= ROSTER_IDENTITY_MAX_PLAYERS
}

/**
 * A side's display name. The API only returns the name the creator gave the
 * side, so the rest of the chain lives here. A side the server marks
 * `identified_by_players` shows its players' names. Otherwise: the custom name,
 * else the team's name ("Deleted team" if the team has gone). `undefined`
 * when none apply (a small side nobody has joined yet, say); callers pick
 * their own fallback.
 */
export function sideDisplayName(side: MatchSide | undefined): string | undefined {
  if (!side) return undefined
  if (side.identified_by_players) {
    const players = rosterIdentityName((side.roster_preview ?? []).map((p) => p.name))
    if (players) return players
  }
  const custom = side.name?.trim()
  if (custom) return custom
  const team = side.team_name?.trim()
  if (team) return team
  if (side.team_id) return 'Deleted team'
  return undefined
}

/**
 * The actual team a side is linked to, when that fact isn't already obvious
 * from its display name — i.e. `team_name` is set (see `MatchSide.team_name`'s
 * backend doc comment) and differs from the side's display name. `name` takes over as a
 * custom name (two sides sharing one club, told apart as "1st XI"/"2nd XI")
 * or a solo player's own name, either of which otherwise leaves no visible
 * trace of which team the side belongs to. `undefined` for an ad-hoc side, a
 * side whose linked team has since been deleted, or one already showing its
 * team's own name.
 */
export function sideTeamHint(side: MatchSide | undefined): string | undefined {
  const team = side?.team_name?.trim()
  if (!team) return undefined
  return team !== sideDisplayName(side) ? team : undefined
}

/** "4/10 players" (capped) or "4 players" (uncapped) — how a side's roster is
 *  filling up, shown in place of a score before a scheduled match has a
 *  result to show. `player_count` is always present (unlike `roster_preview`,
 *  which is capped) — see `MatchSide.player_count`'s backend doc comment. */
export function sidePlayerCountLabel(side: MatchSide | undefined): string {
  const count = side?.player_count ?? 0
  const cap = side?.max_players
  if (cap != null) return `${count}/${cap} players`
  return `${count} ${count === 1 ? 'player' : 'players'}`
}

/** A match capped at two players overall (squash, singles tennis, ...):
 *  everyone is on a side by definition, so there is nothing to choose
 *  between sides and nothing to rotate into a tournament. */
export function isHeadToHead(match: Match): boolean {
  const caps = match.sides.map((s) => s.max_players)
  return caps.length > 0 && caps.every((c) => c != null) && caps.reduce<number>((sum, c) => sum + (c ?? 0), 0) <= 2
}

/** "12/20 players" (capped) or "12 players" (uncapped) — the match's overall
 *  headcount, alongside the per-side counts from `sidePlayerCountLabel`.
 *  Unlike those, this counts everyone on the match (`match.players`),
 *  including anyone not yet assigned to a side — there's no per-side
 *  equivalent for the unassigned, so this is the only place their headcount
 *  shows at all. The cap only shows once every side has one set (there's no
 *  overall ceiling to report while any side is uncapped) — mirrors
 *  `Match.allow_unassigned`'s neighboring doc comment on the match's overall
 *  cap being the sum of its sides' caps. */
export function matchPlayerTotalLabel(match: Match): string {
  const count = match.players.length
  const caps = match.sides.map((s) => s.max_players)
  const cap = caps.every((c) => c != null)
    ? caps.reduce<number>((sum, c) => sum + (c ?? 0), 0)
    : undefined
  if (cap != null) return `${count}/${cap} players`
  return `${count} ${count === 1 ? 'player' : 'players'}`
}

/** The match's total headcount, from whichever field the given shape
 *  carries it in — `FeedMatch.total_player_count` (pre-aggregated) or a full
 *  `Match.players` roster to count directly. `undefined` for a `SearchMatch`,
 *  which carries neither. */
function matchTotalPlayerCount(match: Match | FeedMatch | SearchMatch): number | undefined {
  if ('total_player_count' in match) return match.total_player_count
  if ('players' in match) return match.players.length
  return undefined
}

/** Whether a scheduled match has anyone not yet assigned to a side. A side's
 *  own roster count (`sidePlayerCountLabel`) never includes the unassigned,
 *  so showing it per side alongside unassigned players can make a match
 *  look emptier than it is. `false` for a `SearchMatch` — it carries no
 *  overall headcount to compare against the sides' counts, so there's no
 *  way to tell. */
export function matchHasUnassignedPlayers(match: Match | FeedMatch | SearchMatch): boolean {
  const total = matchTotalPlayerCount(match)
  if (total == null) return false
  const assigned = match.sides.reduce((sum, s) => sum + s.player_count, 0)
  return total > assigned
}

/** "8 spots left" (or "1 spot left") — the match's remaining capacity
 *  overall, shown in place of the per-side counts once
 *  `matchHasUnassignedPlayers` is true. `undefined` when any side is still
 *  uncapped (no overall ceiling to report yet, same rule as
 *  `matchPlayerTotalLabel`) or the match carries no overall headcount
 *  (`SearchMatch`). */
export function matchSpotsLeftLabel(match: Match | FeedMatch | SearchMatch): string | undefined {
  const total = matchTotalPlayerCount(match)
  if (total == null) return undefined
  const caps = match.sides.map((s) => s.max_players)
  if (!caps.every((c) => c != null)) return undefined
  const cap = caps.reduce<number>((sum, c) => sum + (c ?? 0), 0)
  const left = Math.max(0, cap - total)
  return `${left} ${left === 1 ? 'spot' : 'spots'} left`
}

/**
 * Display name for a match player: a linked Agon user's name is hydrated onto
 * the member server-side, an external player carries a display name directly.
 */
export function memberName(member: Member): string {
  return member.type === 'External' ? member.display_name : member.name
}

/** Avatar image for a match player, if the linked Agon user has one set. */
export function memberAvatarUrl(member: Member): string | undefined {
  return member.type === 'User' ? member.avatar_url : undefined
}

/** Initials for an avatar, from a display name (e.g. "Sofia Lindqvist" → "SL"). */
export function initials(name: string | undefined | null): string {
  // Defensive: a missing name (e.g. a not-yet-hydrated profile) yields a neutral
  // placeholder rather than throwing — an avatar should never crash its page.
  const parts = (name ?? '').trim().split(/\s+/).filter(Boolean)
  if (parts.length === 0) return '?'
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase()
  return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase()
}

/** The players assigned to a given side. */
export function playersOnSide(
  players: MatchPlayer[],
  side: MatchSide,
): MatchPlayer[] {
  return players.filter((p) => p.side_id === side.id)
}

/** The stable member id for a player, used to key rows and match score events. */
export function playerId(player: MatchPlayer): string {
  return player.member.id
}

/**
 * Every player on this match whose invitation is still `pending` — invited
 * (by account or by name) but never accepted or declined. Used to nudge an
 * organiser to review/revoke stale invites before kickoff or a result is
 * published (`PendingInvitesNudge`), since an unanswered invite next to a
 * side that's clearly already been played without them is usually just
 * noise, not a real absence to chase up.
 */
export function pendingInvitees(match: Match): MatchPlayer[] {
  return match.players.filter((p) => p.member.invitation?.status === 'pending')
}

/** Native share sheet titled `title`, else copy the link (else show it to copy by hand). */
export async function shareLink(url: string, title: string): Promise<void> {
  if (navigator.share) {
    try {
      await navigator.share({ title, url })
      return
    } catch {
      // Dismissed or failed; fall through to copying.
    }
  }
  try {
    await navigator.clipboard.writeText(url)
    showCopiedNotice()
  } catch {
    window.prompt('Copy this link:', url)
  }
}
