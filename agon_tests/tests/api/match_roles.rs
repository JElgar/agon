use crate::support::assertions::{assert_status, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::joining::{any_side_scope, joinable_match_input, other_side_id};
use crate::support::matches::{player_id_for_user, side_id_for_user};
use openapi::apis::default_api::*;
use openapi::models;

#[tokio::test]
async fn a_self_served_participant_cannot_invite_or_manage_join_settings() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(any_side_scope()),
        },
    )
    .await
    .expect("create join link");
    let (participant_config, _participant) = new_user().await;
    matches_match_id_join_post(
        &participant_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: Some(other_side_id(&created, &side_a)),
        },
    )
    .await
    .expect("self-serve join");

    // An ordinary (Player-role) participant is read-only on the match: they
    // may not invite a named person, manage join links, or edit anything —
    // only a match admin (owner/admin) can. All admin-gated actions share
    // the same tier server-side (`caller_is_match_admin`).
    let (_invitee_config, invitee) = new_user().await;
    assert_status(
        matches_match_id_invitations_post(
            &participant_config,
            &created.id,
            models::AddInvitationsInput {
                reserve_spot: None,
                invited_user_ids: vec![invitee.profile.id],
                invited_external_names: vec![],
                side_id: None,
                role: None,
            },
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
    );
    assert_status(
        matches_match_id_join_links_post(
            &participant_config,
            &created.id,
            models::CreateJoinLinkInput {
                scope: Box::new(any_side_scope()),
            },
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
    );
    assert_status(
        matches_match_id_patch(
            &participant_config,
            &created.id,
            models::UpdateMatchInput {
                allow_unassigned: Some(false),
                ..Default::default()
            },
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
    );
    // A plain participant may not edit the match at all, not just its join
    // settings.
    assert_status_with_content(
        matches_match_id_patch(
            &participant_config,
            &created.id,
            models::UpdateMatchInput {
                name: Some("Hijacked name".to_string()),
                ..Default::default()
            },
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
        "only a match admin can edit this match",
    );

    // The one thing left to them: leaving.
    matches_match_id_leave_post(&participant_config, &created.id)
        .await
        .expect("a plain participant can leave");
}

/// Mirrors `member_and_admin_can_leave_but_owner_must_transfer_first` on the
/// team side: a plain player leaves outright, the owner is rejected until
/// they transfer ownership away, and the demoted former owner (now an admin)
/// can then leave like anyone else.
#[tokio::test]
async fn match_owner_must_transfer_ownership_before_leaving() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(any_side_scope()),
        },
    )
    .await
    .expect("create join link");

    let (player_config, player) = new_user().await;
    matches_match_id_join_post(
        &player_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: Some(other_side_id(&created, &side_a)),
        },
    )
    .await
    .expect("player self-serve joins");

    let (new_owner_config, new_owner) = new_user().await;
    let joined = matches_match_id_join_post(
        &new_owner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: Some(other_side_id(&created, &side_a)),
        },
    )
    .await
    .expect("second joiner self-serve joins");
    let new_owner_player_id = player_id_for_user(&joined, &new_owner.profile.id);

    // The plain player leaves on their own — no owner/admin action needed.
    matches_match_id_leave_post(&player_config, &created.id)
        .await
        .expect("player leaves");
    let after_player_leaves = matches_match_id_get(&owner_config, &created.id)
        .await
        .expect("get match");
    assert!(
        !after_player_leaves.players.iter().any(
            |p| matches!(&*p.member, models::Member::User(u) if u.user_id == player.profile.id)
        ),
        "the player is off the roster"
    );

    // The owner can't leave directly — the server rejects it with a specific
    // reason, and they're still on the roster afterward.
    assert_status_with_content(
        matches_match_id_leave_post(&owner_config, &created.id).await,
        reqwest::StatusCode::BAD_REQUEST,
        "transfer ownership",
    );

    // Transfer ownership to the other joiner — roles swap...
    matches_match_id_transfer_ownership_post(
        &owner_config,
        &created.id,
        models::TransferMatchOwnershipInput {
            player_id: new_owner_player_id,
        },
    )
    .await
    .expect("owner transfers ownership");

    // ...and now the former owner (just an admin) can leave like anyone else.
    matches_match_id_leave_post(&owner_config, &created.id)
        .await
        .expect("former owner (now admin) leaves");
    let final_match = matches_match_id_get(&new_owner_config, &created.id)
        .await
        .expect("get match");
    assert!(
        !final_match.players.iter().any(
            |p| matches!(&*p.member, models::Member::User(u) if u.user_id == owner.profile.id)
        ),
        "the former owner is off the roster"
    );
    assert!(
        final_match.players.iter().any(
            |p| matches!(&*p.member, models::Member::User(u) if u.user_id == new_owner.profile.id)
        ),
        "the new owner is still on the roster"
    );
}

