use crate::support::assertions::assert_not_found;
use crate::support::auth::new_user;
use crate::support::feed::assert_match_reaches_feed;
use crate::support::matches::{
    completed_match, create_match_input, external_invite_token, invite_externals, invite_users,
};
use crate::support::stats::{assert_matches_played_reaches, my_matches_played};
use agon_client::ApiCall;
use agon_client::models;

#[tokio::test]
async fn match_invitation_appears_in_inbox_and_can_be_accepted() {
    let (owner_config, _owner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;

    let match_ = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    // The invitee sees the invitation in their inbox.
    let inbox = invitee_config
        .api()
        .list_my_invitations(None, None, None)
        .result()
        .await
        .expect("inbox");
    let detail = inbox
        .items
        .iter()
        .find(|i| {
            matches!(&i.context,
            models::InvitationContext::MatchContext(ctx) if ctx.match_id == match_.id)
        })
        .expect("match invitation in inbox");

    // The invitee accepts it.
    let responded = invitee_config
        .api()
        .respond_to_invitation(
            &detail.invitation.id,
            &models::RespondToInvitationInput {
                response: models::InvitationResponse::Accepted,
                side_id: None,
            },
        )
        .result()
        .await
        .expect("accept invitation");
    assert!(matches!(
        responded.status,
        models::InvitationStatus::Accepted
    ));
}

/// End-to-end for a *normal* (user-addressed) invite acceptance into an
/// already-completed match: after the invitee accepts, the match must land on
/// their feed and their stats must credit the played match.
///
/// - Feed row is written synchronously inside the accept transaction, so it's
///   present essentially immediately (polled anyway to avoid read races).
/// - Stats are reconciled asynchronously by the accept saga (a roster link
///   doesn't touch match `#META`, so only the saga credits the newly-linked
///   player) — hence the eventual assertion.
#[tokio::test]
async fn accepting_a_normal_invite_updates_feed_and_stats() {
    let (owner_config, _owner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;

    // A completed match with the invitee invited (by user id) onto the losing
    // side "b". Until they accept, they didn't "play", so no stat is credited.
    let created = owner_config
        .api()
        .create_match(&completed_match(vec![invite_users(
            "b",
            &[&invitee.profile.id],
        )]))
        .result()
        .await
        .expect("create match");
    assert!(matches!(created.status, models::MatchStatus::Completed));

    // Find the invitation in the invitee's inbox and accept it.
    let inbox = invitee_config
        .api()
        .list_my_invitations(None, None, None)
        .result()
        .await
        .expect("inbox");
    let detail = inbox
        .items
        .iter()
        .find(|i| {
            matches!(&i.context,
            models::InvitationContext::MatchContext(ctx) if ctx.match_id == created.id)
        })
        .expect("match invitation in inbox");
    let responded = invitee_config
        .api()
        .respond_to_invitation(
            &detail.invitation.id,
            &models::RespondToInvitationInput {
                response: models::InvitationResponse::Accepted,
                side_id: None,
            },
        )
        .result()
        .await
        .expect("accept invitation");
    assert!(matches!(
        responded.status,
        models::InvitationStatus::Accepted
    ));

    // The match is now on the accepter's feed...
    assert_match_reaches_feed(&invitee_config, &created.id, "invitee's feed").await;

    // Stats aren't credited yet: the creator's score is still an unconfirmed
    // submission, and an unconfirmed game doesn't count as played.
    assert_eq!(
        my_matches_played(&invitee_config, models::MatchType::Tennis).await,
        0,
        "an unconfirmed score shouldn't count toward matches played"
    );

    // Now the invitee (side "b") confirms the creator's submitted score.
    let submission_id = created
        .pending_score
        .as_ref()
        .expect("pending score at create time")
        .submission_id
        .clone();
    invitee_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm score");

    // ...and their stats now credit the confirmed match they played in (they
    // were on the losing side, so one played, zero wins, one loss).
    assert_matches_played_reaches(&invitee_config, models::MatchType::Tennis, 1, "invitee").await;
    let stats = invitee_config
        .api()
        .get_current_user()
        .result()
        .await
        .expect("get me")
        .profile
        .stats;
    let tennis = stats.tennis.expect("a tennis stat row");
    assert_eq!(
        tennis.win_percentage,
        Some(0.0),
        "invitee was on the losing side"
    );
    assert_eq!(tennis.losses, 1, "invitee was on the losing side");
}

/// A roster player with no side assigned didn't play for either side, so a
/// confirmed match must not credit them any outcome at all — not even a loss.
#[tokio::test]
async fn an_unassigned_roster_player_gets_no_stat_contribution() {
    let (owner_config, _owner) = new_user().await;
    let (opponent_config, opponent) = new_user().await;
    let (unassigned_config, unassigned) = new_user().await;

    // Side "b" gets a real opponent (so there's someone to confirm the
    // score); a separate invite with no side_client_id puts a second user on
    // the roster without ever assigning them a side.
    let created = owner_config
        .api()
        .create_match(&completed_match(vec![
            invite_users("b", &[&opponent.profile.id]),
            models::CreateMatchInviteInput {
                reserve_spot: None,
                side_client_id: None,
                invited_user_ids: vec![unassigned.profile.id.clone()],
                invited_externals: vec![],
            },
        ]))
        .result()
        .await
        .expect("create match");

    for (config, id) in [
        (&opponent_config, &opponent.profile.id),
        (&unassigned_config, &unassigned.profile.id),
    ] {
        let inbox = config
            .api()
            .list_my_invitations(None, None, None)
            .result()
            .await
            .expect("inbox");
        let detail = inbox
            .items
            .iter()
            .find(|i| {
                matches!(&i.context,
                models::InvitationContext::MatchContext(ctx) if ctx.match_id == created.id)
            })
            .unwrap_or_else(|| panic!("match invitation in {id}'s inbox"));
        config
            .api()
            .respond_to_invitation(
                &detail.invitation.id,
                &models::RespondToInvitationInput {
                    response: models::InvitationResponse::Accepted,
                    side_id: None,
                },
            )
            .result()
            .await
            .expect("accept invitation");
    }

    let submission_id = created
        .pending_score
        .as_ref()
        .expect("pending score at create time")
        .submission_id
        .clone();
    opponent_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm score");

    assert_matches_played_reaches(&opponent_config, models::MatchType::Tennis, 1, "opponent").await;
    assert_eq!(
        my_matches_played(&unassigned_config, models::MatchType::Tennis).await,
        0,
        "an unassigned roster player must not be credited a result for this match"
    );
}

/// End-to-end for the *invite-link* (bearer token) acceptance flow into an
/// already-completed match: an external invitee is created with a minted token,
/// a real account then accepts by token, and afterwards the match is on that
/// account's feed and their stats credit the played match.
#[tokio::test]
async fn accepting_a_link_invite_updates_feed_and_stats() {
    let (owner_config, _owner) = new_user().await;

    // A completed match with an EXTERNAL invitee (by name) on side "b". The
    // external player carries a minted invite token — the link credential.
    let created = owner_config
        .api()
        .create_match(&completed_match(vec![invite_externals(
            "b",
            &["Ringer Rita"],
        )]))
        .result()
        .await
        .expect("create match");
    let token = external_invite_token(&created);

    // A brand-new real account accepts the invitation by its token. This binds
    // the account onto the previously-userless invitation and links the roster
    // entry, writing their feed row synchronously.
    let (accepter_config, _accepter) = new_user().await;
    let responded = accepter_config
        .api()
        .respond_to_invitation_by_token(&models::RespondByTokenInput {
            invite_token: token,
            response: models::InvitationResponse::Accepted,
            side_id: None,
        })
        .result()
        .await
        .expect("accept by token");
    assert!(matches!(
        responded.status,
        models::InvitationStatus::Accepted
    ));

    // The match is on the accepter's feed, but their stats aren't credited
    // yet: the creator's score is still an unconfirmed submission.
    assert_match_reaches_feed(&accepter_config, &created.id, "token-accepter's feed").await;
    assert_eq!(
        my_matches_played(&accepter_config, models::MatchType::Tennis).await,
        0,
        "an unconfirmed score shouldn't count toward matches played"
    );

    // The accepter (side "b") confirms the creator's submitted score, and only
    // then does it credit the match.
    let submission_id = created
        .pending_score
        .as_ref()
        .expect("pending score at create time")
        .submission_id
        .clone();
    accepter_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm score");
    assert_matches_played_reaches(
        &accepter_config,
        models::MatchType::Tennis,
        1,
        "token-accepter",
    )
    .await;
}

#[tokio::test]
async fn invitation_can_be_fetched_and_declined() {
    let (owner_config, _owner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;
    let match_ = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let inbox = invitee_config
        .api()
        .list_my_invitations(None, None, None)
        .result()
        .await
        .expect("inbox");
    let detail = inbox
        .items
        .iter()
        .find(|i| matches!(&i.context, models::InvitationContext::MatchContext(ctx) if ctx.match_id == match_.id))
        .expect("invitation in inbox");
    let invitation_id = detail.invitation.id.clone();

    // Fetchable by id.
    let fetched = invitee_config
        .api()
        .get_invitation(&invitation_id)
        .result()
        .await
        .expect("get invitation");
    assert_eq!(fetched.invitation.id, invitation_id);

    // Decline it.
    let responded = invitee_config
        .api()
        .respond_to_invitation(
            &invitation_id,
            &models::RespondToInvitationInput {
                response: models::InvitationResponse::Declined,
                side_id: None,
            },
        )
        .result()
        .await
        .expect("decline");
    assert!(matches!(
        responded.status,
        models::InvitationStatus::Declined
    ));
}

#[tokio::test]
async fn inviter_can_revoke_an_invitation() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    // Add a fresh invitation via the match-invitations endpoint so we own it.
    let created = owner_config
        .api()
        .add_match_invitations(
            &match_.id,
            &models::AddInvitationsInput {
                reserve_spot: None,
                invited_user_ids: vec![invitee.profile.id.clone()],
                invited_external_names: vec![],
                side_id: None,
                role: None,
            },
        )
        .result()
        .await
        .expect("add invitation");
    let inv_id = created.first().expect("one invitation").id.clone();

    owner_config
        .api()
        .revoke_invitation(&inv_id)
        .result()
        .await
        .expect("revoke");

    // Now gone.
    let response = owner_config.api().get_invitation(&inv_id).result().await;
    assert_not_found(response);
}

/// Revoking an already-revoked invitation is not idempotent, unlike
/// follow/like: an invitation has no idempotent-create counterpart to stay
/// symmetric with, so a second revoke is a genuine 404, not a silent no-op.
#[tokio::test]
async fn revoking_an_already_revoked_invitation_returns_not_found() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let match_ = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");

    let created = owner_config
        .api()
        .add_match_invitations(
            &match_.id,
            &models::AddInvitationsInput {
                reserve_spot: None,
                invited_user_ids: vec![invitee.profile.id.clone()],
                invited_external_names: vec![],
                side_id: None,
                role: None,
            },
        )
        .result()
        .await
        .expect("add invitation");
    let inv_id = created.first().expect("one invitation").id.clone();

    owner_config
        .api()
        .revoke_invitation(&inv_id)
        .result()
        .await
        .expect("first revoke");

    let response = owner_config.api().revoke_invitation(&inv_id).result().await;
    assert_not_found(response);
}
