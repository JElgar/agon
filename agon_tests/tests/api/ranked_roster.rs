use crate::support::assertions::assert_status_with_content;
use crate::support::auth::new_user;
use crate::support::joining::{
    accept_invitation, any_side_scope, joinable_match_input, other_side_id, sides_scope,
};
use crate::support::matches::{invite_users, side_id_for_user};
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

fn ranked_joinable_match_input(side_b_max: Option<i32>) -> models::CreateMatchInput {
    let mut input = joinable_match_input(None, None, side_b_max);
    input.ranked = Some(true);
    input
}

/// A join link onto `match_id` scoped to `side_ids`, or to any side if `None`.
async fn join_link_for(
    config: &Configuration,
    match_id: &str,
    side_ids: Option<Vec<String>>,
) -> models::JoinLink {
    let scope = match side_ids {
        Some(ids) => sides_scope(ids),
        None => any_side_scope(),
    };
    matches_match_id_join_links_post(
        config,
        match_id,
        models::CreateJoinLinkInput {
            scope: Box::new(scope),
        },
    )
    .await
    .expect("create join link")
}

/// Join `match_id` through a link's `token`, or through team membership if
/// `None`.
async fn join_match(
    config: &Configuration,
    match_id: &str,
    token: Option<&str>,
) -> Result<models::Match, openapi::apis::Error<MatchesMatchIdJoinPostError>> {
    matches_match_id_join_post(
        config,
        match_id,
        models::JoinMatchInput {
            token: token.map(str::to_string),
            side_id: None,
        },
    )
    .await
}

/// Join `match_id`'s waitlist through a link's `token` (or, with `None`, a
/// pending invitation or team membership).
async fn join_waitlist(
    config: &Configuration,
    match_id: &str,
    token: Option<&str>,
) -> Result<models::WaitlistEntry, openapi::apis::Error<MatchesMatchIdWaitlistJoinPostError>> {
    matches_match_id_waitlist_join_post(
        config,
        match_id,
        models::JoinMatchInput {
            token: token.map(str::to_string),
            side_id: None,
        },
    )
    .await
}

/// Whether a linked user has a row on `match_`'s roster. A waitlisted player
/// doesn't: the waitlist is kept apart from the roster.
fn is_on_roster(match_: &models::Match, user_id: &str) -> bool {
    match_
        .players
        .iter()
        .any(|p| matches!(&*p.member, models::Member::User(u) if u.user_id == user_id))
}

/// The user ids on `match_id`'s waitlist, longest-waiting first.
async fn waitlisted_user_ids(config: &Configuration, match_id: &str) -> Vec<String> {
    matches_match_id_waitlist_get(config, match_id)
        .await
        .expect("list waitlist")
        .into_iter()
        .map(|entry| entry.user_id)
        .collect()
}