/// Transferring ownership demotes the outgoing owner to `Admin` (mirroring
/// team ownership transfer) rather than stripping their authority outright:
/// they keep managing join settings, just not transferring ownership again —
/// that's owner-only, not admin-accessible.
#[tokio::test]
async fn transferring_ownership_demotes_the_outgoing_owner_to_admin() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    assert_eq!(
        created
            .players
            .iter()
            .find(
                |p| matches!(&*p.member, models::Member::User(u) if u.user_id == owner.profile.id)
            )
            .unwrap()
            .role,
        models::MatchPlayerRole::Owner
    );

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(any_side_scope()),
        },
    )
    .await
    .expect("create join link");
    let (new_owner_config, new_owner) = new_user().await;
    let joined = matches_match_id_join_post(
        &new_owner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: Some(other_side_id(&created, &side_a)),
        },
    )
    .await
    .expect("self-serve join");
    let new_owner_player_id = player_id_for_user(&joined, &new_owner.profile.id);

    // Before the transfer, the new joiner (a plain Player) can't manage
    // join settings.
    assert_status(
        matches_match_id_patch(
            &new_owner_config,
            &created.id,
            models::UpdateMatchInput {
                allow_unassigned: Some(false),
                ..Default::default()
            },
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
    );

    matches_match_id_transfer_ownership_post(
        &owner_config,
        &created.id,
        models::TransferMatchOwnershipInput {
            player_id: new_owner_player_id,
        },
    )
    .await
    .expect("owner transfers ownership");

    let after_transfer = matches_match_id_get(&owner_config, &created.id)
        .await
        .expect("get match");
    let role_of = |m: &models::Match, uid: &str| -> models::MatchPlayerRole {
        m.players
            .iter()
            .find(|p| matches!(&*p.member, models::Member::User(u) if u.user_id == uid))
            .unwrap()
            .role
    };
    assert_eq!(
        role_of(&after_transfer, &new_owner.profile.id),
        models::MatchPlayerRole::Owner
    );
    assert_eq!(
        role_of(&after_transfer, &owner.profile.id),
        models::MatchPlayerRole::Admin,
        "the outgoing owner is demoted to admin, not stripped of authority"
    );

    // The new owner can now manage join settings...
    matches_match_id_patch(
        &new_owner_config,
        &created.id,
        models::UpdateMatchInput {
            allow_unassigned: Some(true),
            ..Default::default()
        },
    )
    .await
    .expect("new owner can manage join settings");

    // ...and so can the demoted former owner, now an admin.
    matches_match_id_patch(
        &owner_config,
        &created.id,
        models::UpdateMatchInput {
            allow_unassigned: Some(true),
            ..Default::default()
        },
    )
    .await
    .expect("the demoted owner's new Admin role still manages join settings");

    // But transferring ownership again is owner-only — the (now-Admin)
    // original owner can no longer do it themselves.
    let former_owner_player_id = player_id_for_user(&after_transfer, &owner.profile.id);
    assert_status(
        matches_match_id_transfer_ownership_post(
            &owner_config,
            &created.id,
            models::TransferMatchOwnershipInput {
                player_id: former_owner_player_id,
            },
        )
        .await,
        reqwest::StatusCode::FORBIDDEN,
    );
}
