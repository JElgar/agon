//! Teams as match sides and tournament entrants: added straight away by one of
//! the team's own admins, otherwise invited, with the team's admins answering
//! from its invites inbox.

use crate::support::assertions::{assert_forbidden, assert_status, eventually};
use crate::support::auth::new_user;
use crate::support::matches::match_between;
use crate::support::teams::{all_team_members, membership_id_for};
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

async fn new_team(owner: &Configuration, name: &str, members: &[&str]) -> models::Team {
    let team = teams_post(
        owner,
        models::CreateTeamInput::new(name.to_string(), vec![], vec![]),
    )
    .await
    .expect("create team");
    if !members.is_empty() {
        teams_team_id_members_post(
            owner,
            &team.id,
            models::AddTeamMembersInput {
                user_ids: members.iter().map(|m| m.to_string()).collect(),
            },
        )
        .await
        .expect("add members");
    }
    team
}

async fn get_match(config: &Configuration, id: &str) -> models::Match {
    matches_match_id_get(config, id).await.expect("get match")
}

fn side<'a>(m: &'a models::Match, side_id: &str) -> &'a models::MatchSide {
    m.sides.iter().find(|s| s.id == side_id).expect("side")
}

async fn pending_invites(config: &Configuration, team_id: &str) -> Vec<models::TeamInvite> {
    teams_team_id_invites_get(config, team_id, Some(true), None, None)
        .await
        .expect("team invites")
        .items
}

fn teams_tournament_input() -> models::CreateTournamentInput {
    models::CreateTournamentInput::new(
        models::MatchType::Netball,
        "Club cup".to_string(),
        String::new(),
        models::TournamentFormat::Knockout,
        models::TournamentEntryAudience::Teams,
        2,
        crate::support::matches::iso_offset_hours(24),
        "Europe/London".to_string(),
        models::TournamentSeeding::Random,
    )
}

/// Creating a match with your own team links it; with someone else's team,
/// the side waits on an invite that the team's admin accepts.
#[tokio::test]
async fn creating_a_match_invites_a_team_you_dont_admin() {
    let (organiser, organiser_user) = new_user().await;
    let (captain, _) = new_user().await;
    let (player, player_user) = new_user().await;
    let own = new_team(&organiser, "Organiser FC", &[]).await;
    let theirs = new_team(&captain, "Captain FC", &[&player_user.profile.id]).await;

    let mut input = match_between("Cup tie", &[&organiser_user.profile.id], &[]);
    input.sides[0].team_id = Some(own.id.clone());
    input.sides[0].name = None;
    input.sides[0].colour = None;
    input.sides[1].team_id = Some(theirs.id.clone());
    input.sides[1].name = None;
    input.sides[1].colour = None;
    let created = matches_post(&organiser, input).await.expect("create match");

    let own_side = created
        .sides
        .iter()
        .find(|s| s.team_id.as_deref() == Some(own.id.as_str()))
        .expect("own team linked straight away");
    assert!(own_side.invited_team_id.is_none());
    let invited_side = created
        .sides
        .iter()
        .find(|s| s.invited_team_id.as_deref() == Some(theirs.id.as_str()))
        .expect("their team invited");
    assert!(invited_side.team_id.is_none());
    assert_eq!(invited_side.name.as_deref(), Some("Captain FC"));
    assert!(invited_side.colour.is_some());

    // Only the team's owner/admins see its inbox.
    assert_forbidden(teams_team_id_invites_get(&player, &theirs.id, None, None, None).await);
    assert_forbidden(teams_team_id_invites_get(&organiser, &theirs.id, None, None, None).await);
    let invites = pending_invites(&captain, &theirs.id).await;
    assert_eq!(invites.len(), 1);
    let invite = &invites[0];
    match &*invite.target {
        models::TeamInviteTarget::MatchSide(t) => {
            assert_eq!(t.match_id, created.id);
            assert_eq!(t.side_id, invited_side.id);
        }
        other => panic!("expected a match side invite, got {other:?}"),
    }
    let sent = matches_match_id_team_invites_get(&organiser, &created.id)
        .await
        .expect("match team invites");
    assert_eq!(sent.len(), 1);

    // The organiser can't answer for the team, and nor can a plain member.
    assert_forbidden(team_invites_invite_id_accept_post(&organiser, &invite.id).await);
    assert_forbidden(team_invites_invite_id_accept_post(&player, &invite.id).await);

    let accepted = team_invites_invite_id_accept_post(&captain, &invite.id)
        .await
        .expect("accept");
    assert_eq!(accepted.status, models::TeamInviteStatus::Accepted);
    assert!(pending_invites(&captain, &theirs.id).await.is_empty());
    let after = get_match(&organiser, &created.id).await;
    let s = side(&after, &invited_side.id);
    assert_eq!(s.team_id.as_deref(), Some(theirs.id.as_str()));
    assert!(s.invited_team_id.is_none());
    assert!(s.name.is_none(), "the team's own name takes over");
    assert!(s.colour.is_none());

    let res = team_invites_invite_id_accept_post(&captain, &invite.id).await;
    assert_status(res, reqwest::StatusCode::CONFLICT);
}

