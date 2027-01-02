//! Ownership, membership and administrative permissions.

use crate::mapping::dao_internal;
use agon_services_core::dao;
use poem::Result;

/// Direct additions and accepted invitees count as participants.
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

/// A pending roster entry can already say `admin`. Only direct additions and
/// accepted invitations confer team permissions.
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

fn caller_team_role<'a>(agg: &'a dao::team::TeamAggregate, uid: &str) -> Option<&'a str> {
    caller_team_membership(agg, uid).map(|m| m.role.as_str())
}

/// Only the owner can delete the team or transfer ownership.
pub(crate) fn caller_is_team_owner(agg: &dao::team::TeamAggregate, uid: &str) -> bool {
    caller_team_role(agg, uid) == Some("owner")
}

/// Owners and admins can edit the team and manage its roster.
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

/// Returns the caller’s roster entry if added directly or invited and accepted.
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

/// Use the same role for permission checks and `Match.viewer_role`.
/// For legacy matches, the creator defaults to owner unless explicitly listed.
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

/// Returns only the explicit side grant. Match admins can manage every side.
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

/// Match admins can manage any side. Side admins can manage only their own.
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

/// An explicit role takes precedence over the creator fallback.
pub(crate) fn caller_tournament_authority_role(
    tournament: &dao::records::TournamentRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    tournament.authority.get(uid).copied().or_else(|| {
        (tournament.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
    })
}

/// Team roles confer no tournament permissions.
pub(crate) fn caller_is_tournament_admin(
    tournament: &dao::records::TournamentRecord,
    uid: &str,
) -> bool {
    matches!(
        caller_tournament_authority_role(tournament, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    )
}

/// An explicit role takes precedence over the creator fallback.
fn caller_series_authority_role(
    series: &dao::records::SeriesRecord,
    uid: &str,
) -> Option<dao::records::MatchPlayerRole> {
    series.authority.get(uid).copied().or_else(|| {
        (series.created_by_user_id == uid).then_some(dao::records::MatchPlayerRole::Owner)
    })
}

/// Team roles confer no series permissions.
pub(crate) fn caller_is_series_admin(series: &dao::records::SeriesRecord, uid: &str) -> bool {
    matches!(
        caller_series_authority_role(series, uid),
        Some(dao::records::MatchPlayerRole::Owner) | Some(dao::records::MatchPlayerRole::Admin)
    )
}

pub(crate) fn caller_is_match_owner(agg: &dao::match_ops::MatchAggregate, uid: &str) -> bool {
    caller_match_authority_role(&agg.match_, uid) == Some(dao::records::MatchPlayerRole::Owner)
}

/// Match owners and admins can manage the match. So can owners and admins
/// of participating teams, even if they are outside the match roster.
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
