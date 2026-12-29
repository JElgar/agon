use crate::support::assertions::{
    assert_bad_request, assert_not_found, assert_status_with_content,
};
use crate::support::auth::new_user;
use crate::support::joining::{any_side_scope, joinable_match_input, other_side_id, sides_scope};
use crate::support::matches::{create_match_input, side_id_for_user};
use openapi::apis::default_api::*;
use openapi::models;

/// A join-link scope allowing any of the match's sides, but never unassigned
/// (also capped by the match — see `any_side_scope`).
fn side_required_scope() -> models::JoinLinkScope {
    models::JoinLinkScope {
        side_ids: None,
        allow_unassigned: Some(false),
    }
}

/// A join-link scope that only ever lands unassigned.
fn unassigned_scope() -> models::JoinLinkScope {
    models::JoinLinkScope {
        side_ids: Some(vec![]),
        allow_unassigned: Some(true),
    }
}

#[tokio::test]
async fn join_link_scoped_to_one_side_assigns_it_directly() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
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

    let (_joiner_config, joiner) = new_user().await;
    let joined = matches_match_id_join_post(
        &_joiner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await
    .expect("join via single-side link");

    assert_eq!(side_id_for_user(&joined, &joiner.profile.id), side_b);
    let player = joined
        .players
        .iter()
        .find(|p| matches!(&*p.member, models::Member::User(u) if u.user_id == joiner.profile.id))
        .unwrap();
    assert_eq!(player.role, models::MatchPlayerRole::Player);
}

/// Using the same join link again once already on the roster is rejected —
/// this is what the join-link landing page checks `viewer_role` for, to skip
/// straight to the match instead of re-showing the invite screen.
#[tokio::test]
async fn joining_a_match_twice_via_the_same_link_is_rejected() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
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

    let (joiner_config, joiner) = new_user().await;
    let joined = matches_match_id_join_post(
        &joiner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await
    .expect("join via single-side link");
    // `viewer_role` is the match-authority concept (Owner/Admin/SideAdmin) —
    // see `caller_match_authority_role`'s doc comment — so it's `None` for a
    // plain joined player; the roster membership below is what this test
    // actually cares about.
    assert_eq!(joined.viewer_role, None);
    assert!(
        joined.players.iter().any(
            |p| matches!(&*p.member, models::Member::User(u) if u.user_id == joiner.profile.id)
        ),
        "joiner is on the roster after joining"
    );
    let roster_size = joined.players.len();

    // Same joiner, same link, again — rejected as a conflict rather than
    // adding a second roster entry.
    let rejected = matches_match_id_join_post(
        &joiner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(
        rejected,
        reqwest::StatusCode::CONFLICT,
        "already on this match's roster",
    );

    // Roster unaffected by the rejected retry.
    let after = matches_match_id_get(&joiner_config, &created.id)
        .await
        .expect("get match after the rejected retry");
    assert_eq!(after.players.len(), roster_size);
    assert_eq!(
        after
            .players
            .iter()
            .filter(
                |p| matches!(&*p.member, models::Member::User(u) if u.user_id == joiner.profile.id)
            )
            .count(),
        1
    );
}

#[tokio::test]
async fn join_link_scoped_to_one_side_rejects_the_other() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![other_side_id(&created, &side_a)])),
        },
    )
    .await
    .expect("create join link");

    let (joiner_config, _joiner) = new_user().await;
    let response = matches_match_id_join_post(
        &joiner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: Some(side_a),
        },
    )
    .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "isn't joinable this way",
    );
}

/// The match's own `allow_unassigned` is a ceiling every link is capped by —
/// a link that says "any side, or unassigned" still can't actually land
/// anyone unassigned if the match disallows it outright. Side selection
/// itself is unaffected: an explicit pick still works normally.
#[tokio::test]
async fn match_disallowing_unassigned_caps_a_links_own_setting() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(Some(false), None, None))
        .await
        .expect("create match");
    assert!(!created.allow_unassigned);
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let general_link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(any_side_scope()),
        },
    )
    .await
    .expect("create general join link");

    // No side requested: rejected — the match's allow_unassigned=false caps
    // the link's own allow_unassigned=true down to false.
    let (joiner_a_config, _joiner_a) = new_user().await;
    let rejected = matches_match_id_join_post(
        &joiner_a_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(general_link.token.clone()),
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(
        rejected,
        reqwest::StatusCode::BAD_REQUEST,
        "choose a side to join",
    );

    // An explicit side pick still works — the cap only affects landing
    // unassigned, not side selection.
    let (joiner_b_config, joiner_b) = new_user().await;
    let joined = matches_match_id_join_post(
        &joiner_b_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(general_link.token),
            side_id: Some(side_b.clone()),
        },
    )
    .await
    .expect("join with an explicit side despite the match-wide cap");
    assert_eq!(side_id_for_user(&joined, &joiner_b.profile.id), side_b);
}

