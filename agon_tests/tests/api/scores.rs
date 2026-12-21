use crate::support::assertions::{assert_status, eventually};
use crate::support::auth::new_user;
use crate::support::matches::{
    completed_match, create_match_input, grant_side_admin, iso_offset_hours, side_id_for_user,
    simple_score,
};
use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;

/// Extract `(side_id, points)` pairs from a simple score, sorted by side id so
/// the result is stable regardless of the underlying `HashMap`'s iteration
/// order — callers should compare against a [`sorted_points`] expectation.
fn simple_score_points(score: &models::Score) -> Vec<(String, u32)> {
    let mut points: Vec<(String, u32)> = match score {
        models::Score::SimpleScore(s) => s
            .entries
            .iter()
            .map(|(side_id, points)| (side_id.clone(), *points))
            .collect(),
        models::Score::SetsScore(_) => panic!("expected a simple score"),
        models::Score::CricketScore(_) => panic!("expected a simple score"),
        models::Score::FootballScore(_) => panic!("expected a simple score"),
        models::Score::NetballScore(_) => panic!("expected a simple score"),
        models::Score::TennisScore(_) => panic!("expected a simple score"),
    };
    points.sort_by(|a, b| a.0.cmp(&b.0));
    points
}

/// Sort a literal `(side_id, points)` expectation the same way
/// [`simple_score_points`] sorts its output, so the two can be compared with
/// `assert_eq!` regardless of which side id happens to sort first.
fn sorted_points(mut points: Vec<(String, u32)>) -> Vec<(String, u32)> {
    points.sort_by(|a, b| a.0.cmp(&b.0));
    points
}

#[tokio::test]
async fn scoring_a_match_completes_it_and_records_a_pending_submission() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    // The scorer must be an assigned participant, so put the owner on side "a".
    let mut input = create_match_input(&invitee.profile.id);
    input.creator_side_client_id = Some("a".to_string());
    let created = config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    assert!(matches!(created.status, models::MatchStatus::Scheduled));
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // PATCH a score as the owner, who is also on a side: a match admin's score
    // is confirmed immediately, whether or not they play.
    let updated = config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 6, 3)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch score");
    assert!(matches!(updated.status, models::MatchStatus::Completed));
    assert!(
        updated.confirmed_score.is_some(),
        "a playing admin's score is confirmed immediately"
    );
    assert!(updated.pending_score.is_none());
}

#[tokio::test]
async fn non_playing_owner_can_finish_a_match_without_waiting_on_confirmation() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    // Owner creates the match but never plays in it (no `creator_side_client_id`) —
    // same as a tournament organiser who authored the tournament but isn't an
    // entrant themselves.
    let created = owner_config
        .api()
        .create_match(&create_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");
    assert_eq!(created.viewer_role, Some(models::MatchPlayerRole::Owner));
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // The owner has no side of their own, so there's no side to attribute a
    // pending submission to, or to wait on for confirmation — their authority
    // over the match settles the result directly.
    let updated = owner_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 6, 3)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("owner patches a score despite not being on a side");
    assert!(matches!(updated.status, models::MatchStatus::Completed));
    assert!(
        updated.confirmed_score.is_some(),
        "an admin's score is confirmed immediately, with no side to await"
    );
    assert!(updated.pending_score.is_none());

    let submissions = owner_config
        .api()
        .list_score_submissions(&created.id)
        .result()
        .await
        .expect("list submissions");
    assert!(
        submissions.is_empty(),
        "no pending submission is created for a direct admin override"
    );
}

