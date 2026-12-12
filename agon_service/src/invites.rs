//! Invitation acceptance, roster conflicts and membership records.

use crate::joining::full_reason;
use crate::mapping::{
    dao_internal, invitation_context_match_id, invitation_detail_from_record,
    invitation_from_record,
};
use crate::membership::{Invitation, InvitationDetail};
use crate::models::RosterConflictKind;
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;

/// Invite people to a team: each invitee gets both a pending roster slot
/// (with an embedded invitation, via `build_invited_team_member`) and a
/// standalone invitation — exactly like a match invite, so they show up
/// on the team's member list immediately and `Dao::accept_invitation_tx`
/// has a roster entry to link on acceptance. Shared by
/// `add_team_invitations` and `create_team`'s bundled initial invites.
pub(crate) async fn invite_to_team(
    dao: &dao::Dao,
    team_id: &str,
    team_name: &str,
    inviter_id: &str,
    invited_user_ids: &[String],
    invited_external_names: &[String],
    role: &str,
) -> Result<Vec<Invitation>> {
    let now = now_iso();
    let invitees = invited_user_ids
        .iter()
        .map(|u| (Some(u.clone()), None))
        .chain(
            invited_external_names
                .iter()
                .map(|n| (None, Some(n.clone()))),
        );

    let mut created = Vec::new();
    for (user_id, display_name) in invitees {
        let (member, invitation) = build_invited_team_member(
            team_id,
            team_name,
            inviter_id,
            user_id,
            display_name,
            role,
            &now,
        );
        dao.put_team_member(team_id, &member)
            .await
            .map_err(dao_internal)?;
        dao.create_invitation(&invitation)
            .await
            .map_err(dao_internal)?;
        created.push(invitation_from_record(&invitation));
    }
    Ok(created)
}

/// If `rec` is a pending match invitation and that match/side has no room,
/// the reason — checked before accepting, so a full match leaves the
/// invitation pending (same as `join_match`'s pre-check) rather than
/// accepting into an over-cap roster. `Ok(None)` for a team invitation (no
/// capacity concept) or a match with room.
async fn match_invite_full_reason(
    dao: &dao::Dao,
    rec: &dao::records::InvitationRecord,
) -> Result<Option<(RosterConflictKind, &'static str)>> {
    Ok(invited_match(dao, rec)
        .await?
        .and_then(|agg| invite_full_reason(&agg, rec)))
}

/// The match `rec` invites someone to, as it is now: `None` for a team
/// invitation, or for a match that's gone (`accept_invitation_tx` then
/// surfaces `NotFound`). Split out of [`match_invite_full_reason`] so that an
/// accept can make one read serve both its capacity check and its rating
/// consent, which has to judge the match's current `ranked`, not anything
/// copied onto the invitation.
pub(crate) async fn invited_match(
    dao: &dao::Dao,
    rec: &dao::records::InvitationRecord,
) -> Result<Option<dao::match_ops::MatchAggregate>> {
    let dao::records::InvitationContextRecord::Match { match_id, .. } = &rec.context else {
        return Ok(None);
    };
    dao.get_match(match_id).await.map_err(dao_internal)
}

/// [`match_invite_full_reason`] against an already-loaded `agg`: whether the
/// side `rec`'s roster row is on (or the match, if it has none) has room.
pub(crate) fn invite_full_reason(
    agg: &dao::match_ops::MatchAggregate,
    rec: &dao::records::InvitationRecord,
) -> Option<(RosterConflictKind, &'static str)> {
    let target = agg
        .players
        .iter()
        .find(|p| p.invitation.as_ref().is_some_and(|i| i.id == rec.id));
    // A reserving invite already holds its spot (it's counted in
    // `occupies_slot` from the moment it was sent) — accepting just confirms
    // a slot the invitee already has, never a new one, so there's nothing to
    // guard against here.
    if target.is_some_and(|p| p.invitation.as_ref().is_some_and(|i| i.reserve_spot)) {
        return None;
    }
    let target_side_id = target.and_then(|p| p.side_id.clone());
    full_reason(agg, target_side_id.as_deref())
}

