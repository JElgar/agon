//! Ownership, membership and administrative permissions.

use crate::mapping::dao_internal;
use agon_services_core::dao;
use poem::Result;

/// Build a match player record plus the standalone invitation entity for one
/// invitee (an Agon user or an external). The player and invitation share the
/// invitation id/status; externals get a minted token.
/// Whether `uid` is a participant in the match — a player linked to this Agon
/// user who has either been added ad-hoc (no invitation) or accepted their
/// invitation. Pending/declined invitees are not participants. Drives who may
/// edit a match (its metadata, roster, and result).
pub(crate) fn caller_is_participant(
    players: &[dao::records::MatchPlayerRecord],
    uid: &str,
) -> bool {
    players.iter().any(|p| {
        p.user_id.as_deref() == Some(uid)
            && match &p.invitation {
                None => true,
                Some(inv) => inv.status == "accepted",
            }
    })
}

/// The caller's own membership on a team, if they're an accepted member —
/// `None` for a non-member or a pending (not yet accepted) invitee. Pending
/// invitees are deliberately excluded, mirroring `caller_is_participant`'s
/// match-side exclusion: their `role` is set (always `"member"` today) ahead
/// of acceptance, but that shouldn't grant any permission before they've
/// actually joined.
pub(crate) fn caller_team_membership<'a>(
    agg: &'a dao::team::TeamAggregate,
    uid: &str,
) -> Option<&'a dao::records::TeamMemberRecord> {
    agg.members.iter().find(|m| {
        m.user_id.as_deref() == Some(uid)
            && match &m.invitation {
                None => true,
                Some(inv) => inv.status == "accepted",
            }
    })
}

/// The caller's role on a team, if they're an accepted member — see
/// `caller_team_membership`.
fn caller_team_role<'a>(agg: &'a dao::team::TeamAggregate, uid: &str) -> Option<&'a str> {
    caller_team_membership(agg, uid).map(|m| m.role.as_str())
}

/// Whether the caller is the team's owner — the only role that can delete
/// the team or transfer ownership away from itself.
pub(crate) fn caller_is_team_owner(agg: &dao::team::TeamAggregate, uid: &str) -> bool {
    caller_team_role(agg, uid) == Some("owner")
}

/// Whether the caller can manage the team — edit its name/logo, add/remove/
/// invite members, and change another (non-owner) member's role: owner or
/// admin. Not delete-the-team, which is owner-only (see
/// `caller_is_team_owner`) — the one action admins can't also do.
pub(crate) fn caller_can_manage_team(agg: &dao::team::TeamAggregate, uid: &str) -> bool {
    // Any of the caller's accepted rows counts: an owner who also accepted an
    // invite to their own team has two.
    agg.members.iter().any(|m| {
        m.user_id.as_deref() == Some(uid)
            && m.invitation
                .as_ref()
                .is_none_or(|inv| inv.status == "accepted")
            && matches!(m.role.as_str(), "owner" | "admin")
    })
}

/// The caller's own roster row on the match, if they're an accepted player —
/// `None` for a non-player or a pending (not yet accepted) invitee. Mirrors
/// `caller_team_membership`'s same exclusion on the team side. Takes the
/// roster slice directly (like `caller_is_participant`), not a whole
/// `MatchAggregate` — the one lookup this API needs is a `user_id` match, so
/// any already-fetched roster works, including a match being created (no
/// aggregate exists yet — see `create_match`'s call site).
pub(crate) fn caller_match_membership<'a>(
    players: &'a [dao::records::MatchPlayerRecord],
    uid: &str,
) -> Option<&'a dao::records::MatchPlayerRecord> {
    players.iter().find(|p| {
        p.user_id.as_deref() == Some(uid)
            && match &p.invitation {
                None => true,
                Some(inv) => inv.status == "accepted",
            }
    })
}

