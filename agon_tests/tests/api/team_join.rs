use crate::support::assertions::assert_status_with_content;
use crate::support::auth::new_user;
use crate::support::joining::other_side_id;
use crate::support::matches::{create_match_input, iso_offset_hours, side_id_for_user};
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

/// Create a team under `owner_config` with `member` invited, then have
/// `member_config` accept — the two-step dance every team-self-join test
/// needs to get an *accepted* (not just invited) member onto the roster,
/// which is what `caller_team_membership`/self-join eligibility requires.
async fn team_with_accepted_member(
    owner_config: &Configuration,
    member_config: &Configuration,
    member_id: &str,
) -> models::Team {
    let team = teams_post(
        owner_config,
        models::CreateTeamInput {
            name: "Self-join FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![member_id.to_string()],
            invited_external_names: vec![],
            invited_role: None,
            sports: None,
            members_join_default: None,
        },
    )
    .await
    .expect("create team");

    let inbox = users_me_invitations_get(member_config, None, None, None)
        .await
        .expect("inbox");
    let detail = inbox
        .items
        .iter()
        .find(|i| {
            matches!(&*i.context, models::InvitationContext::Team(ctx) if ctx.team_id == team.id)
        })
        .expect("team invitation in inbox");
    invitations_invitation_id_respond_post(
        member_config,
        &detail.invitation.id,
        models::RespondToInvitationInput {
            response: models::InvitationResponse::Accepted,
            side_id: None,
        },
    )
    .await
    .expect("accept team invitation");

    team
}

/// A two-sided match with side "a" linked to `team_id` (self-join enabled)
/// and a plain, unlinked side "b" — the creator plays on side "b" so an
/// eligible team member joining side "a" is a genuinely different player.
fn team_joinable_match_input(team_id: &str) -> models::CreateMatchInput {
    models::CreateMatchInput {
        tournament_id: None,
        name: "Team Joinable Match".to_string(),
        description: "team self-join test".to_string(),
        match_type: models::MatchType::Tennis,
        starts_at: iso_offset_hours(24),
        location: None,
        sides: vec![
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "a".to_string(),
                team_id: Some(team_id.to_string()),
                name: None,
                colour: None,
                max_players: None,
                team_join_enabled: Some(true),
            },
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "b".to_string(),
                team_id: None,
                name: Some("Side B".to_string()),
                colour: Some("#2952D9".to_string()),
                max_players: None,
                team_join_enabled: None,
            },
        ],
        invites: vec![],
        creator_side_client_id: Some("b".to_string()),
        score: None,
        winner_side_id: None,
        header_photo_asset_ids: None,
        format: None,
        allow_unassigned: None,
        ranked: None,
    }
}

#[tokio::test]
async fn accepted_team_member_can_self_join_their_sides_side() {
    let (creator_config, _creator) = new_user().await;
    let (member_config, member) = new_user().await;
    let team = team_with_accepted_member(&creator_config, &member_config, &member.profile.id).await;

    let created = matches_post(&creator_config, team_joinable_match_input(&team.id))
        .await
        .expect("create match");
    let side_a = other_side_id(
        &created,
        side_id_for_user(&created, &_creator.profile.id).as_str(),
    );

    // The match page would show this before the member joins.
    let preview = matches_match_id_get(&member_config, &created.id)
        .await
        .expect("get match as the eligible member");
    assert_eq!(
        preview.viewer_team_join_side_ids,
        Some(vec![side_a.clone()])
    );

    let joined = matches_match_id_join_post(
        &member_config,
        &created.id,
        models::JoinMatchInput {
            token: None,
            side_id: None,
        },
    )
    .await
    .expect("self-serve join via team membership");
    assert_eq!(side_id_for_user(&joined, &member.profile.id), side_a);
    let player = joined
        .players
        .iter()
        .find(|p| matches!(&*p.member, models::Member::User(u) if u.user_id == member.profile.id))
        .unwrap();
    assert_eq!(player.role, models::MatchPlayerRole::Player);

    // Once joined, they're a participant — no longer offered team self-join.
    let after = matches_match_id_get(&member_config, &created.id)
        .await
        .expect("get match after joining");
    assert_eq!(after.viewer_team_join_side_ids, None);
}

