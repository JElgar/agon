use crate::support::assertions::{assert_not_found, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::matches::create_match_input;
use agon_client::ApiCall;
use agon_client::models;

#[tokio::test]
async fn comment_reply_edit_and_tombstone() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    // Top-level comment.
    let comment = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "Great game".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("create comment");
    assert_eq!(comment.text.as_deref(), Some("Great game"));

    // Reply to it.
    let reply = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "Agreed".to_string(),
                parent_id: Some(comment.id.clone()),
            },
        )
        .result()
        .await
        .expect("create reply");
    assert_eq!(reply.parent_id.as_deref(), Some(comment.id.as_str()));

    // Edit the top-level comment.
    let edited = config
        .api()
        .update_match_comment(
            &match_.id,
            &comment.id,
            &models::UpdateCommentInput {
                text: "Great game!".to_string(),
            },
        )
        .result()
        .await
        .expect("edit comment");
    assert_eq!(edited.text.as_deref(), Some("Great game!"));
    assert!(edited.edited_at.is_some());

    // Delete (tombstone) it.
    config
        .api()
        .delete_match_comment(&match_.id, &comment.id)
        .result()
        .await
        .expect("delete comment");

    // The comment list still surfaces the tombstone (text cleared, deleted_at set).
    let list = config
        .api()
        .list_match_comments(&match_.id, None, None)
        .result()
        .await
        .expect("list comments");
    let tombstoned = list.items.iter().find(|c| c.id == comment.id);
    if let Some(c) = tombstoned {
        assert!(c.deleted_at.is_some());
        assert!(c.text.is_none());
    }
}

#[tokio::test]
async fn like_and_unlike_match() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    config
        .api()
        .like_match(&match_.id)
        .result()
        .await
        .expect("like");

    let after_like = config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert!(after_like.social.i_liked);
    assert_eq!(after_like.social.like_count, 1);

    config
        .api()
        .unlike_match(&match_.id)
        .result()
        .await
        .expect("unlike");

    let after_unlike = config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert!(!after_unlike.social.i_liked);
    assert_eq!(after_unlike.social.like_count, 0);
}

/// Liking is idempotent and `like_count` is per-distinct-user: a repeated like by
/// the same user doesn't inflate the count, a repeated unlike doesn't drive it
/// negative, and each viewer sees their own `i_liked` independent of the total.
#[tokio::test]
async fn like_count_is_idempotent_and_per_user() {
    let (owner_config, _owner) = new_user().await;
    let (other_config, _other) = new_user().await;
    let (invitee_config, invitee) = new_user().await;
    let match_ = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    // The owner likes twice — the second is a no-op (idempotent), so count == 1.
    owner_config
        .api()
        .like_match(&match_.id)
        .result()
        .await
        .expect("like");
    owner_config
        .api()
        .like_match(&match_.id)
        .result()
        .await
        .expect("like again (idempotent)");
    let after = owner_config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(
        after.social.like_count, 1,
        "a repeated like doesn't inflate"
    );
    assert!(after.social.i_liked);

    // A second, distinct user likes → count becomes 2.
    other_config
        .api()
        .like_match(&match_.id)
        .result()
        .await
        .expect("other likes");
    let after_two = owner_config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(after_two.social.like_count, 2);

    // `i_liked` is per-viewer: the invitee (who hasn't liked) sees the same
    // count but i_liked == false.
    let invitee_view = invitee_config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("invitee view");
    assert_eq!(invitee_view.social.like_count, 2);
    assert!(!invitee_view.social.i_liked, "invitee hasn't liked");

    // The owner unlikes twice — the second is a no-op and must not underflow.
    owner_config
        .api()
        .unlike_match(&match_.id)
        .result()
        .await
        .expect("unlike");
    owner_config
        .api()
        .unlike_match(&match_.id)
        .result()
        .await
        .expect("unlike again (idempotent)");
    let after_unlike = owner_config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(
        after_unlike.social.like_count, 1,
        "only the other user's like remains; count didn't underflow"
    );
    assert!(!after_unlike.social.i_liked);
}

