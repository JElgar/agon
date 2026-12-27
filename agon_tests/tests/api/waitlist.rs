use crate::support::assertions::{assert_forbidden, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::joining::{joinable_match_input, other_side_id, sides_scope};
use crate::support::matches::side_id_for_user;
use agon_client::ApiCall;
use agon_client::models;

/// A full side's `join` 409 carries a typed `kind`, not just a message —
/// `side_full`, distinct from `already_on_roster`, so a client can offer
/// "join the waiting list" without parsing prose.
#[tokio::test]
async fn joining_a_full_side_returns_a_typed_side_full_conflict() {
    let (owner_config, owner) = new_user().await;
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");

    let (first_config, _first) = new_user().await;
    first_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token.clone()),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("first join fills the side's only slot");

    let (second_config, _second) = new_user().await;
    let rejected = second_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await;
    match rejected {
        Err(agon_client::Error::Service {
            status: 409,
            error: conflict,
        }) => {
            assert_eq!(conflict.kind, models::ApiErrorKind::SideFull);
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
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");

    let (first_config, _first) = new_user().await;
    first_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token.clone()),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("first join fills the side's only slot");

    let (second_config, second) = new_user().await;
    let entry = second_config
        .api()
        .waitlist_join(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("waitlist join has no capacity check");
    assert_eq!(entry.user_id, second.profile.id);
    assert_eq!(entry.side_id.as_deref(), Some(side_b.as_str()));
    assert_eq!(entry.position, 1);

    let waitlist = owner_config
        .api()
        .get_waitlist(&created.id)
        .result()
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
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let (filler_config, _filler) = new_user().await;
    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");
    filler_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("fills side b's only slot");

    let (invitee_config, invitee) = new_user().await;
    let created_invites = owner_config
        .api()
        .add_match_invitations(
            &created.id,
            &models::AddInvitationsInput {
                reserve_spot: None,
                invited_user_ids: vec![invitee.profile.id.clone()],
                invited_external_names: vec![],
                side_id: Some(side_b.clone()),
                role: None,
            },
        )
        .result()
        .await
        .expect("invite onto the full side b");
    let invitation_id = created_invites.first().expect("one invitation").id.clone();

    let rejected = invitee_config
        .api()
        .respond_to_invitation(
            &invitation_id,
            &models::RespondToInvitationInput {
                response: models::InvitationResponse::Accepted,
                side_id: None,
            },
        )
        .result()
        .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "that side is full");

    let fetched = invitee_config
        .api()
        .get_invitation(&invitation_id)
        .result()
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
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let (filler_config, _filler) = new_user().await;
    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");
    filler_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("fills side b's only slot");

    let (invitee_config, invitee) = new_user().await;
    let created_invites = owner_config
        .api()
        .add_match_invitations(
            &created.id,
            &models::AddInvitationsInput {
                reserve_spot: None,
                invited_user_ids: vec![invitee.profile.id.clone()],
                invited_external_names: vec![],
                side_id: Some(side_b.clone()),
                role: None,
            },
        )
        .result()
        .await
        .expect("invite onto the full side b");
    let invitation_id = created_invites.first().expect("one invitation").id.clone();

    let entry = invitee_config
        .api()
        .waitlist_join(
            &created.id,
            &models::JoinMatchInput {
                token: None,
                side_id: None,
            },
        )
        .result()
        .await
        .expect("waitlist join accepts the pending invite");
    assert_eq!(entry.user_id, invitee.profile.id);
    assert_eq!(entry.side_id.as_deref(), Some(side_b.as_str()));

    let fetched = invitee_config
        .api()
        .get_invitation(&invitation_id)
        .result()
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
    let second_link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create a second join link");
    let rejected = third_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(second_link.token),
                side_id: None,
            },
        )
        .result()
        .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "side is full");
}

/// Move-in is admin-only.
#[tokio::test]
async fn only_a_match_admin_can_move_someone_in_off_the_waitlist() {
    let (owner_config, owner) = new_user().await;
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");
    let (waiter_config, waiter) = new_user().await;
    waiter_config
        .api()
        .waitlist_join(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("join the waitlist");

    let (bystander_config, _bystander) = new_user().await;
    assert_forbidden(
        bystander_config
            .api()
            .move_in_from_waitlist(&created.id, &waiter.profile.id)
            .result()
            .await,
    );
}

/// Moving someone in needs a free spot — a match admin can't move a
/// waitlisted player onto a side that's still full.
#[tokio::test]
async fn moving_someone_in_off_the_waitlist_needs_a_free_spot() {
    let (owner_config, owner) = new_user().await;
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");
    let (filler_config, _filler) = new_user().await;
    filler_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token.clone()),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("fills side b's only slot");

    let (waiter_config, waiter) = new_user().await;
    waiter_config
        .api()
        .waitlist_join(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("join the waitlist");

    let rejected = owner_config
        .api()
        .move_in_from_waitlist(&created.id, &waiter.profile.id)
        .result()
        .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "that side is full");
}

/// The happy path: once a spot frees up, a match admin moves a self-served
/// waitlist entry onto the real roster — it stops appearing on the waitlist
/// and starts appearing (and counting) on the side.
#[tokio::test]
async fn moving_a_waitlisted_player_in_once_a_spot_frees_up() {
    let (owner_config, owner) = new_user().await;
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");
    let (filler_config, _filler) = new_user().await;
    filler_config
        .api()
        .join_match(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token.clone()),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("fills side b's only slot");

    let (waiter_config, waiter) = new_user().await;
    waiter_config
        .api()
        .waitlist_join(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("join the waitlist");

    filler_config
        .api()
        .leave_match(&created.id)
        .result()
        .await
        .expect("filler leaves, freeing the spot");

    owner_config
        .api()
        .move_in_from_waitlist(&created.id, &waiter.profile.id)
        .result()
        .await
        .expect("move the waiter in");

    let waitlist = owner_config
        .api()
        .get_waitlist(&created.id)
        .result()
        .await
        .expect("list waitlist");
    assert!(waitlist.is_empty(), "moved-in player leaves the waitlist");

    let after = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(side_id_for_user(&after, &waiter.profile.id), side_b);
}

/// Leaving the waitlist removes the entry — the waiting player's own choice,
/// no admin needed.
#[tokio::test]
async fn leaving_the_waitlist_removes_the_entry() {
    let (owner_config, owner) = new_user().await;
    let created = owner_config
        .api()
        .create_match(&joinable_match_input(None, None, Some(1)))
        .result()
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = owner_config
        .api()
        .create_join_link(
            &created.id,
            &models::CreateJoinLinkInput {
                scope: sides_scope(vec![side_b.clone()]),
            },
        )
        .result()
        .await
        .expect("create join link");
    let (waiter_config, waiter) = new_user().await;
    waiter_config
        .api()
        .waitlist_join(
            &created.id,
            &models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .result()
        .await
        .expect("join the waitlist");

    waiter_config
        .api()
        .leave_waitlist(&created.id, &waiter.profile.id)
        .result()
        .await
        .expect("leave the waitlist");

    let waitlist = owner_config
        .api()
        .get_waitlist(&created.id)
        .result()
        .await
        .expect("list waitlist");
    assert!(waitlist.is_empty());
}