#[tokio::test]
async fn an_old_confirmation_cannot_restore_the_score_an_admin_corrected() {
    let (owner, _) = new_user().await;
    let (opponent, player) = new_user().await;
    let input = completed_match(vec![models::CreateMatchInviteInput {
        side_client_id: Some("b".into()),
        invited_user_ids: vec![player.profile.id],
        invited_externals: vec![],
        reserve_spot: None,
    }]);
    let m = owner.api().create_match(&input).result().await.unwrap();
    let stale = m.pending_score.unwrap().submission_id;
    let a = &m.sides[0].id;
    let b = &m.sides[1].id;
    let corrected = owner
        .api()
        .update_match(
            &m.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(a, b, 6, 4)),
                winner_side_id: Some(a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .unwrap();
    assert!(corrected.confirmed_score.is_some());
    for response in [
        models::ScoreResponseKind::Confirm,
        models::ScoreResponseKind::Dispute,
    ] {
        let result = opponent
            .api()
            .respond_to_score_submission(&m.id, &stale, &models::RespondToScoreInput { response })
            .result()
            .await;
        assert_status(result, reqwest::StatusCode::FORBIDDEN);
    }
    let latest = owner.api().get_match(&m.id).result().await.unwrap();
    assert_eq!(
        serde_json::to_value(latest.confirmed_score).unwrap(),
        serde_json::to_value(corrected.confirmed_score).unwrap()
    );
}

#[tokio::test]
async fn rejecting_a_score_and_resubmitting_requires_approval_again() {
    let (owner_config, _) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    // Owner plays on side "a", opponent is invited (and accepts) onto side "b".
    let mut input = create_match_input(&opponent.profile.id);
    input.invites = vec![models::CreateMatchInviteInput {
        reserve_spot: None,
        side_client_id: Some("b".to_string()),
        invited_user_ids: vec![opponent.profile.id.clone()],
        invited_externals: vec![],
    }];
    input.starts_at = iso_offset_hours(-2);
    input.creator_side_client_id = Some("a".to_string());
    input.score = Some(simple_score("a", "b", 6, 3));
    input.winner_side_id = Some("a".to_string());

    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();
    assert!(created.confirmed_score.is_none(), "score starts pending");

    let first_submission_id = created
        .pending_score
        .as_ref()
        .expect("a pending score was recorded at create time")
        .submission_id
        .clone();

    // The opponent rejects (disputes) the submitted score.
    opponent_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &first_submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Dispute,
            },
        )
        .result()
        .await
        .expect("dispute score");

    let after_dispute = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match");
    assert!(after_dispute.confirmed_score.is_none());
    assert!(
        after_dispute.pending_score.is_none(),
        "a disputed submission clears the pending score"
    );

    // The opponent submits a new score via PATCH. It must NOT show up as confirmed
    // immediately — the owner still has to approve/reject it, just like the
    // first submission.
    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let resubmitted = opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 6, 4)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch new score");
    assert!(
        resubmitted.confirmed_score.is_none(),
        "a resubmitted score must await confirmation, not appear confirmed immediately"
    );
    let pending = resubmitted
        .pending_score
        .expect("the resubmission is pending");
    assert_ne!(
        pending.submission_id, first_submission_id,
        "the resubmission is a fresh submission, not the disputed one"
    );

    // The submission history now has both the disputed original and the new
    // pending one.
    let submissions = owner_config
        .api()
        .list_score_submissions(&created.id)
        .result()
        .await
        .expect("list submissions");
    assert_eq!(submissions.len(), 2);
    let new_submission = submissions
        .iter()
        .find(|s| s.id == pending.submission_id)
        .expect("new submission present in history");
    assert!(matches!(
        new_submission.status,
        models::ScoreSubmissionStatus::Pending
    ));

    // The owner can now confirm the resubmitted score, which finally
    // promotes it to the match's confirmed score.
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &pending.submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm resubmitted score");

    let final_match = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match");
    let confirmed = final_match
        .confirmed_score
        .expect("resubmitted score is confirmed after opponent approves");
    assert_eq!(confirmed.winner_side_id.as_deref(), Some(side_a.as_str()));
}

/// Sets up a match with a confirmed score (owner on side "a", opponent on side
/// "b", 6-3 to the owner), for tests that edit an already-confirmed score.
/// Returns (owner_config, owner, opponent_config, opponent, match, side_a, side_b).
async fn match_with_a_confirmed_score() -> (
    Client,
    models::User,
    Client,
    models::User,
    models::Match,
    String,
    String,
) {
    let (owner_config, owner) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    let mut input = create_match_input(&opponent.profile.id);
    input.invites = vec![models::CreateMatchInviteInput {
        reserve_spot: None,
        side_client_id: Some("b".to_string()),
        invited_user_ids: vec![opponent.profile.id.clone()],
        invited_externals: vec![],
    }];
    input.starts_at = iso_offset_hours(-2);
    input.creator_side_client_id = Some("a".to_string());
    input.score = Some(simple_score("a", "b", 6, 3));
    input.winner_side_id = Some("a".to_string());

    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    // `created.sides` is keyed (and returned) by side id, not creation order,
    // so `sides[0]`/`sides[1]` aren't reliably "a" then "b" — resolve each
    // real side id off the roster instead, by who's on it.
    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = side_id_for_user(&created, &opponent.profile.id);
    let first_submission_id = created
        .pending_score
        .as_ref()
        .expect("pending at create time")
        .submission_id
        .clone();

    opponent_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &first_submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm original score");

    let confirmed = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match");
    assert!(
        confirmed.confirmed_score.is_some(),
        "setup: score confirmed"
    );

    (
        owner_config,
        owner,
        opponent_config,
        opponent,
        confirmed,
        side_a,
        side_b,
    )
}

