use crate::support::assertions::{assert_forbidden, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::joining::{joinable_match_input, other_side_id, sides_scope};
use crate::support::matches::side_id_for_user;
use openapi::apis::default_api::*;
use openapi::models;

/// A full side's `join` 409 carries a typed `kind`, not just a message —
/// `side_full`, distinct from `already_on_roster`, so a client can offer
/// "join the waiting list" without parsing prose.
#[tokio::test]
async fn joining_a_full_side_returns_a_typed_side_full_conflict() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");

    let (first_config, _first) = new_user().await;
    matches_match_id_join_post(
        &first_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await
    .expect("first join fills the side's only slot");

    let (second_config, _second) = new_user().await;
    let rejected = matches_match_id_join_post(
        &second_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await;
    match rejected {
        Err(openapi::apis::Error::ResponseError(rc)) => {
            assert_eq!(rc.status, reqwest::StatusCode::CONFLICT);
            match rc.entity {
                Some(openapi::apis::default_api::MatchesMatchIdJoinPostError::Status409(
                    conflict,
                )) => {
                    assert_eq!(conflict.kind, models::RosterConflictKind::SideFull);
                }
                other => panic!("expected a typed SideFull conflict, got: {other:?}"),
            }
        }
        other => panic!("expected a 409 response error, got: {other:?}"),
    }
}

/// Self-served waitlist join: a side with no room can still be queued for —
/// `POST /matches/:match_id/waitlist/join` has no capacity check, unlike
/// `join`.
#[tokio::test]
async fn joining_a_full_sides_waitlist_succeeds() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");

    let (first_config, _first) = new_user().await;
    matches_match_id_join_post(
        &first_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await
    .expect("first join fills the side's only slot");

    let (second_config, second) = new_user().await;
    let entry = matches_match_id_waitlist_join_post(
        &second_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("waitlist join has no capacity check");
    assert_eq!(entry.user_id, second.profile.id);
    assert_eq!(entry.side_id.as_deref(), Some(side_b.as_str()));
    assert_eq!(entry.position, 1);

    let waitlist = matches_match_id_waitlist_get(&owner_config, &created.id)
        .await
        .expect("list waitlist");
    assert_eq!(waitlist.len(), 1);
    assert_eq!(waitlist[0].user_id, second.profile.id);
}

/// Accepting an invite into a full match now returns the same typed conflict
/// `join` does, and leaves the invitation pending — no auto-waitlisting.
#[tokio::test]
async fn accepting_an_invite_into_a_full_match_returns_a_conflict_and_stays_pending() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let (filler_config, _filler) = new_user().await;
    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");
    matches_match_id_join_post(
        &filler_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("fills side b's only slot");

    let (invitee_config, invitee) = new_user().await;
    let created_invites = matches_match_id_invitations_post(
        &owner_config,
        &created.id,
        models::AddInvitationsInput {
            reserve_spot: None,
            invited_user_ids: vec![invitee.profile.id.clone()],
            invited_external_names: vec![],
            side_id: Some(side_b.clone()),
            role: None,
        },
    )
    .await
    .expect("invite onto the full side b");
    let invitation_id = created_invites.first().expect("one invitation").id.clone();

    let rejected = invitations_invitation_id_respond_post(
        &invitee_config,
        &invitation_id,
        models::RespondToInvitationInput {
            response: models::InvitationResponse::Accepted,
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "that side is full");

    let fetched = invitations_invitation_id_get(&invitee_config, &invitation_id)
        .await
        .expect("get invitation");
    assert!(matches!(
        fetched.invitation.status,
        models::InvitationStatus::Pending
    ));
}

/// Joining the waitlist when the caller has a pending invitation to a full
/// match accepts that invitation and queues them in one step — the invite
/// isn't left dangling, and the invitee doesn't have to respond separately.
/// The now-accepted invitee has no roster row at all (their pending
/// placeholder is deleted, not linked — see
/// `Dao::accept_invitation_items`'s `onto_waitlist` branch), so they don't
/// occupy the spot: a fresh self-serve join into the same side still lands
/// on the waitlist's cap check as full, since the spot is still held by the
/// original filler, not double-counted by the invitee.
#[tokio::test]
async fn waitlist_join_accepts_a_pending_invitation_in_one_step() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let (filler_config, _filler) = new_user().await;
    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");
    matches_match_id_join_post(
        &filler_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("fills side b's only slot");

    let (invitee_config, invitee) = new_user().await;
    let created_invites = matches_match_id_invitations_post(
        &owner_config,
        &created.id,
        models::AddInvitationsInput {
            reserve_spot: None,
            invited_user_ids: vec![invitee.profile.id.clone()],
            invited_external_names: vec![],
            side_id: Some(side_b.clone()),
            role: None,
        },
    )
    .await
    .expect("invite onto the full side b");
    let invitation_id = created_invites.first().expect("one invitation").id.clone();

    let entry = matches_match_id_waitlist_join_post(
        &invitee_config,
        &created.id,
        models::JoinMatchInput {
            token: None,
            side_id: None,
        },
    )
    .await
    .expect("waitlist join accepts the pending invite");
    assert_eq!(entry.user_id, invitee.profile.id);
    assert_eq!(entry.side_id.as_deref(), Some(side_b.as_str()));

    let fetched = invitations_invitation_id_get(&invitee_config, &invitation_id)
        .await
        .expect("get invitation");
    assert!(matches!(
        fetched.invitation.status,
        models::InvitationStatus::Accepted
    ));

    // The invitee has no roster row (accepted onto the waitlist, not linked)
    // and so doesn't occupy the spot — the match still reads as full to a
    // brand new joiner.
    let (third_config, _third) = new_user().await;
    let second_link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create a second join link");
    let rejected = matches_match_id_join_post(
        &third_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(second_link.token),
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "side is full");
}

/// Move-in is admin-only.
#[tokio::test]
async fn only_a_match_admin_can_move_someone_in_off_the_waitlist() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");
    let (waiter_config, waiter) = new_user().await;
    matches_match_id_waitlist_join_post(
        &waiter_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("join the waitlist");

    let (bystander_config, _bystander) = new_user().await;
    assert_forbidden(
        matches_match_id_waitlist_user_id_move_in_post(
            &bystander_config,
            &created.id,
            &waiter.profile.id,
        )
        .await,
    );
}

/// Moving someone in needs a free spot — a match admin can't move a
/// waitlisted player onto a side that's still full.
#[tokio::test]
async fn moving_someone_in_off_the_waitlist_needs_a_free_spot() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");
    let (filler_config, _filler) = new_user().await;
    matches_match_id_join_post(
        &filler_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await
    .expect("fills side b's only slot");

    let (waiter_config, waiter) = new_user().await;
    matches_match_id_waitlist_join_post(
        &waiter_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("join the waitlist");

    let rejected = matches_match_id_waitlist_user_id_move_in_post(
        &owner_config,
        &created.id,
        &waiter.profile.id,
    )
    .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "that side is full");
}

/// The happy path: once a spot frees up, a match admin moves a self-served
/// waitlist entry onto the real roster — it stops appearing on the waitlist
/// and starts appearing (and counting) on the side.
#[tokio::test]
async fn moving_a_waitlisted_player_in_once_a_spot_frees_up() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");
    let (filler_config, _filler) = new_user().await;
    matches_match_id_join_post(
        &filler_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await
    .expect("fills side b's only slot");

    let (waiter_config, waiter) = new_user().await;
    matches_match_id_waitlist_join_post(
        &waiter_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("join the waitlist");

    matches_match_id_leave_post(&filler_config, &created.id)
        .await
        .expect("filler leaves, freeing the spot");

    matches_match_id_waitlist_user_id_move_in_post(&owner_config, &created.id, &waiter.profile.id)
        .await
        .expect("move the waiter in");

    let waitlist = matches_match_id_waitlist_get(&owner_config, &created.id)
        .await
        .expect("list waitlist");
    assert!(waitlist.is_empty(), "moved-in player leaves the waitlist");

    let after = matches_match_id_get(&owner_config, &created.id)
        .await
        .expect("get match");
    assert_eq!(side_id_for_user(&after, &waiter.profile.id), side_b);
}

/// Leaving the waitlist removes the entry — the waiting player's own choice,
/// no admin needed.
#[tokio::test]
async fn leaving_the_waitlist_removes_the_entry() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");
    let (waiter_config, waiter) = new_user().await;
    matches_match_id_waitlist_join_post(
        &waiter_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("join the waitlist");

    matches_match_id_waitlist_user_id_delete(&waiter_config, &created.id, &waiter.profile.id)
        .await
        .expect("leave the waitlist");

    let waitlist = matches_match_id_waitlist_get(&owner_config, &created.id)
        .await
        .expect("list waitlist");
    assert!(waitlist.is_empty());
}