/// The caller's authority on the match: a single lookup in
/// `MatchRecord::authority` (see that field's doc comment), falling back to
/// treating the caller as `Owner` when they're `created_by_user_id` and the
/// map has no entry for them at all — exactly the case of a match written
/// before `authority` existed. The one place this lookup is implemented;
/// both server-side authorization checks (`caller_is_match_owner`,
/// `caller_is_match_admin`) and `Match.viewer_role` (the client-facing
/// equivalent, set at each handler that returns a `Match` — see the
/// `match_from_records` call sites) go through this so the two can never
/// disagree.
pub(crate) fn caller_match_authority_role(
    match_: &dao::records::MatchRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    match_
        .authority
        .get(uid)
        .copied()
        .or_else(|| {
            (match_.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
        })
        .or_else(|| {
            caller_side_admin_side_id(match_, uid).map(|_| dao::records::MatchPlayerRole::SideAdmin)
        })
}

/// Which side, if any, `uid` holds `MatchPlayerRole::SideAdmin` over — see
/// `MatchRecord::side_authority`'s doc comment. Doesn't check match-wide
/// `Owner`/`Admin` authority, which supersedes this for every side anyway
/// (see `caller_can_manage_side`, the caller that matters for).
pub(crate) fn caller_side_admin_side_id<'a>(
    match_: &'a dao::records::MatchRecord,
    uid: &str,
) -> Option<&'a str> {
    match_
        .side_authority
        .iter()
        .find_map(|(side_id, user_ids)| {
            user_ids
                .iter()
                .any(|u| u == uid)
                .then_some(side_id.as_str())
        })
}

/// Whether `uid` may manage one side's own settings specifically (its
/// ringer settings, inviting people to it): full match-admin authority
/// (`caller_is_match_admin`, which covers every side), or a `side_authority`
/// grant naming this exact `side_id`.
pub(crate) async fn caller_can_manage_side(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    side_id: &str,
    uid: &str,
) -> Result<bool> {
    if caller_is_match_admin(dao, agg, uid).await? {
        return Ok(true);
    }
    Ok(caller_side_admin_side_id(&agg.match_, uid) == Some(side_id))
}

/// The caller's authority on a tournament — same lookup-with-creator-fallback
/// shape as `caller_match_authority_role`, over `TournamentRecord::authority`.
pub(crate) fn caller_tournament_authority_role(
    tournament: &dao::records::TournamentRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    tournament.authority.get(uid).copied().or_else(|| {
        (tournament.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
    })
}

/// Whether the caller may manage the tournament (add/withdraw entries,
/// start, cancel): `Owner`/`Admin` authority, no team-admin extension — a
/// narrower rule than `caller_is_match_admin`'s, since a tournament has no
/// sides of its own to delegate through.
pub(crate) fn caller_is_tournament_admin(
    tournament: &dao::records::TournamentRecord,
    uid: &str,
) -> bool {
    matches!(
        caller_tournament_authority_role(tournament, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    )
}

/// The caller's authority on a series — same lookup-with-creator-fallback
/// shape as `caller_tournament_authority_role`, over `SeriesRecord::authority`.
fn caller_series_authority_role(
    series: &dao::records::SeriesRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    series.authority.get(uid).copied().or_else(|| {
        (series.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
    })
}

/// Whether the caller may manage the series (pause/resume/end it, grant or
/// revoke another admin): `Owner`/`Admin` authority, same narrower rule as
/// `caller_is_tournament_admin` — a series has no sides of its own to
/// delegate through either.
pub(crate) fn caller_is_series_admin(series: &dao::records::SeriesRecord, uid: &str) -> bool {
    matches!(
        caller_series_authority_role(series, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    )
}

/// Whether the caller owns the match — see `caller_match_authority_role`.
pub(crate) fn caller_is_match_owner(agg: &dao::match_ops::MatchAggregate, uid: &str) -> bool {
    caller_match_authority_role(&agg.match_, uid) == Some(dao::records::MatchPlayerRole::Owner)
}

/// Whether `uid` may perform match-admin actions: editing the match (details,
/// format, roster, scores, status), inviting people, recording live events,
/// minting/revoking join-links, changing `join_policy`, changing a side's
/// `max_players`. An ordinary player is read-only on the match itself — the
/// only action left to them is `POST /matches/:match_id/leave`. True for
/// `Owner`/`Admin` authority (see `caller_match_authority_role`, which
/// already covers the `created_by_user_id` fallback), or an owner/admin of a
/// team that has a side on this match (so a team's admin can manage a game
/// their team is playing in even before joining the roster themselves — see
/// `caller_can_manage_team` for that same owner-or-admin rule on the team
/// side).
pub(crate) async fn caller_is_match_admin(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    uid: &str,
) -> Result<bool> {
    if matches!(
        caller_match_authority_role(&agg.match_, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    ) {
        return Ok(true);
    }
    let team_ids: std::collections::HashSet<&str> = agg
        .sides
        .iter()
        .filter_map(|s| s.team_id.as_deref())
        .collect();
    for team_id in team_ids {
        let Some(team) = dao.get_team(team_id).await.map_err(dao_internal)? else {
            continue;
        };
        if caller_can_manage_team(&team, uid) {
            return Ok(true);
        }
    }
    Ok(false)
}