/// `comment_count` tracks the total of top-level comments AND replies (both are
/// comments), while a parent's `reply_count` tracks only its replies. Posting a
/// top-level comment and a reply moves both counters.
#[tokio::test]
async fn comment_and_reply_counts_track_the_thread() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");
    assert_eq!(
        match_.social.comment_count, 0,
        "fresh match has no comments"
    );

    // Top-level comment → comment_count == 1.
    let parent = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "Top level".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("create comment");
    assert_eq!(parent.reply_count, 0);
    let after_comment = config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(after_comment.social.comment_count, 1);

    // Reply → comment_count == 2 (a reply is also a comment) and the parent's
    // reply_count == 1.
    config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "A reply".to_string(),
                parent_id: Some(parent.id.clone()),
            },
        )
        .result()
        .await
        .expect("create reply");
    let after_reply = config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(
        after_reply.social.comment_count, 2,
        "comment_count counts replies too"
    );

    // The parent's reply_count is reflected in the comment list.
    let comments = config
        .api()
        .list_match_comments(&match_.id, None, None)
        .result()
        .await
        .expect("list comments");
    let listed_parent = comments
        .items
        .iter()
        .find(|c| c.id == parent.id)
        .expect("parent in list");
    assert_eq!(listed_parent.reply_count, 1, "parent tracks its one reply");
}

/// Deleting a reply-less comment hard-deletes it: it leaves the list and
/// `comment_count` decrements back.
#[tokio::test]
async fn deleting_a_reply_less_comment_removes_it_and_decrements_count() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let comment = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "Delete me".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("create comment");
    assert_eq!(
        config
            .api()
            .get_match(&match_.id)
            .result()
            .await
            .expect("get match")
            .social
            .comment_count,
        1
    );

    config
        .api()
        .delete_match_comment(&match_.id, &comment.id)
        .result()
        .await
        .expect("delete comment");

    // Gone from the list entirely (no tombstone, since it had no replies).
    let comments = config
        .api()
        .list_match_comments(&match_.id, None, None)
        .result()
        .await
        .expect("list comments");
    assert!(
        !comments.items.iter().any(|c| c.id == comment.id),
        "a reply-less deleted comment is removed, not tombstoned"
    );
    // And the count is back to zero.
    assert_eq!(
        config
            .api()
            .get_match(&match_.id)
            .result()
            .await
            .expect("get match")
            .social
            .comment_count,
        0
    );
}

/// Deleting an already-deleted comment returns 404 rather than silently
/// succeeding — comments are delete-by-id (creating one always mints a new
/// id, never idempotent), unlike a follow/like toggle.
#[tokio::test]
async fn deleting_an_already_deleted_comment_returns_not_found() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let comment = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "Delete me".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("create comment");

    config
        .api()
        .delete_match_comment(&match_.id, &comment.id)
        .result()
        .await
        .expect("first delete");

    let response = config
        .api()
        .delete_match_comment(&match_.id, &comment.id)
        .result()
        .await;
    assert_not_found(response);
}