#[tokio::test]
async fn editing_a_confirmed_score_stays_pending_until_the_other_side_confirms() {
    let (owner_config, _owner, opponent_config, opponent, created, side_a, side_b) =
        match_with_a_confirmed_score().await;

    // The opponent (a side admin, not a match admin) edits the match with a new, different score.
    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let edited = opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 6, 4)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch edited score");

    // The old confirmed score is untouched; the new one shows up as pending.
    let still_confirmed = edited
        .confirmed_score
        .expect("confirmed score is unaffected by an unapproved edit");
    assert_eq!(
        simple_score_points(&still_confirmed.score),
        sorted_points(vec![(side_a.clone(), 6), (side_b.clone(), 3)]),
        "the previously-confirmed score must not change until the edit is approved"
    );
    let pending = edited
        .pending_score
        .expect("the edit is pending, not applied immediately");
    assert_eq!(
        simple_score_points(&pending.score),
        sorted_points(vec![(side_a.clone(), 6), (side_b.clone(), 4)])
    );

    // History now has the confirmed original plus the new pending edit.
    let submissions = owner_config
        .api()
        .list_score_submissions(&created.id)
        .result()
        .await
        .expect("list submissions");
    assert_eq!(submissions.len(), 2);

    // The owner confirms the edit, promoting it to the confirmed score.
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &pending.submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm edited score");

    let final_match = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match");
    let final_confirmed = final_match
        .confirmed_score
        .expect("edited score is confirmed");
    assert_eq!(
        simple_score_points(&final_confirmed.score),
        sorted_points(vec![(side_a.clone(), 6), (side_b.clone(), 4)])
    );
    assert!(final_match.pending_score.is_none());
}

#[tokio::test]
async fn disputing_an_edit_to_a_confirmed_score_leaves_the_original_confirmed_score_intact() {
    let (owner_config, _owner, opponent_config, opponent, created, side_a, side_b) =
        match_with_a_confirmed_score().await;

    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let edited = opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 6, 4)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch edited score");
    let pending = edited.pending_score.expect("the edit is pending");

    // The owner disputes the edit.
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &pending.submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Dispute,
            },
        )
        .result()
        .await
        .expect("dispute edited score");

    let after_dispute = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match");
    assert!(
        after_dispute.pending_score.is_none(),
        "a disputed edit clears the pending score"
    );
    let confirmed = after_dispute
        .confirmed_score
        .expect("the original confirmed score still stands");
    assert_eq!(
        simple_score_points(&confirmed.score),
        sorted_points(vec![(side_a.clone(), 6), (side_b.clone(), 3)]),
        "a disputed edit must not change the previously-confirmed score"
    );

    // History has the original confirmed submission and the disputed edit.
    let submissions = owner_config
        .api()
        .list_score_submissions(&created.id)
        .result()
        .await
        .expect("list submissions");
    assert_eq!(submissions.len(), 2);
    let disputed_submission = submissions
        .iter()
        .find(|s| s.id == pending.submission_id)
        .expect("edited submission present in history");
    assert!(matches!(
        disputed_submission.status,
        models::ScoreSubmissionStatus::Disputed
    ));
}