#[tokio::test]
async fn link_requiring_a_side_rejects_an_unassigned_join() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(side_required_scope()),
        },
    )
    .await
    .expect("create join link");

    let (no_side_config, _no_side) = new_user().await;
    let rejected = matches_match_id_join_post(
        &no_side_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(
        rejected,
        reqwest::StatusCode::BAD_REQUEST,
        "choose a side to join",
    );

    let (with_side_config, with_side) = new_user().await;
    let joined = matches_match_id_join_post(
        &with_side_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: Some(side_b.clone()),
        },
    )
    .await
    .expect("join with an explicit side");
    assert_eq!(side_id_for_user(&joined, &with_side.profile.id), side_b);
}

#[tokio::test]
async fn side_capacity_is_enforced() {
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
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "side is full");
}

/// The overall cap is derived, not stored: with both sides capped at 1
/// (creator already filling side "a"), the match-wide cap is 2 — reached by
/// one more join anywhere (including unassigned), and enforced even though
/// no single side's own cap is what's being hit.
#[tokio::test]
async fn overall_capacity_is_derived_from_every_sides_cap() {
    let (owner_config, _owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, Some(1), Some(1)))
        .await
        .expect("create match");

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(unassigned_scope()),
        },
    )
    .await
    .expect("create unassigned join link");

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
    .expect("second overall player, exactly at the derived cap of 2");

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
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "match is full");
}

/// Leaving frees the spot: a side's count only ever went up before this was
/// fixed, so a side that read as full stayed that way forever, even once
/// the player who filled it left.
#[tokio::test]
async fn leaving_frees_the_spot_for_a_new_join() {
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
    let rejected = matches_match_id_join_post(
        &second_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token.clone()),
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "side is full");

    matches_match_id_leave_post(&first_config, &created.id)
        .await
        .expect("leaving frees the slot");

    let joined = matches_match_id_join_post(
        &second_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("the freed slot can now be joined");
    assert_eq!(side_id_for_user(&joined, &second.profile.id), side_b);
}

/// A declined invite never took a spot on `join`'s own capacity check, but
/// the bug this guards is in the *stored count*: before the fix, a side's
/// `player_count` counted every roster row including declined invitees, so
/// a decline kept the side reading full forever.
#[tokio::test]
async fn a_declined_invite_does_not_hold_a_spot() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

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
    .expect("invite onto side b");
    let invitation_id = created_invites.first().expect("one invitation").id.clone();

    invitations_invitation_id_respond_post(
        &invitee_config,
        &invitation_id,
        models::RespondToInvitationInput {
            response: models::InvitationResponse::Declined,
            side_id: None,
        },
    )
    .await
    .expect("decline");

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");

    let (joiner_config, joiner) = new_user().await;
    let joined = matches_match_id_join_post(
        &joiner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await
    .expect("side b's only slot is still free after the decline");
    assert_eq!(side_id_for_user(&joined, &joiner.profile.id), side_b);
}

/// Accepting an invite takes a spot — previously accept had no effect on the
/// counts at all, so a side capped at 1 could be joined again right after an
/// invitee accepted onto it.
#[tokio::test]
async fn accepting_an_invite_takes_the_last_spot_on_a_side() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, Some(1)))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);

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
    .expect("invite onto side b");
    let invitation_id = created_invites.first().expect("one invitation").id.clone();

    invitations_invitation_id_respond_post(
        &invitee_config,
        &invitation_id,
        models::RespondToInvitationInput {
            response: models::InvitationResponse::Accepted,
            side_id: None,
        },
    )
    .await
    .expect("accept");

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(sides_scope(vec![side_b.clone()])),
        },
    )
    .await
    .expect("create join link");

    let (joiner_config, _joiner) = new_user().await;
    let rejected = matches_match_id_join_post(
        &joiner_config,
        &created.id,
        models::JoinMatchInput {
            token: Some(link.token),
            side_id: None,
        },
    )
    .await;
    assert_status_with_content(rejected, reqwest::StatusCode::CONFLICT, "side is full");
}