/// Every way into a ranked match is open to anybody with an account, first
/// time, no question asked and nothing to tick. This is the whole of the
/// change: creating one, joining by link and accepting an invitation to one
/// each used to be a 422 until the caller had agreed to be rated.
#[tokio::test]
async fn anybody_with_an_account_can_get_into_a_ranked_match() {
    let (config, _owner) = new_user().await;
    let (joiner_config, joiner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;

    let mut input = ranked_joinable_match_input(None);
    input.invites = vec![invite_users("a", &[&invitee.profile.id])];
    let created = matches_post(&config, input)
        .await
        .expect("a brand-new account creates a ranked match it plays in");

    accept_invitation(&invitee_config, &created.id)
        .await
        .expect("a brand-new account accepts an invitation to it");
    let link = join_link_for(&config, &created.id, None).await;
    join_match(&joiner_config, &created.id, Some(&link.token))
        .await
        .expect("a brand-new account joins it by link");

    let after = matches_match_id_get(&config, &created.id)
        .await
        .expect("get match");
    assert!(after.ranked);
    assert!(is_on_roster(&after, &joiner.profile.id));
    assert!(is_on_roster(&after, &invitee.profile.id));
}

/// Adding somebody to a ranked match without asking them is still refused for
/// a guest, and no longer refused for anyone else. A guest on a side can't be
/// rated at all — Weng-Lin sums a side's beliefs, so their part of the result
/// would be credited to their team-mates — which makes it a "this could never
/// be rated" rule rather than a consent one.
#[tokio::test]
async fn a_ranked_match_only_takes_added_players_with_an_account() {
    let (config, owner) = new_user().await;
    let (_friend_config, friend) = new_user().await;
    let created = matches_post(&config, ranked_joinable_match_input(None))
        .await
        .expect("create ranked match");
    let side_b = other_side_id(&created, &side_id_for_user(&created, &owner.profile.id));
    let add = |user_id: Option<String>, display_name: Option<String>| {
        matches_match_id_patch(
            &config,
            &created.id,
            models::UpdateMatchInput {
                added_players: Some(vec![models::AddMatchPlayerInput {
                    user_id,
                    display_name,
                    side_id: Some(side_b.clone()),
                    player_id: None,
                }]),
                ..Default::default()
            },
        )
    };

    assert_status_with_content(
        add(None, Some("Ringer".to_string())).await,
        reqwest::StatusCode::BAD_REQUEST,
        "without an Agon account",
    );
    let unchanged = matches_match_id_get(&config, &created.id)
        .await
        .expect("get match");
    assert_eq!(
        unchanged.players.len(),
        created.players.len(),
        "the refused add wrote no player"
    );

    let added = add(Some(friend.profile.id.clone()), None)
        .await
        .expect("a linked user is added directly, having agreed to nothing");
    assert!(is_on_roster(&added, &friend.profile.id));
}

/// `added_players` is judged against the `ranked` the request leaves the match
/// with, not the one it found. Switching to ranked and adding a guest in one
/// PATCH is refused whole (the match stays friendly); switching back to
/// friendly and adding one is fine, since the guest joins a friendly.
#[tokio::test]
async fn added_players_are_judged_against_the_ranked_flag_the_request_leaves() {
    let (config, owner) = new_user().await;
    let created = matches_post(&config, joinable_match_input(None, None, None))
        .await
        .expect("create a friendly");
    let side_b = other_side_id(&created, &side_id_for_user(&created, &owner.profile.id));
    let switch_and_add_guest = |ranked: bool| {
        matches_match_id_patch(
            &config,
            &created.id,
            models::UpdateMatchInput {
                ranked: Some(ranked),
                added_players: Some(vec![models::AddMatchPlayerInput {
                    user_id: None,
                    display_name: Some("Ringer".to_string()),
                    side_id: Some(side_b.clone()),
                    player_id: None,
                }]),
                ..Default::default()
            },
        )
    };

    assert_status_with_content(
        switch_and_add_guest(true).await,
        reqwest::StatusCode::BAD_REQUEST,
        "without an Agon account",
    );
    let refused = matches_match_id_get(&config, &created.id)
        .await
        .expect("get match");
    assert!(!refused.ranked, "the switch was refused along with the add");
    assert_eq!(refused.players.len(), created.players.len());

    let friendly = switch_and_add_guest(false)
        .await
        .expect("a friendly takes a guest");
    assert!(!friendly.ranked);
}

/// A match can only become ranked once everyone in a spot has an account,
/// which is the one thing left that would stop it rating. A pending invitee
/// doesn't count — they hold no spot — and the switch goes through once the
/// guest is gone.
#[tokio::test]
async fn switching_to_ranked_needs_everyone_in_a_spot_to_have_an_account() {
    let (owner_config, owner) = new_user().await;
    let (player_config, player) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let mut input = joinable_match_input(None, None, None);
    input.invites = vec![invite_users("a", &[&invitee.profile.id])];
    let created = matches_post(&owner_config, input)
        .await
        .expect("create a friendly");
    let side_b = other_side_id(&created, &side_id_for_user(&created, &owner.profile.id));
    let link = join_link_for(&owner_config, &created.id, Some(vec![side_b.clone()])).await;
    join_match(&player_config, &created.id, Some(&link.token))
        .await
        .expect("takes a spot on side b");

    let switch = || {
        matches_match_id_patch(
            &owner_config,
            &created.id,
            models::UpdateMatchInput {
                ranked: Some(true),
                ..Default::default()
            },
        )
    };

    let with_guest = matches_match_id_patch(
        &owner_config,
        &created.id,
        models::UpdateMatchInput {
            added_players: Some(vec![models::AddMatchPlayerInput {
                user_id: None,
                display_name: Some("Ringer".to_string()),
                side_id: Some(side_b),
                player_id: None,
            }]),
            ..Default::default()
        },
    )
    .await
    .expect("a friendly takes a guest");
    let guest_player_id = with_guest
        .players
        .iter()
        .find_map(|p| match &*p.member {
            models::Member::External(guest) => Some(guest.id.clone()),
            models::Member::User(_) => None,
        })
        .expect("the guest is on the roster");

    assert_status_with_content(
        switch().await,
        reqwest::StatusCode::BAD_REQUEST,
        "no Agon account",
    );
    assert!(
        !matches_match_id_get(&owner_config, &created.id)
            .await
            .expect("get match")
            .ranked,
        "the refusal left it friendly"
    );

    matches_match_id_patch(
        &owner_config,
        &created.id,
        models::UpdateMatchInput {
            removed_player_ids: Some(vec![guest_player_id]),
            ..Default::default()
        },
    )
    .await
    .expect("remove the guest");
    let ranked = switch().await.expect("now it can be rated");
    assert!(ranked.ranked);
    assert!(is_on_roster(&ranked, &player.profile.id));
    assert_eq!(
        invitation_status_for(&ranked, &invitee.profile.id),
        Some(&models::InvitationStatus::Pending),
        "a pending invitee holds no spot and blocks nothing"
    );
}

/// The status of `user_id`'s invitation as `match_` shows it, if they have one.
fn invitation_status_for<'a>(
    match_: &'a models::Match,
    user_id: &str,
) -> Option<&'a models::InvitationStatus> {
    match_.players.iter().find_map(|p| match &*p.member {
        models::Member::User(u) if u.user_id == user_id => {
            u.invitation.as_ref().map(|inv| &inv.status)
        }
        _ => None,
    })
}