/// What a `DaoError::Conflict` from `Dao::accept_invitation_tx` actually
/// means, resolved by re-reading rather than guessed. `respond_to_invitation`
/// and `respond_to_invitation_by_token` both pre-check capacity via
/// `match_invite_full_reason` before calling it, so a Conflict there is one
/// of two rare races: the invitation was revoked concurrently (re-read finds
/// it gone), or capacity closed in the same narrow window the transaction's
/// own cap guard caught (re-read finds the match/side full) — the same
/// split `join_match`'s atomic race-guard fallback uses.
pub(crate) enum AcceptConflictOutcome {
    NotFound,
    Conflict(RosterConflictKind, &'static str),
}

pub(crate) async fn reclassify_accept_conflict(
    dao: &dao::Dao,
    invitation_id: &str,
) -> Result<AcceptConflictOutcome> {
    let Some(rec) = dao
        .get_invitation(invitation_id)
        .await
        .map_err(dao_internal)?
    else {
        return Ok(AcceptConflictOutcome::NotFound);
    };
    let (kind, message) = match_invite_full_reason(dao, &rec)
        .await?
        .unwrap_or((RosterConflictKind::MatchFull, "this match is full"));
    Ok(AcceptConflictOutcome::Conflict(kind, message))
}

pub(crate) fn build_invited_player(
    match_id: &str,
    match_name: &str,
    invited_by_user_id: &str,
    side_id: Option<String>,
    user_id: Option<String>,
    display_name: Option<String>,
    reserve_spot: bool,
    now: &str,
) -> (
    dao::records::MatchPlayerRecord,
    dao::records::InvitationRecord,
) {
    let invitation_id = new_id();
    let player_id = new_id();

    let (kind, invited_user_id, invite_token) = match &user_id {
        Some(uid) => (
            dao::records::InvitationKindRecord::User {
                invited_user_id: uid.clone(),
            },
            Some(uid.clone()),
            None,
        ),
        None => {
            let token = new_id();
            (
                dao::records::InvitationKindRecord::Token {
                    invite_token: token.clone(),
                },
                None,
                Some(token),
            )
        }
    };

    let embedded = dao::records::EmbeddedInvitationRecord {
        id: invitation_id.clone(),
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_at: now.to_string(),
        responded_at: None,
        kind: kind.clone(),
        reserve_spot,
    };

    let player = dao::records::MatchPlayerRecord {
        player_id,
        user_id: user_id.clone(),
        display_name: display_name.clone(),
        side_id,
        is_member_of_team: None,
        invitation: Some(embedded),
        joined_via: None,
    };

    let invitation = dao::records::InvitationRecord {
        id: invitation_id,
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_user_id,
        invite_token,
        kind,
        context: dao::records::InvitationContextRecord::Match {
            match_id: match_id.to_string(),
            match_name: match_name.to_string(),
        },
        invited_at: now.to_string(),
        responded_at: None,
        reserve_spot,
    };

    (player, invitation)
}

/// Build a pending team-member roster slot together with its standalone
/// invitation, exactly the team-side counterpart of `build_invited_player`:
/// the member carries the invitation embedded (so it shows up on the team's
/// member list immediately, pre-accepted-looking as pending) while the
/// standalone `InvitationRecord` drives the inbox/notification and is what
/// `Dao::accept_invitation_tx` looks up by id to link the two. Shared by
/// `add_team_invitations` and `create_team`'s bundled initial invites.
fn build_invited_team_member(
    team_id: &str,
    team_name: &str,
    invited_by_user_id: &str,
    user_id: Option<String>,
    display_name: Option<String>,
    role: &str,
    now: &str,
) -> (
    dao::records::TeamMemberRecord,
    dao::records::InvitationRecord,
) {
    let invitation_id = new_id();
    let membership_id = new_id();

    let (kind, invited_user_id, invite_token) = match &user_id {
        Some(uid) => (
            dao::records::InvitationKindRecord::User {
                invited_user_id: uid.clone(),
            },
            Some(uid.clone()),
            None,
        ),
        None => {
            let token = new_id();
            (
                dao::records::InvitationKindRecord::Token {
                    invite_token: token.clone(),
                },
                None,
                Some(token),
            )
        }
    };

    let embedded = dao::records::EmbeddedInvitationRecord {
        id: invitation_id.clone(),
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_at: now.to_string(),
        responded_at: None,
        kind: kind.clone(),
        // Teams have no capacity concept — never reserves a spot.
        reserve_spot: false,
    };

    let member = dao::records::TeamMemberRecord {
        team_id: team_id.to_string(),
        membership_id,
        user_id: user_id.clone(),
        display_name: display_name.clone(),
        role: role.to_string(),
        invitation: Some(embedded),
        created_at: now.to_string(),
    };

    let invitation = dao::records::InvitationRecord {
        id: invitation_id,
        status: String::from("pending"),
        invited_by_user_id: invited_by_user_id.to_string(),
        invited_user_id,
        invite_token,
        kind,
        context: dao::records::InvitationContextRecord::Team {
            team_id: team_id.to_string(),
            team_name: team_name.to_string(),
        },
        invited_at: now.to_string(),
        responded_at: None,
        reserve_spot: false,
    };

    (member, invitation)
}

/// One standalone invitation as its API `InvitationDetail`, with a match
/// context resolved against the match's current record — see
/// `mapping::invitation_context_from_record` for why that is read at response
/// time. One extra read for a match invitation, none for a team invitation
/// (an empty batch sends no request).
pub(crate) async fn invitation_detail(
    dao: &dao::Dao,
    rec: &dao::records::InvitationRecord,
) -> Result<InvitationDetail> {
    let match_ids: Vec<String> = invitation_context_match_id(&rec.context)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let matches = dao
        .batch_get_match_metas(&match_ids)
        .await
        .map_err(dao_internal)?;
    Ok(invitation_detail_from_record(rec, &matches))
}