#[tokio::test]
async fn a_stranger_cannot_self_join_via_team_membership() {
    let (creator_config, _creator) = new_user().await;
    let (owner_config, owner) = new_user().await;
    let (stranger_config, _stranger) = new_user().await;
    let team = team_with_accepted_member(&owner_config, &owner_config, &owner.profile.id).await;

    let created = matches_post(&creator_config, team_joinable_match_input(&team.id))
        .await
        .expect("create match");

    let preview = matches_match_id_get(&stranger_config, &created.id)
        .await
        .expect("get match as a stranger");
    assert_eq!(preview.viewer_team_join_side_ids, None);

    let rejected = matches_match_id_join_post(
        &stranger_config,
        &created.id,
        models::JoinMatchInput {
            token: None,
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(
        rejected,
        reqwest::StatusCode::BAD_REQUEST,
        "not eligible to join",
    );
}

/// A non-playing organiser (`creator_side_client_id: None`, same shape as a
/// series occurrence's organiser) still holds `Owner` authority but has no
/// roster row. If they're themselves an accepted member of a team-linked
/// side, they should see and be able to use team self-join just like any
/// other eligible member — `viewer_role` being `Some` must not hide this
/// (regression for the "owner of their own match can't join" bug).
#[tokio::test]
async fn non_playing_owner_can_self_join_via_their_own_team_membership() {
    let (creator_config, creator) = new_user().await;
    let team =
        team_with_accepted_member(&creator_config, &creator_config, &creator.profile.id).await;

    let created = matches_post(
        &creator_config,
        models::CreateMatchInput {
            tournament_id: None,
            name: "Owner Self-Join".to_string(),
            description: "".to_string(),
            match_type: models::MatchType::Tennis,
            starts_at: iso_offset_hours(24),
            location: None,
            sides: vec![
                models::CreateMatchSideInput {
                    tournament_squad: None,
                    client_id: "a".to_string(),
                    team_id: Some(team.id.clone()),
                    name: None,
                    colour: None,
                    max_players: None,
                    team_join_enabled: Some(true),
                },
                models::CreateMatchSideInput {
                    tournament_squad: None,
                    client_id: "b".to_string(),
                    team_id: None,
                    name: Some("Side B".to_string()),
                    colour: Some("#2952D9".to_string()),
                    max_players: None,
                    team_join_enabled: None,
                },
            ],
            invites: vec![],
            creator_side_client_id: None,
            score: None,
            winner_side_id: None,
            header_photo_asset_ids: None,
            format: None,
            allow_unassigned: None,
            ranked: None,
        },
    )
    .await
    .expect("create match");
    let side_a = created
        .sides
        .iter()
        .find(|s| s.team_id.as_deref() == Some(team.id.as_str()))
        .expect("side a")
        .id
        .clone();

    let preview = matches_match_id_get(&creator_config, &created.id)
        .await
        .expect("get match as the non-playing owner");
    assert_eq!(preview.viewer_role, Some(models::MatchPlayerRole::Owner));
    assert_eq!(
        preview.viewer_team_join_side_ids,
        Some(vec![side_a.clone()])
    );

    let joined = matches_match_id_join_post(
        &creator_config,
        &created.id,
        models::JoinMatchInput {
            token: None,
            side_id: None,
        },
    )
    .await
    .expect("owner self-joins via their own team membership");
    assert_eq!(side_id_for_user(&joined, &creator.profile.id), side_a);
}

#[tokio::test]
async fn team_self_join_requires_the_sides_own_opt_in() {
    let (creator_config, _creator) = new_user().await;
    let (member_config, member) = new_user().await;
    let team = team_with_accepted_member(&creator_config, &member_config, &member.profile.id).await;

    // Same shape as `team_joinable_match_input`, but side "a" never opts in.
    let created = matches_post(
        &creator_config,
        models::CreateMatchInput {
            tournament_id: None,
            name: "No Self-Join".to_string(),
            description: "".to_string(),
            match_type: models::MatchType::Tennis,
            starts_at: iso_offset_hours(24),
            location: None,
            sides: vec![
                models::CreateMatchSideInput {
                    tournament_squad: None,
                    client_id: "a".to_string(),
                    team_id: Some(team.id.clone()),
                    name: None,
                    colour: None,
                    max_players: None,
                    team_join_enabled: None,
                },
                models::CreateMatchSideInput {
                    tournament_squad: None,
                    client_id: "b".to_string(),
                    team_id: None,
                    name: Some("Side B".to_string()),
                    colour: Some("#2952D9".to_string()),
                    max_players: None,
                    team_join_enabled: None,
                },
            ],
            invites: vec![],
            creator_side_client_id: Some("b".to_string()),
            score: None,
            winner_side_id: None,
            header_photo_asset_ids: None,
            format: None,
            allow_unassigned: None,
            ranked: None,
        },
    )
    .await
    .expect("create match");

    let rejected = matches_match_id_join_post(
        &member_config,
        &created.id,
        models::JoinMatchInput {
            token: None,
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(
        rejected,
        reqwest::StatusCode::BAD_REQUEST,
        "not eligible to join",
    );
}

/// An intra-squad match — both sides linked to the same team, both opted
/// into self-join — lets an eligible member pick either side, or land
/// unassigned (the `resolve_join_target` fix this whole redesign was for).
#[tokio::test]
async fn team_self_join_on_an_intra_squad_match_offers_a_pick_or_unassigned() {
    let (creator_config, _creator) = new_user().await;
    let (member_config, member) = new_user().await;
    let team = team_with_accepted_member(&creator_config, &member_config, &member.profile.id).await;

    let created = matches_post(
        &creator_config,
        models::CreateMatchInput {
            tournament_id: None,
            name: "Intra-squad Self-Join".to_string(),
            description: "".to_string(),
            match_type: models::MatchType::Tennis,
            starts_at: iso_offset_hours(24),
            location: None,
            sides: vec![
                models::CreateMatchSideInput {
                    tournament_squad: None,
                    client_id: "a".to_string(),
                    team_id: Some(team.id.clone()),
                    name: Some("Side A".to_string()),
                    colour: None,
                    max_players: None,
                    team_join_enabled: Some(true),
                },
                models::CreateMatchSideInput {
                    tournament_squad: None,
                    client_id: "b".to_string(),
                    team_id: Some(team.id.clone()),
                    name: Some("Side B".to_string()),
                    colour: None,
                    max_players: None,
                    team_join_enabled: Some(true),
                },
            ],
            invites: vec![],
            creator_side_client_id: None,
            score: None,
            winner_side_id: None,
            header_photo_asset_ids: None,
            format: None,
            allow_unassigned: None,
            ranked: None,
        },
    )
    .await
    .expect("create match");

    let preview = matches_match_id_get(&member_config, &created.id)
        .await
        .expect("get match as the eligible member");
    let mut eligible = preview
        .viewer_team_join_side_ids
        .expect("eligible for both sides");
    eligible.sort();
    let mut side_ids: Vec<String> = created.sides.iter().map(|s| s.id.clone()).collect();
    side_ids.sort();
    assert_eq!(eligible, side_ids);

    // No side requested: lands unassigned (the match's own default allows it).
    let joined = matches_match_id_join_post(
        &member_config,
        &created.id,
        models::JoinMatchInput {
            token: None,
            side_id: None,
        },
    )
    .await
    .expect("join unassigned via team membership");
    assert_eq!(
        joined
            .players
            .iter()
            .find(
                |p| matches!(&*p.member, models::Member::User(u) if u.user_id == member.profile.id)
            )
            .unwrap()
            .side_id,
        None
    );
}

/// A creator who doesn't play (`creator_side_client_id: None`, as
/// `create_match_input` always builds) still gets `Owner` authority over the
/// match — via an entry in the match's `authority` map, not a roster row.
/// They never appear in `players`, and `viewer_role` reports `Owner` directly
/// (not `None`, which would hide the edit affordance client-side — see
/// `agon_ui`'s `members.ts::myMatchRole`), so the server and client agree
/// without the client needing to know the authority map exists.
#[tokio::test]
async fn a_non_playing_creator_owns_the_match_without_a_roster_row() {
    let (config, creator) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&config, create_match_input(&invitee.profile.id))
        .await
        .expect("create match");

    assert_eq!(created.viewer_role, Some(models::MatchPlayerRole::Owner));
    assert!(
        !created.players.iter().any(
            |p| matches!(&*p.member, models::Member::User(u) if u.user_id == creator.profile.id)
        ),
        "a non-playing creator must not get a roster row"
    );

    // Owner authority actually works: the creator can edit the match despite
    // never joining its roster.
    let updated = matches_match_id_patch(
        &config,
        &created.id,
        models::UpdateMatchInput {
            name: Some("Renamed By Non-Playing Owner".to_string()),
            ..Default::default()
        },
    )
    .await
    .expect("non-playing owner can edit");
    assert_eq!(updated.name, "Renamed By Non-Playing Owner");

    // A re-fetch by anyone else sees no trace of the organizer on the roster.
    let fetched = matches_match_id_get(&_invitee_config, &created.id)
        .await
        .expect("fetch as the invitee");
    assert!(
        !fetched.players.iter().any(
            |p| matches!(&*p.member, models::Member::User(u) if u.user_id == creator.profile.id)
        )
    );
}