#[tokio::test]
async fn revoked_join_link_cannot_be_used() {
    let (owner_config, _owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");

    let link = matches_match_id_join_links_post(
        &owner_config,
        &created.id,
        models::CreateJoinLinkInput {
            scope: Box::new(any_side_scope()),
        },
    )
    .await
    .expect("create join link");

    matches_match_id_join_links_join_link_id_delete(&owner_config, &created.id, &link.id)
        .await
        .expect("revoke join link");

    assert_not_found(join_links_by_token_token_get(&owner_config, &link.token).await);

    let (joiner_config, _joiner) = new_user().await;
    assert_not_found(
        matches_match_id_join_post(
            &joiner_config,
            &created.id,
            models::JoinMatchInput {
                token: Some(link.token),
                side_id: None,
            },
        )
        .await,
    );
}

#[tokio::test]
async fn create_join_link_validates_its_sides_scope() {
    let (owner_config, _owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");

    assert_bad_request(
        matches_match_id_join_links_post(
            &owner_config,
            &created.id,
            models::CreateJoinLinkInput {
                scope: Box::new(sides_scope(vec![])),
            },
        )
        .await,
    );
    assert_bad_request(
        matches_match_id_join_links_post(
            &owner_config,
            &created.id,
            models::CreateJoinLinkInput {
                scope: Box::new(sides_scope(vec!["not-a-real-side".to_string()])),
            },
        )
        .await,
    );
}

#[tokio::test]
async fn leaving_releases_both_public_caps_for_a_replacement() {
    let (owner, _) = new_user().await;
    let (_, invitee) = new_user().await;
    let m = matches_post(&owner, create_match_input(&invitee.profile.id))
        .await
        .unwrap();
    let side = &m.sides[1].id;
    matches_match_id_open_join_put(
        &owner,
        &m.id,
        models::OpenJoinScopeInput {
            mode: models::OpenJoinScopeKind::MatchWide,
            policy: Some(Box::new(models::OpenJoinPolicyInput {
                audience: models::OpenJoinAudience::Individuals,
                max_open_spots: Some(1),
                ..Default::default()
            })),
        },
    )
    .await
    .unwrap();
    matches_match_id_sides_side_id_open_join_put(
        &owner,
        &m.id,
        side,
        models::SideOpenJoinInput {
            enabled: Some(true),
            max_open_spots: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let (first, _) = new_user().await;
    let (next, _) = new_user().await;
    let join = models::JoinMatchInput {
        token: None,
        side_id: Some(side.clone()),
    };
    matches_match_id_join_post(&first, &m.id, join.clone())
        .await
        .unwrap();
    assert!(
        matches_match_id_join_post(&next, &m.id, join.clone())
            .await
            .is_err()
    );
    matches_match_id_leave_post(&first, &m.id).await.unwrap();
    matches_match_id_join_post(&next, &m.id, join)
        .await
        .expect("both public spots freed");
}

#[tokio::test]
async fn creating_a_join_link_with_the_same_scope_returns_the_existing_one() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, joinable_match_input(None, None, None))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = other_side_id(&created, &side_a);
    let create = |scope: models::JoinLinkScope| {
        matches_match_id_join_links_post(
            &owner_config,
            &created.id,
            models::CreateJoinLinkInput {
                scope: Box::new(scope),
            },
        )
    };

    let any = create(any_side_scope()).await.expect("create any link");
    let again = create(any_side_scope()).await.expect("create any link again");
    assert_eq!(any.id, again.id);

    // A different scope is its own link, and its side order doesn't matter.
    let both = create(sides_scope(vec![side_a.clone(), side_b.clone()]))
        .await
        .expect("create two-side link");
    assert_ne!(both.id, any.id);
    let both_again = create(sides_scope(vec![side_b, side_a]))
        .await
        .expect("create two-side link again");
    assert_eq!(both.id, both_again.id);

    // Once revoked, the same settings get a fresh link.
    matches_match_id_join_links_join_link_id_delete(&owner_config, &created.id, &any.id)
        .await
        .expect("revoke join link");
    let fresh = create(any_side_scope()).await.expect("create after revoke");
    assert_ne!(fresh.id, any.id);
}
