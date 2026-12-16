use crate::support::auth::new_user;
use openapi::apis::default_api::*;
use openapi::models;

#[tokio::test]
async fn follow_and_unfollow_user() {
    let (follower_config, follower) = new_user().await;
    let (_followee_config, followee) = new_user().await;

    users_user_id_follow_post(&follower_config, &followee.profile.id)
        .await
        .expect("follow");

    // The followee's profile now reads as followed-by-me for the follower.
    let profile = users_user_id_get(&follower_config, &followee.profile.id)
        .await
        .expect("get profile");
    assert!(profile.is_followed_by_me);
    assert_eq!(profile.follower_count, 1);

    // The followee lists the follower among its followers.
    let followers = users_user_id_followers_get(&follower_config, &followee.profile.id, None, None)
        .await
        .expect("followers");
    assert!(followers.items.iter().any(|u| u.id == follower.profile.id));

    users_user_id_follow_delete(&follower_config, &followee.profile.id)
        .await
        .expect("unfollow");

    let profile = users_user_id_get(&follower_config, &followee.profile.id)
        .await
        .expect("get profile");
    assert!(!profile.is_followed_by_me);
    assert_eq!(profile.follower_count, 0);
}

#[tokio::test]
async fn cannot_follow_yourself() {
    let (config, me) = new_user().await;

    users_user_id_follow_post(&config, &me.profile.id)
        .await
        .expect_err("following yourself is rejected");

    let profile = users_user_id_get(&config, &me.profile.id)
        .await
        .expect("get profile");
    assert_eq!(profile.follower_count, 0);
}

#[tokio::test]
async fn follow_and_unfollow_team() {
    let (owner_config, _owner) = new_user().await;
    let team = teams_post(
        &owner_config,
        models::CreateTeamInput {
            name: "Followable".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        },
    )
    .await
    .expect("create team");

    // The owner already implicitly follows their own team (membership
    // implies following — see `Dao::follow_team`'s doc comment), so the
    // count here starts at 1 before this test's own explicit follow.
    let (follower_config, _follower) = new_user().await;
    teams_team_id_follow_post(&follower_config, &team.id)
        .await
        .expect("follow team");

    let fetched = teams_team_id_get(&follower_config, &team.id)
        .await
        .expect("get team");
    assert!(fetched.is_followed_by_me);
    assert_eq!(fetched.follower_count, 2);

    teams_team_id_follow_delete(&follower_config, &team.id)
        .await
        .expect("unfollow team");

    let fetched = teams_team_id_get(&follower_config, &team.id)
        .await
        .expect("get team");
    assert!(!fetched.is_followed_by_me);
}

#[tokio::test]
async fn following_list_includes_followed_user() {
    let (follower_config, follower) = new_user().await;
    let (_followee_config, followee) = new_user().await;

    users_user_id_follow_post(&follower_config, &followee.profile.id)
        .await
        .expect("follow");

    let following = users_user_id_following_get(&follower_config, &follower.profile.id, None, None)
        .await
        .expect("following list");
    assert!(following.items.iter().any(|u| u.id == followee.profile.id));
}

#[tokio::test]
async fn team_followers_list_includes_the_follower() {
    let (owner_config, _owner) = new_user().await;
    let team = teams_post(
        &owner_config,
        models::CreateTeamInput {
            name: "Followed Team".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        },
    )
    .await
    .expect("create team");

    let (follower_config, follower) = new_user().await;
    teams_team_id_follow_post(&follower_config, &team.id)
        .await
        .expect("follow team");

    let followers = teams_team_id_followers_get(&owner_config, &team.id, None, None)
        .await
        .expect("team followers");
    assert!(followers.items.iter().any(|u| u.id == follower.profile.id));
}

#[tokio::test]
async fn followed_teams_lists_a_followed_team_until_unfollowed() {
    let (owner_config, _owner) = new_user().await;
    let team = teams_post(
        &owner_config,
        models::CreateTeamInput {
            name: "Followed Team".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        },
    )
    .await
    .expect("create team");

    let (follower_config, _follower) = new_user().await;
    teams_team_id_follow_post(&follower_config, &team.id)
        .await
        .expect("follow team");

    let followed = users_me_followed_teams_get(&follower_config, None, None)
        .await
        .expect("followed teams");
    let item = followed
        .items
        .iter()
        .find(|t| t.id == team.id)
        .expect("followed team listed");
    assert!(item.is_followed_by_me);

    teams_team_id_follow_delete(&follower_config, &team.id)
        .await
        .expect("unfollow team");
    let followed = users_me_followed_teams_get(&follower_config, None, None)
        .await
        .expect("followed teams");
    assert!(followed.items.iter().all(|t| t.id != team.id));
}