/// A team can be put on an existing match's side: straight away by its
/// admin, otherwise by invite. Declining or cancelling frees the side again.
#[tokio::test]
async fn a_team_can_be_put_on_an_existing_side() {
    let (organiser, organiser_user) = new_user().await;
    let (captain, _) = new_user().await;
    let (stranger, _) = new_user().await;
    let own = new_team(&organiser, "Organiser FC", &[]).await;
    let theirs = new_team(&captain, "Captain FC", &[]).await;
    let created = matches_post(
        &organiser,
        match_between("Friendly", &[&organiser_user.profile.id], &[]),
    )
    .await
    .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // Only a match admin can.
    assert_forbidden(
        matches_match_id_sides_side_id_team_put(
            &stranger,
            &created.id,
            &side_a,
            models::SetMatchSideTeamInput::new(own.id.clone()),
        )
        .await,
    );

    let added = matches_match_id_sides_side_id_team_put(
        &organiser,
        &created.id,
        &side_a,
        models::SetMatchSideTeamInput::new(own.id.clone()),
    )
    .await
    .expect("add own team");
    assert_eq!(added.outcome, models::TeamAddOutcome::Added);
    let m = get_match(&organiser, &created.id).await;
    assert_eq!(side(&m, &side_a).team_id.as_deref(), Some(own.id.as_str()));

    // A side that already has a team can't take another.
    let res = matches_match_id_sides_side_id_team_put(
        &organiser,
        &created.id,
        &side_a,
        models::SetMatchSideTeamInput::new(theirs.id.clone()),
    )
    .await;
    assert_status(res, reqwest::StatusCode::CONFLICT);

    let invited = matches_match_id_sides_side_id_team_put(
        &organiser,
        &created.id,
        &side_b,
        models::SetMatchSideTeamInput::new(theirs.id.clone()),
    )
    .await
    .expect("invite their team");
    assert_eq!(invited.outcome, models::TeamAddOutcome::Invited);
    let invite = invited.invite.expect("invite");
    let m = get_match(&organiser, &created.id).await;
    assert_eq!(
        side(&m, &side_b).invited_team_id.as_deref(),
        Some(theirs.id.as_str())
    );

    // Declined: the side is free again.
    let declined = team_invites_invite_id_decline_post(&captain, &invite.id)
        .await
        .expect("decline");
    assert_eq!(declined.status, models::TeamInviteStatus::Declined);
    let m = get_match(&organiser, &created.id).await;
    assert!(side(&m, &side_b).invited_team_id.is_none());
    assert!(side(&m, &side_b).team_id.is_none());

    // Invited again, then withdrawn by the organiser.
    let again = matches_match_id_sides_side_id_team_put(
        &organiser,
        &created.id,
        &side_b,
        models::SetMatchSideTeamInput::new(theirs.id.clone()),
    )
    .await
    .expect("invite again")
    .invite
    .expect("invite");
    assert_forbidden(team_invites_invite_id_cancel_post(&stranger, &again.id).await);
    let cancelled = team_invites_invite_id_cancel_post(&organiser, &again.id)
        .await
        .expect("cancel");
    assert_eq!(cancelled.status, models::TeamInviteStatus::Cancelled);
    let m = get_match(&organiser, &created.id).await;
    assert!(side(&m, &side_b).invited_team_id.is_none());
    assert_status(
        team_invites_invite_id_accept_post(&captain, &again.id).await,
        reqwest::StatusCode::CONFLICT,
    );

    // The whole history stays in the team's inbox.
    let all = teams_team_id_invites_get(&captain, &theirs.id, None, None, None)
        .await
        .expect("all invites")
        .items;
    assert_eq!(all.len(), 2);
}