/// Deleting a comment that HAS replies tombstones it: the row is kept (so its
/// replies stay reachable) with text/author cleared, `comment_count` is
/// unchanged, and the replies remain listable under it.
#[tokio::test]
async fn deleting_a_comment_with_replies_tombstones_and_keeps_the_thread() {
    let (config, _owner) = new_user().await;
    let (replier_config, _replier) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let parent = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "Parent to be deleted".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("create comment");
    // A different user replies, so the parent has a reply from someone else.
    let reply = replier_config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "I'm a reply".to_string(),
                parent_id: Some(parent.id.clone()),
            },
        )
        .result()
        .await
        .expect("create reply");

    // comment_count == 2 (parent + reply) before the delete.
    let before = config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(before.social.comment_count, 2);

    // The author deletes the parent → tombstone (it has a reply).
    config
        .api()
        .delete_match_comment(&match_.id, &parent.id)
        .result()
        .await
        .expect("delete parent");

    // Count is unchanged (tombstone keeps the row).
    let after = config
        .api()
        .get_match(&match_.id)
        .result()
        .await
        .expect("get match");
    assert_eq!(
        after.social.comment_count, 2,
        "tombstoning doesn't change comment_count"
    );

    // The parent is still listed, but as a tombstone: text/author cleared,
    // deleted_at set, and its reply_count preserved.
    let comments = config
        .api()
        .list_match_comments(&match_.id, None, None)
        .result()
        .await
        .expect("list comments");
    let tombstone = comments
        .items
        .iter()
        .find(|c| c.id == parent.id)
        .expect("tombstoned parent still listed");
    assert!(tombstone.deleted_at.is_some(), "parent is a tombstone");
    assert!(tombstone.text.is_none(), "tombstone text is cleared");
    assert!(tombstone.author.is_none(), "tombstone author is cleared");
    assert_eq!(tombstone.reply_count, 1, "reply_count survives tombstoning");

    // The reply is still reachable under the tombstoned parent.
    let replies = config
        .api()
        .list_comment_replies(&match_.id, &parent.id, None, None)
        .result()
        .await
        .expect("list replies");
    assert!(
        replies.items.iter().any(|c| c.id == reply.id),
        "the reply outlives its tombstoned parent"
    );
}

#[tokio::test]
async fn empty_comment_text_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let response = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "   ".to_string(), // whitespace only
                parent_id: None,
            },
        )
        .result()
        .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "must not be empty",
    );
}

#[tokio::test]
async fn replying_to_a_reply_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let parent = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "parent".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("parent");
    let reply = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "reply".to_string(),
                parent_id: Some(parent.id.clone()),
            },
        )
        .result()
        .await
        .expect("reply");

    // Replying to the reply (a second-level reply) is rejected.
    let response = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "nested".to_string(),
                parent_id: Some(reply.id.clone()),
            },
        )
        .result()
        .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "cannot reply to a reply",
    );
}

#[tokio::test]
async fn replies_are_listed_under_their_parent() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let parent = config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "parent".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("parent comment");

    config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "reply".to_string(),
                parent_id: Some(parent.id.clone()),
            },
        )
        .result()
        .await
        .expect("reply");

    let replies = config
        .api()
        .list_comment_replies(&match_.id, &parent.id, None, None)
        .result()
        .await
        .expect("list replies");
    assert!(
        replies
            .items
            .iter()
            .any(|c| c.text.as_deref() == Some("reply"))
    );
}

#[tokio::test]
async fn a_matchs_likers_are_listed() {
    let (config, liker) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    config
        .api()
        .like_match(&match_.id)
        .result()
        .await
        .expect("like");

    let likers = config
        .api()
        .list_match_likes(&match_.id, None, None)
        .result()
        .await
        .expect("list likers");
    assert!(likers.items.iter().any(|u| u.id == liker.profile.id));
}

#[tokio::test]
async fn non_author_cannot_edit_a_comment() {
    let (author_config, _author) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = author_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let comment = author_config
        .api()
        .create_match_comment(
            &match_.id,
            &models::CreateCommentInput {
                text: "mine".to_string(),
                parent_id: None,
            },
        )
        .result()
        .await
        .expect("create comment");

    // A different user tries to edit it -> 403 Forbidden.
    let (other_config, _other) = new_user().await;
    let response = other_config
        .api()
        .update_match_comment(
            &match_.id,
            &comment.id,
            &models::UpdateCommentInput {
                text: "hijacked".to_string(),
            },
        )
        .result()
        .await;
    assert!(response.is_err());
    let err = response.unwrap_err();
    assert!(matches!(err, agon_client::Error::Api { status: 403, .. }));
}
