use crate::support::auth::new_user;
use agon_client::ApiCall;
use agon_client::models;

#[tokio::test]
async fn follow_and_unfollow_user() {
    let (follower_config, follower) = new_user().await;
    let (_followee_config, followee) = new_user().await;

    follower_config
        .api()
        .follow_user(&followee.profile.id)
        .result()
        .await
        .expect("follow");

    // The followee's profile now reads as followed-by-me for the follower.
    let profile = follower_config
        .api()
        .get_user(&followee.profile.id)
        .result()
        .await
        .expect("get profile");
    assert!(profile.is_followed_by_me);
    assert_eq!(profile.follower_count, 1);

    // The followee lists the follower among its followers.
    let followers = follower_config
        .api()
        .list_user_followers(&followee.profile.id, None, None)
        .result()
        .await
        .expect("followers");
    assert!(followers.items.iter().any(|u| u.id == follower.profile.id));

    follower_config
        .api()
        .unfollow_user(&followee.profile.id)
        .result()
        .await
        .expect("unfollow");

    let profile = follower_config
        .api()
        .get_user(&followee.profile.id)
        .result()
        .await
        .expect("get profile");
    assert!(!profile.is_followed_by_me);
    assert_eq!(profile.follower_count, 0);
}

#[tokio::test]
async fn cannot_follow_yourself() {
    let (config, me) = new_user().await;

    config
        .api()
        .follow_user(&me.profile.id)
        .result()
        .await
        .expect_err("following yourself is rejected");

    let profile = config
        .api()
        .get_user(&me.profile.id)
        .result()
        .await
        .expect("get profile");
    assert_eq!(profile.follower_count, 0);
}

#[tokio::test]
async fn follow_and_unfollow_team() {
    let (owner_config, _owner) = new_user().await;
    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Followable".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    // The owner already implicitly follows their own team (membership
    // implies following — see `Dao::follow_team`'s doc comment), so the
    // count here starts at 1 before this test's own explicit follow.
    let (follower_config, _follower) = new_user().await;
    follower_config
        .api()
        .follow_team(&team.id)
        .result()
        .await
        .expect("follow team");

    let fetched = follower_config
        .api()
        .get_team(&team.id)
        .result()
        .await
        .expect("get team");
    assert!(fetched.is_followed_by_me);
    assert_eq!(fetched.follower_count, 2);

    follower_config
        .api()
        .unfollow_team(&team.id)
        .result()
        .await
        .expect("unfollow team");

    let fetched = follower_config
        .api()
        .get_team(&team.id)
        .result()
        .await
        .expect("get team");
    assert!(!fetched.is_followed_by_me);
}

#[tokio::test]
async fn following_list_includes_followed_user() {
    let (follower_config, follower) = new_user().await;
    let (_followee_config, followee) = new_user().await;

    follower_config
        .api()
        .follow_user(&followee.profile.id)
        .result()
        .await
        .expect("follow");

    let following = follower_config
        .api()
        .list_user_following(&follower.profile.id, None, None)
        .result()
        .await
        .expect("following list");
    assert!(following.items.iter().any(|u| u.id == followee.profile.id));
}

#[tokio::test]
async fn team_followers_list_includes_the_follower() {
    let (owner_config, _owner) = new_user().await;
    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Followed Team".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    let (follower_config, follower) = new_user().await;
    follower_config
        .api()
        .follow_team(&team.id)
        .result()
        .await
        .expect("follow team");

    let followers = owner_config
        .api()
        .list_team_followers(&team.id, None, None)
        .result()
        .await
        .expect("team followers");
    assert!(followers.items.iter().any(|u| u.id == follower.profile.id));
}

#[tokio::test]
async fn followed_teams_lists_a_followed_team_until_unfollowed() {
    let (owner_config, _owner) = new_user().await;
    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Followed Team".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    let (follower_config, _follower) = new_user().await;
    follower_config
        .api()
        .follow_team(&team.id)
        .result()
        .await
        .expect("follow team");

    let followed = follower_config
        .api()
        .list_my_followed_teams(None, None)
        .result()
        .await
        .expect("followed teams");
    let item = followed
        .items
        .iter()
        .find(|t| t.id == team.id)
        .expect("followed team listed");
    assert!(item.is_followed_by_me);

    follower_config
        .api()
        .unfollow_team(&team.id)
        .result()
        .await
        .expect("unfollow team");
    let followed = follower_config
        .api()
        .list_my_followed_teams(None, None)
        .result()
        .await
        .expect("followed teams");
    assert!(followed.items.iter().all(|t| t.id != team.id));
}