/// Moving somebody in off a ranked match's waitlist asks nothing of them. It
/// used to check they had opted in, because an admin can't consent on
/// another player's behalf; nobody has to consent now, so the move-in is the
/// same on a ranked match as on any other.
#[tokio::test]
async fn a_waiting_player_is_moved_in_off_a_ranked_matchs_waitlist() {
    let (owner_config, owner) = new_user().await;
    let created = matches_post(&owner_config, ranked_joinable_match_input(Some(1)))
        .await
        .expect("create ranked match");
    let side_b = other_side_id(&created, &side_id_for_user(&created, &owner.profile.id));
    let link = join_link_for(&owner_config, &created.id, Some(vec![side_b.clone()])).await;
    let (filler_config, _filler) = new_user().await;
    join_match(&filler_config, &created.id, Some(&link.token))
        .await
        .expect("fills side b's only spot");
    let (waiter_config, waiter) = new_user().await;
    join_waitlist(&waiter_config, &created.id, Some(&link.token))
        .await
        .expect("onto the waitlist");
    matches_match_id_leave_post(&filler_config, &created.id)
        .await
        .expect("the filler leaves, freeing the spot");

    matches_match_id_waitlist_user_id_move_in_post(&owner_config, &created.id, &waiter.profile.id)
        .await
        .expect("move the waiter in");
    let after = matches_match_id_get(&owner_config, &created.id)
        .await
        .expect("get match");
    assert_eq!(side_id_for_user(&after, &waiter.profile.id), side_b);
    assert!(
        waitlisted_user_ids(&owner_config, &created.id)
            .await
            .is_empty()
    );
}
