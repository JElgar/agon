use crate::support::auth::new_user;
use crate::support::matches::{
    accept_match_invitation, grant_side_admin, match_between, side_id_for_user, simple_score,
};
use crate::support::stats::assert_matches_played_reaches;
use openapi::apis::default_api::*;
use openapi::models;

// ---------------------------------------------------------------------------
// Lifetime record: draws
// ---------------------------------------------------------------------------
//
// `accepting_a_normal_invite_updates_feed_and_stats`/
// `accepting_a_link_invite_updates_feed_and_stats` cover the core
// matches_played/win_percentage path. This covers a match with no winner.

/// A match confirmed with no winner is a draw for every participant: neither
/// side's win nor loss is credited, only `draws`.
#[tokio::test]
async fn a_drawn_match_credits_draws_not_wins_or_losses() {
    let (owner_config, owner) = new_user().await;
    let (opponent_config, opponent) = new_user().await;

    let created = matches_post(
        &owner_config,
        match_between("Drawn Match", &[&owner.profile.id], &[&opponent.profile.id]),
    )
    .await
    .expect("create match");
    accept_match_invitation(&opponent_config, &created.id).await;

    let side_a = side_id_for_user(&created, &owner.profile.id);
    let side_b = side_id_for_user(&created, &opponent.profile.id);

    grant_side_admin(&owner_config, &created.id, &side_b, &opponent.profile.id).await;
    let updated = matches_match_id_patch(
        &opponent_config,
        &created.id,
        models::UpdateMatchInput {
            score: Some(Box::new(simple_score(&side_a, &side_b, 2, 2))),
            winner_side_id: None,
            ..Default::default()
        },
    )
    .await
    .expect("patch drawn score");
    let submission_id = updated
        .pending_score
        .expect("pending score after patch")
        .submission_id;
    matches_match_id_score_submissions_submission_id_respond_post(
        &owner_config,
        &created.id,
        &submission_id,
        models::RespondToScoreInput {
            response: models::ScoreResponseKind::Confirm,
        },
    )
    .await
    .expect("confirm drawn score");

    for (config, whose) in [(&owner_config, "owner"), (&opponent_config, "opponent")] {
        assert_matches_played_reaches(config, models::MatchType::Tennis, 1, whose).await;
        let profile = users_me_get(config).await.expect("get me").profile;
        let tennis = profile.stats.tennis.expect("tennis stats");
        assert_eq!(tennis.matches_played, 1, "{whose}");
        assert_eq!(tennis.wins, 0, "{whose} drew, so no win");
        assert_eq!(tennis.draws, 1, "{whose} drew");
        assert_eq!(tennis.losses, 0, "{whose} drew, so no loss");
    }
}