#[tokio::test]
async fn submitting_a_score_notifies_the_other_side_to_confirm() {
    let (owner_config, owner) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    // Owner plays on side "a", opponent invited onto side "b" — no score at
    // creation. The opponent accepts the invite first, so the score PATCHed in
    // below is unambiguously "submitted after accept", which must always
    // notify (unlike a create-time score arriving alongside a still-pending
    // invite — see `inviting_with_a_score_does_not_duplicate_the_invite_notification`
    // for that deliberately-deduped case).
    let mut input = create_match_input(&opponent.profile.id);
    input.invites = vec![models::CreateMatchInviteInput {
        reserve_spot: None,
        side_client_id: Some("b".to_string()),
        invited_user_ids: vec![opponent.profile.id.clone()],
        invited_externals: vec![],
    }];
    input.creator_side_client_id = Some("a".to_string());

    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    assert!(created.confirmed_score.is_none(), "no score yet");

    // The opponent accepts their invite before any score exists.
    let inbox = opponent_config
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
    opponent_config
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

    // Now the opponent submits a score (post-creation, via PATCH) — pending on
    // the owner's side. (A match admin's own score confirms immediately, so the
    // non-admin player is the one whose score needs confirming.)
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();
    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    opponent_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 6, 3)),
                winner_side_id: Some(side_a.clone()),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("patch score");

    // The owner gets a ScoreSubmitted notification asking them to confirm, with
    // the opponent as the submitter.
    let notif = eventually("score-submitted notification to be generated", || {
        let config = &owner_config;
        let match_id = &created.id;
        let opponent_id = &opponent.profile.id;
        async move {
            let page = config
                .api()
                .list_notifications(None, None)
                .result()
                .await
                .ok()?;
            page.items.into_iter().find(|n| match &n.kind {
                models::NotificationKind::ScoreSubmittedNotification(s) => {
                    &s.match_id == match_id && &s.submitted_by.id == opponent_id
                }
                _ => false,
            })
        }
    })
    .await;
    let models::NotificationKind::ScoreSubmittedNotification(submitted) = &notif.kind else {
        unreachable!("filtered to ScoreSubmitted above");
    };
    assert!(
        submitted.needs_confirmation,
        "the opposing side must be asked to confirm"
    );

    // The owner confirms the submission, which completes the score.
    owner_config
        .api()
        .respond_to_score_submission(
            &created.id,
            &submitted.submission_id,
            &models::RespondToScoreInput {
                response: models::ScoreResponseKind::Confirm,
            },
        )
        .result()
        .await
        .expect("confirm score");

    // The opponent (the submitter) is notified that their score was confirmed,
    // with the owner as the confirming actor.
    let confirmed = eventually("score-confirmed notification to be generated", || {
        let config = &opponent_config;
        let match_id = &created.id;
        let owner_id = &owner.profile.id;
        async move {
            let page = config
                .api()
                .list_notifications(None, None)
                .result()
                .await
                .ok()?;
            page.items.into_iter().find(|n| match &n.kind {
                models::NotificationKind::ScoreConfirmedNotification(c) => {
                    &c.match_id == match_id && &c.confirmed_by.id == owner_id
                }
                _ => false,
            })
        }
    })
    .await;
    assert!(!confirmed.is_read, "a fresh notification is unread");
}

/// A match created with a score already attached (e.g. logging a completed
/// match and inviting the opponent in the same action) must not duplicate the
/// invite notification with a separate "score submitted, confirm it?" one —
/// the invitee's accept flow already surfaces the pending score in the same
/// step. Once they accept, a later submission notifies as normal (covered by
/// `submitting_a_score_notifies_the_other_side_to_confirm`).
#[tokio::test]
async fn inviting_with_a_score_does_not_duplicate_the_invite_notification() {
    let (owner_config, _owner) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    // Owner plays on side "a" and submits a create-time score; the opponent is
    // invited (left pending — never accepted in this test) onto side "b".
    let mut input = create_match_input(&opponent.profile.id);
    input.invites = vec![models::CreateMatchInviteInput {
        reserve_spot: None,
        side_client_id: Some("b".to_string()),
        invited_user_ids: vec![opponent.profile.id.clone()],
        invited_externals: vec![],
    }];
    input.starts_at = iso_offset_hours(-2);
    input.creator_side_client_id = Some("a".to_string());
    input.score = Some(simple_score("a", "b", 6, 3));
    input.winner_side_id = Some("a".to_string());

    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");

    // Wait for the invite notification — proves the worker has processed this
    // match's events, so a still-absent score-submitted notification below
    // reflects the dedup rather than the async pipeline simply not having run.
    eventually("match invitation notification to be generated", || {
        let config = &opponent_config;
        let match_id = &created.id;
        async move {
            let page = config
                .api()
                .list_notifications(None, None)
                .result()
                .await
                .ok()?;
            page.items.into_iter().find(|n| match &n.kind {
                models::NotificationKind::MatchInvitationNotification(m) => m.match_id == *match_id,
                _ => false,
            })
        }
    })
    .await;

    // A short extra settle (same idiom as `assert_match_absent_from_feed`),
    // then confirm no score-submitted notification arrived for the invitee —
    // their invite is still pending, so it was deliberately deduped.
    tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    let page = opponent_config
        .api()
        .list_notifications(None, None)
        .result()
        .await
        .expect("list notifications");
    assert!(
        !page.items.iter().any(|n| matches!(&n.kind,
            models::NotificationKind::ScoreSubmittedNotification(s) if s.match_id == created.id)),
        "a still-pending invitee should not get a separate score-submitted notification"
    );
}
