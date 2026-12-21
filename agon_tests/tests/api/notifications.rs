use crate::support::assertions::eventually;
use crate::support::auth::new_user;
use crate::support::matches::create_match_input;
use agon_client::ApiCall;
use agon_client::models;

#[tokio::test]
async fn notifications_endpoints_respond() {
    let (config, _user) = new_user().await;

    // A fresh user has an empty, well-formed notifications page and zero unread.
    let page = config
        .api()
        .list_notifications(None, None)
        .result()
        .await
        .expect("list notifications");
    assert!(page.items.is_empty());

    let unread = config
        .api()
        .notifications_unread_count()
        .result()
        .await
        .expect("unread count");
    assert_eq!(unread.unread_count, 0);

    // Mark-all-read is idempotent on an empty inbox.
    config
        .api()
        .mark_all_notifications_read()
        .result()
        .await
        .expect("mark all read");
}

#[tokio::test]
async fn following_a_user_eventually_notifies_them() {
    let (follower_config, follower) = new_user().await;
    let (followee_config, followee) = new_user().await;

    follower_config
        .api()
        .follow_user(&followee.profile.id)
        .result()
        .await
        .expect("follow");

    // The worker generates a Follow notification for the followee off the stream.
    // Poll the followee's notifications until it appears, with the follower as
    // the actor.
    let notif = eventually("follow notification to be generated", || {
        let config = &followee_config;
        let follower_id = &follower.profile.id;
        async move {
            let page = config
                .api()
                .list_notifications(None, None)
                .result()
                .await
                .ok()?;
            page.items.into_iter().find(|n| match &n.kind {
                models::NotificationKind::FollowNotification(f) => &f.follower.id == follower_id,
                _ => false,
            })
        }
    })
    .await;
    assert!(!notif.is_read, "a fresh notification is unread");

    // And the unread badge count reflects it.
    let unread = followee_config
        .api()
        .notifications_unread_count()
        .result()
        .await
        .expect("unread count");
    assert!(unread.unread_count >= 1);
}

#[tokio::test]
async fn being_invited_to_a_match_eventually_notifies_you() {
    let (owner_config, owner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;

    // Owner creates a match inviting the other user (create_match_input invites
    // `invitee` onto side "a").
    let match_ = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    // The worker generates a MatchInvitation notification for the invitee off the
    // invitation write. Poll until it appears, referencing this match with the
    // owner as the inviter.
    let notif = eventually("match invitation notification to be generated", || {
        let config = &invitee_config;
        let match_id = &match_.id;
        let inviter_id = &owner.profile.id;
        async move {
            let page = config
                .api()
                .list_notifications(None, None)
                .result()
                .await
                .ok()?;
            page.items.into_iter().find(|n| match &n.kind {
                models::NotificationKind::MatchInvitationNotification(m) => {
                    &m.match_id == match_id && &m.inviter.id == inviter_id
                }
                _ => false,
            })
        }
    })
    .await;
    assert!(!notif.is_read, "a fresh notification is unread");
}

#[tokio::test]
async fn marking_a_single_notification_read_is_accepted() {
    let (config, _user) = new_user().await;
    // No notification necessarily exists (generation is async), but the endpoint
    // is idempotent and must accept an arbitrary id without erroring.
    config
        .api()
        .mark_notification_read("any-id")
        .result()
        .await
        .expect("mark single read");
}
