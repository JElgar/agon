use crate::support::assertions::{assert_bad_request, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::matches::{
    create_match_input, invite_users, iso_offset_hours, match_between, side_id_for_user,
    simple_score,
};
use agon_client::ApiCall;
use agon_client::models;

#[tokio::test]
async fn creating_a_match_with_one_side_is_rejected() {
    let (config, _user) = new_user().await;
    let mut input = create_match_input("irrelevant");
    input.sides.truncate(1); // only one side
    input.invites.clear();
    let response = config.api().create_match(&input).result().await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "at least two sides",
    );
}

/// A side with no players is fine (recording a result against an opposition
/// whose roster you don't know) as long as it's identifiable some other way —
/// here, an explicit name. `create_match_input`'s side "b" already carries no
/// invites, so this only has to strip its name.
#[tokio::test]
async fn creating_a_match_with_an_unnamed_empty_side_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let mut input = create_match_input(&invitee.profile.id);
    input.sides[1].name = None; // side "b": no players, no team, now no name either
    let response = config.api().create_match(&input).result().await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "needs a name unless it has a team",
    );
}

/// The counterpart to the rejection above: an empty side with an explicit
/// name is accepted, and that name is what the side resolves to (no players
/// to fall back on, no team, so the custom name is the only source left).
#[tokio::test]
async fn creating_a_match_with_a_named_empty_side_succeeds() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let input = create_match_input(&invitee.profile.id); // side "b" is empty, named "Side B"
    let created = config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    // Response side order isn't creation order (sides sort by their generated
    // id), so find the empty one by roster rather than assuming an index.
    let side_b = created
        .sides
        .iter()
        .find(|s| {
            !created
                .players
                .iter()
                .any(|p| p.side_id.as_deref() == Some(s.id.as_str()))
        })
        .expect("one side has no players");
    assert_eq!(side_b.name.as_deref(), Some("Side B"));
}

/// Playing in your own match goes through `creator_side_client_id` (or the join
/// endpoint later), never an invite to yourself: a self-invite would sit pending
/// in the creator's own inbox and never count them as a player.
#[tokio::test]
async fn inviting_yourself_to_a_match_is_rejected() {
    let (config, user) = new_user().await;
    let (_other_config, other) = new_user().await;

    // At creation.
    let mut input = match_between("Self Invite", &[], &[&other.profile.id]);
    input.invites.push(invite_users("a", &[&user.profile.id]));
    assert_bad_request(config.api().create_match(&input).result().await);

    // On an existing match.
    let created = config
        .api()
        .create_match(&match_between(
            "Self Invite",
            &[&user.profile.id],
            &[&other.profile.id],
        ))
        .result()
        .await
        .expect("create match");
    assert_bad_request(
        config
            .api()
            .add_match_invitations(
                &created.id,
                &models::AddInvitationsInput {
                    reserve_spot: None,
                    invited_user_ids: vec![user.profile.id.clone()],
                    invited_external_names: vec![],
                    side_id: None,
                    role: None,
                },
            )
            .result()
            .await,
    );
}

/// Same rule, projected forward at edit time: a request that would both clear
/// a side's name *and* move its only player off it (leaving it with no
/// players and no name) is rejected, mirroring `create_match`'s check.
#[tokio::test]
async fn emptying_an_unnamed_side_via_side_assignments_is_rejected() {
    let (owner_config, owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let created = owner_config
        .api()
        .create_match(&match_between(
            "Test Match",
            &[&owner.profile.id],
            &[&invitee.profile.id],
        ))
        .result()
        .await
        .expect("create match");

    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = side_id_for_user(&created, &invitee.profile.id);
    let player_b_id = created
        .players
        .iter()
        .find_map(|p| match &p.member {
            models::Member::UserMember(u) if u.user_id == invitee.profile.id => Some(u.id.clone()),
            _ => None,
        })
        .expect("invitee player");

    let response = owner_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                side_names: Some(vec![models::UpdateMatchSideNameInput {
                    side_id: side_b.clone(),
                    name: None,
                }]),
                side_assignments: Some(vec![models::SetPlayerSideInput {
                    player_id: player_b_id,
                    side_id: Some(side_a),
                }]),
                ..Default::default()
            },
        )
        .result()
        .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "would have no players",
    );
}

#[tokio::test]
async fn scoring_an_unknown_side_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");
    let real_side = match_.sides[0].id.clone();

    // One real side, one bogus side id.
    let response = config
        .api()
        .update_match(
            &match_.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&real_side, "not-a-real-side", 6, 3)),
                ..Default::default()
            },
        )
        .result()
        .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "not part of this match",
    );
}

#[tokio::test]
async fn creating_a_scheduled_match_in_the_past_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    // No score => Scheduled. More than the 24h grace period in the past.
    let mut input = create_match_input(&invitee.profile.id);
    input.starts_at = iso_offset_hours(-25);

    let response = config.api().create_match(&input).result().await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "scheduled match's time can't be more than 24 hours in the past",
    );
}

#[tokio::test]
async fn creating_a_completed_match_in_the_future_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    // A score => Completed, so a future time is contradictory. The creator plays
    // on side "a" (required to submit a create-time score).
    let mut input = create_match_input(&invitee.profile.id);
    input.starts_at = iso_offset_hours(24);
    input.creator_side_client_id = Some("a".to_string());
    input.score = Some(simple_score("a", "b", 6, 3));
    input.winner_side_id = Some("a".to_string());

    let response = config.api().create_match(&input).result().await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "completed match's time must be in the past",
    );
}

#[tokio::test]
async fn creating_a_completed_match_in_the_past_succeeds() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    // A score with a past time is a valid already-played match.
    let mut input = create_match_input(&invitee.profile.id);
    input.starts_at = iso_offset_hours(-2);
    input.creator_side_client_id = Some("a".to_string());
    input.score = Some(simple_score("a", "b", 6, 3));
    input.winner_side_id = Some("a".to_string());

    let created = config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    assert!(matches!(created.status, models::MatchStatus::Completed));
}
