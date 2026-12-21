use crate::support::assertions::eventually;
use crate::support::auth::new_user;
use crate::support::feed::{
    assert_match_absent_from_feed, assert_match_reaches_feed, feed_contains,
};
use crate::support::matches::{create_match_input, match_between};
use agon_client::ApiCall;
use agon_client::models;

/// A created match fans out into its participants' feeds. Exercises the full
/// async path: match write → DynamoDB stream → SQS → worker → Temporal
/// `FanOutMatch` workflow → `write_feed_items` → the match appears in the feed.
///
/// We assert on the *invitee's* feed: their player record carries `user_id` from
/// creation (before acceptance), so the fan-out audience includes them and the
/// match should surface without any further action. Eventual — polls until the
/// pipeline delivers, matching the other async tests.
#[tokio::test]
async fn creating_a_match_fans_out_to_a_participants_feed() {
    let (owner_config, _owner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;

    let created = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let found = eventually("match to fan out into the invitee's feed", || {
        let config = &invitee_config;
        let match_id = &created.id;
        async move {
            let page = config
                .api()
                .get_user_feed(None, None, None, None, None, None)
                .result()
                .await
                .ok()?;
            page.items
                .into_iter()
                .map(|models::FeedItem(item)| item)
                .find(|item| &item.id == match_id)
        }
    })
    .await;
    assert_eq!(found.id, created.id);
    assert_eq!(found.name, "Test Match");
}

/// A match that's been called off has nothing left to show, so it drops out
/// of the feed once cancelled even though it already fanned out.
#[tokio::test]
async fn cancelling_a_match_removes_it_from_the_feed() {
    let (owner_config, _owner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;

    let created = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    assert_match_reaches_feed(&invitee_config, &created.id, "invitee's feed").await;

    owner_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                status: Some(models::MatchStatus::Cancelled),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("cancel match");

    assert!(
        !feed_contains(&invitee_config, &created.id).await,
        "a cancelled match must not be in the feed"
    );
}

// ---------------------------------------------------------------------------
// Feed fan-out scenarios (multi-user end-to-end)
//
// The fan-out audience for a match is the deduplicated union of (see
// docs/async-design.md / agon_services_core `resolve_fanout_audience`):
//   - the participants themselves (players with a linked user id),
//   - every follower of each participating user,
//   - every follower of each involved team (a side with a team id),
//   - everyone holding Owner/Admin authority on the match, even when they
//     aren't themselves a player (a non-playing creator gets an implicit
//     Owner entry — see `MatchRecord::authority`'s doc comment).
// So a match lands in a viewer's feed iff they participate, follow a
// participant, follow an involved team, or hold authority over it. These
// tests drive that whole path through the real stream -> SQS -> worker ->
// feed pipeline and assert both the users who SHOULD receive the match and
// those who should NOT.
//
// Note on the creator's followers: the creator themselves is always in the
// audience (see above), but that doesn't fan out to their followers unless
// they're also a player (the creator plays via `match_between`) — a non-playing
// creator's followers are not in the audience.
// ---------------------------------------------------------------------------

/// The scenario from the ask: two users follow a third (the poster), the poster
/// creates a match against a fourth user, and a fifth user follows nobody.
///
/// Expected feed membership:
///   - poster (plays as the creator): yes
///   - opponent (participant): yes
///   - the poster's two followers: yes
///   - the unrelated fifth user (follows nobody involved): no
#[tokio::test]
async fn match_fans_out_to_poster_and_their_followers_but_not_strangers() {
    let (poster_config, poster) = new_user().await;
    let (opponent_config, opponent) = new_user().await;
    let (follower1_config, _follower1) = new_user().await;
    let (follower2_config, _follower2) = new_user().await;
    let (stranger_config, _stranger) = new_user().await;

    // follower1 and follower2 follow the poster; the stranger follows no one.
    follower1_config
        .api()
        .follow_user(&poster.profile.id)
        .result()
        .await
        .expect("follower1 follows poster");
    follower2_config
        .api()
        .follow_user(&poster.profile.id)
        .result()
        .await
        .expect("follower2 follows poster");

    // Poster creates a match, putting themselves on side "a" (playing makes
    // them a participant so their followers are fanned out to) and the opponent
    // on side "b".
    let created = poster_config
        .api()
        .create_match(&match_between(
            "Followers Feed Match",
            &[&poster.profile.id],
            &[&opponent.profile.id],
        ))
        .result()
        .await
        .expect("create match");

    // Everyone in the audience should eventually see it.
    assert_match_reaches_feed(&poster_config, &created.id, "poster's own feed").await;
    assert_match_reaches_feed(&opponent_config, &created.id, "opponent's feed").await;
    assert_match_reaches_feed(&follower1_config, &created.id, "follower1's feed").await;
    assert_match_reaches_feed(&follower2_config, &created.id, "follower2's feed").await;

    // The stranger follows nobody involved, so it must never reach their feed.
    // We only assert absence AFTER the fan-out has demonstrably completed (the
    // participants above have received it), so this isn't just racing the
    // pipeline.
    assert_match_absent_from_feed(&stranger_config, &created.id, "stranger's feed").await;
}

/// Fan-out is the union across *all* participants' followers, not just the
/// creator's: a user who follows the opponent (and not the poster) still
/// receives the match, while a user who follows neither does not.
#[tokio::test]
async fn match_fans_out_to_followers_of_any_participant() {
    let (poster_config, poster) = new_user().await;
    let (opponent_config, opponent) = new_user().await;
    let (opp_follower_config, _opp_follower) = new_user().await;
    let (unrelated_config, _unrelated) = new_user().await;

    // This follower follows the OPPONENT, not the poster.
    opp_follower_config
        .api()
        .follow_user(&opponent.profile.id)
        .result()
        .await
        .expect("follow opponent");

    let created = poster_config
        .api()
        .create_match(&match_between(
            "Union Fanout Match",
            &[&poster.profile.id],
            &[&opponent.profile.id],
        ))
        .result()
        .await
        .expect("create match");

    // The opponent's follower receives it (union of all participants' followers).
    assert_match_reaches_feed(&opp_follower_config, &created.id, "opponent-follower feed").await;
    // And the opponent themselves, as a participant.
    assert_match_reaches_feed(&opponent_config, &created.id, "opponent feed").await;
    // A user following neither participant does not.
    assert_match_absent_from_feed(&unrelated_config, &created.id, "unrelated feed").await;
}

/// Following the poster only feeds you their *future* matches, not ones created
/// before you followed — feed fan-out happens at creation time against the
/// then-current follower set. A late follower doesn't retroactively receive it.
#[tokio::test]
async fn following_after_a_match_is_created_does_not_backfill_the_feed() {
    let (poster_config, poster) = new_user().await;
    let (opponent_config, opponent) = new_user().await;
    let (late_follower_config, _late_follower) = new_user().await;

    // Match is created BEFORE the late follower follows.
    let created = poster_config
        .api()
        .create_match(&match_between(
            "Pre-Follow Match",
            &[&poster.profile.id],
            &[&opponent.profile.id],
        ))
        .result()
        .await
        .expect("create match");

    // Confirm fan-out completed by waiting for a participant to receive it.
    assert_match_reaches_feed(&opponent_config, &created.id, "opponent feed").await;

    // Now they follow the poster — after the fact.
    late_follower_config
        .api()
        .follow_user(&poster.profile.id)
        .result()
        .await
        .expect("late follow");

    // The already-created match is not backfilled into the late follower's feed.
    assert_match_absent_from_feed(&late_follower_config, &created.id, "late-follower feed").await;
}

/// Unfollowing before the match is created removes you from the fan-out
/// audience: a former follower does not receive the poster's new match.
#[tokio::test]
async fn unfollowing_removes_you_from_future_fan_out() {
    let (poster_config, poster) = new_user().await;
    let (opponent_config, opponent) = new_user().await;
    let (ex_follower_config, _ex_follower) = new_user().await;

    // Follow, then unfollow, before any match exists.
    ex_follower_config
        .api()
        .follow_user(&poster.profile.id)
        .result()
        .await
        .expect("follow");
    ex_follower_config
        .api()
        .unfollow_user(&poster.profile.id)
        .result()
        .await
        .expect("unfollow");

    let created = poster_config
        .api()
        .create_match(&match_between(
            "Post-Unfollow Match",
            &[&poster.profile.id],
            &[&opponent.profile.id],
        ))
        .result()
        .await
        .expect("create match");

    // The participant receives it (fan-out ran)...
    assert_match_reaches_feed(&opponent_config, &created.id, "opponent feed").await;
    // ...but the ex-follower, no longer following at creation time, does not.
    assert_match_absent_from_feed(&ex_follower_config, &created.id, "ex-follower feed").await;
}

/// Team fan-out: a match with a team on one side reaches that team's followers,
/// even when they don't follow any of the individual players.
#[tokio::test]
async fn match_with_a_team_side_fans_out_to_team_followers() {
    let (owner_config, owner) = new_user().await;
    let (_opponent_config, opponent) = new_user().await;
    let (team_follower_config, _team_follower) = new_user().await;
    let (stranger_config, _stranger) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Fanout FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    // team_follower follows the TEAM, not any player.
    team_follower_config
        .api()
        .follow_team(&team.id)
        .result()
        .await
        .expect("follow team");

    // A match with the team on side "a" and an individual opponent on side "b".
    // The owner plays on the team side so the match has a real player,
    // and side "a" carries the team id so team followers are in the audience.
    let mut input = match_between(
        "Team Fanout Match",
        &[&owner.profile.id],
        &[&opponent.profile.id],
    );
    // A side can't carry both a client-supplied name and a team_id unless
    // another side shares that team (disambiguation) — neither applies here,
    // so drop the placeholder name `match_between` set for side "a".
    input.sides[0].team_id = Some(team.id.clone());
    input.sides[0].name = None;
    input.sides[0].colour = None;
    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");

    // The team's follower receives it via team fan-out.
    assert_match_reaches_feed(&team_follower_config, &created.id, "team-follower feed").await;
    // A stranger following neither the team nor any player does not.
    assert_match_absent_from_feed(&stranger_config, &created.id, "stranger feed").await;
}

/// A non-playing creator (organizes a match without self-inviting) still sees
/// it in their own feed — the creator is always in the fan-out audience, even
/// though that doesn't extend to their followers (see the comment above).
#[tokio::test]
async fn match_fans_out_to_a_non_playing_creator() {
    let (creator_config, creator) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let (creator_follower_config, _creator_follower) = new_user().await;

    // Follows the creator, not any participant — shouldn't receive the match.
    creator_follower_config
        .api()
        .follow_user(&creator.profile.id)
        .result()
        .await
        .expect("follower follows creator");

    let created = creator_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    // The creator themselves is in the audience despite not being a player.
    assert_match_reaches_feed(&creator_config, &created.id, "creator's own feed").await;
    // Their follower is not — the creator isn't a participant, so this isn't
    // participant-follower fan-out.
    assert_match_absent_from_feed(
        &creator_follower_config,
        &created.id,
        "creator-follower feed",
    )
    .await;
}