/// A tournament enters a team its organiser admins straight away, and
/// invites any other; the team enters once one of its admins accepts.
#[tokio::test]
async fn a_tournament_invites_a_team_it_doesnt_admin() {
    let (organiser, _) = new_user().await;
    let (captain, _) = new_user().await;
    let (vice, vice_user) = new_user().await;
    let own = new_team(&organiser, "Organiser FC", &[]).await;
    let theirs = new_team(&captain, "Captain FC", &[&vice_user.profile.id]).await;
    // The vice-captain is promoted to admin, so can answer too.
    let members = all_team_members(&captain, &theirs.id).await;
    let vice_membership = membership_id_for(&members, &vice_user.profile.id).expect("vice");
    teams_team_id_members_member_id_patch(
        &captain,
        &theirs.id,
        &vice_membership,
        models::UpdateTeamMemberRoleInput {
            role: models::AssignableTeamRole::Admin,
        },
    )
    .await
    .expect("promote");

    let tournament = tournaments_post(&organiser, teams_tournament_input())
        .await
        .expect("create tournament");

    let added = tournaments_tournament_id_teams_post(
        &organiser,
        &tournament.id,
        models::AddTournamentTeamInput::new(own.id.clone()),
    )
    .await
    .expect("add own team");
    assert_eq!(added.outcome, models::TeamAddOutcome::Added);
    assert_eq!(added.entry.expect("entry").entrant_id, own.id);

    // Adding someone else's team as an entry directly is refused.
    assert_forbidden(
        tournaments_tournament_id_entries_post(
            &organiser,
            &tournament.id,
            models::AddTournamentEntryInput::new(theirs.id.clone()),
        )
        .await,
    );

    let invited = tournaments_tournament_id_teams_post(
        &organiser,
        &tournament.id,
        models::AddTournamentTeamInput::new(theirs.id.clone()),
    )
    .await
    .expect("invite their team");
    assert_eq!(invited.outcome, models::TeamAddOutcome::Invited);
    let invite = invited.invite.expect("invite");
    let res = tournaments_tournament_id_teams_post(
        &organiser,
        &tournament.id,
        models::AddTournamentTeamInput::new(theirs.id.clone()),
    )
    .await;
    assert_status(res, reqwest::StatusCode::CONFLICT);
    let sent = tournaments_tournament_id_team_invites_get(&organiser, &tournament.id)
        .await
        .expect("tournament team invites");
    assert_eq!(sent.len(), 1);

    let t = tournaments_tournament_id_get(&organiser, &tournament.id)
        .await
        .expect("get");
    assert_eq!(t.entry_count, 1, "an invite isn't an entry yet");

    // Every admin of the team is told about it.
    for config in [&captain, &vice] {
        let invite_id = invite.id.clone();
        eventually("team invite notification", || {
            let invite_id = invite_id.clone();
            async move {
                let page = notifications_get(config, None, None).await.ok()?;
                page.items.into_iter().find(|n| match &*n.kind {
                    models::NotificationKind::TeamEntryInvitation(t) => {
                        t.team_invite_id == invite_id
                    }
                    _ => false,
                })
            }
        })
        .await;
    }

    let accepted = team_invites_invite_id_accept_post(&vice, &invite.id)
        .await
        .expect("accept");
    assert_eq!(accepted.status, models::TeamInviteStatus::Accepted);
    let t = tournaments_tournament_id_get(&organiser, &tournament.id)
        .await
        .expect("get");
    assert_eq!(t.entry_count, 2);
    let entries = tournaments_tournament_id_entries_get(&organiser, &tournament.id, None, None)
        .await
        .expect("entries");
    assert!(entries.items.iter().any(|e| e.entrant_id == theirs.id));

    // Already entered: no second invite.
    let res = tournaments_tournament_id_teams_post(
        &organiser,
        &tournament.id,
        models::AddTournamentTeamInput::new(theirs.id.clone()),
    )
    .await;
    assert_status(res, reqwest::StatusCode::CONFLICT);
}
