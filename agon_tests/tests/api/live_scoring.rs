use crate::support::assertions::assert_status_with_content;
use crate::support::auth::new_user;
use crate::support::live::{
    append_live_events_raw, football_match_input, netball_foul_event_json, netball_goal_event_json,
    netball_match_input,
};
use crate::support::matches::simple_score;
use openapi::apis::default_api::*;
use openapi::models;

fn netball_period_event_json(period: &str, scores: &[(&str, i32)]) -> serde_json::Value {
    serde_json::json!({
        "sport": "Netball",
        "kind": "Period",
        "period": period,
        "score": scores.iter().copied().collect::<std::collections::HashMap<_, _>>(),
    })
}

/// Appending `Goal`/`Foul` events (plus a `Period` marker for time-tracking)
/// derives the running score from the goals themselves — the event-by-event
/// method.
#[tokio::test]
async fn netball_event_by_event_scoring_derives_score_from_goals() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    let snapshot = append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_goal_event_json(&side_a, false),
            netball_goal_event_json(&side_a, true),
            netball_goal_event_json(&side_b, false),
            netball_foul_event_json(&side_b),
            netball_period_event_json("quarter_one_end", &[(&side_a, 3), (&side_b, 1)]),
        ],
    )
    .await;
    assert_eq!(snapshot.last_seq, 5);

    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Netball(s) => {
            assert_eq!(s.score.get(&side_a), Some(&3));
            assert_eq!(s.score.get(&side_b), Some(&1));
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(3));
            assert_eq!(s.fouls.as_ref().map(Vec::len), Some(1));
            assert!(matches!(
                s.period,
                Some(models::NetballPeriod::QuarterOneEnd)
            ));
            let quarter_one_score = s
                .period_scores
                .as_ref()
                .expect("period_scores present")
                .get("quarter_one_end")
                .expect("quarter one entry present");
            assert_eq!(quarter_one_score.get(&side_a), Some(&3));
            assert_eq!(quarter_one_score.get(&side_b), Some(&1));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }
}

/// Appending only `Period` markers (no `Goal`/`Foul` events at all) derives
/// the score purely from each marker's own `score` field — the quarter-only
/// method.
#[tokio::test]
async fn netball_quarter_only_scoring_uses_period_marker_score_directly() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, netball_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_period_event_json("quarter_one_end", &[(&side_a, 12), (&side_b, 9)]),
            netball_period_event_json("quarter_two_end", &[(&side_a, 22), (&side_b, 18)]),
        ],
    )
    .await;

    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Netball(s) => {
            assert_eq!(s.score.get(&side_a), Some(&22));
            assert_eq!(s.score.get(&side_b), Some(&18));
            // No Goal events at all — no goal-by-goal detail to hand over.
            assert_eq!(s.goals.as_ref().map(Vec::len), Some(0));
            assert!(matches!(
                s.period,
                Some(models::NetballPeriod::QuarterTwoEnd)
            ));
        }
        other => panic!("expected a netball score, got {other:?}"),
    }
}

fn football_kick_off_event_json() -> serde_json::Value {
    serde_json::json!({
        "sport": "Football",
        "kind": "Period",
        "period": "kick_off",
    })
}

fn football_goal_event_json(side_id: &str) -> serde_json::Value {
    serde_json::json!({
        "sport": "Football",
        "kind": "Goal",
        "side_id": side_id,
        "own_goal": false,
        "penalty": false,
    })
}

#[tokio::test]
async fn manual_score_conflicting_with_live_football_detail_is_rejected_even_mid_live_scoring() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&owner_config, football_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // Live-score a single goal for side A — recording the first event
    // auto-flips a still-`scheduled` match to `in_progress`.
    append_live_events_raw(
        &owner_config,
        &created.id,
        0,
        vec![
            football_kick_off_event_json(),
            football_goal_event_json(&side_a),
        ],
    )
    .await;

    let mid_scoring = matches_match_id_get(&owner_config, &created.id)
        .await
        .expect("get match");
    assert!(matches!(
        mid_scoring.status,
        models::MatchStatus::InProgress
    ));

    // A manually-entered score that disagrees with the live 1-0 — sent with
    // no `status`, the way the general result editor submits it. This used
    // to be accepted outright (the cross-check only fired when the request
    // explicitly completed the match), silently displacing the live-scored
    // detail while the match was still `in_progress`.
    let response = matches_match_id_patch(
        &owner_config,
        &created.id,
        models::UpdateMatchInput {
            score: Some(Box::new(simple_score(&side_a, &side_b, 4, 4))),
            ..Default::default()
        },
    )
    .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::CONFLICT,
        "doesn't match the match's live result",
    );

    // The rejected attempt left the live-scored detail untouched.
    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Football(s) => assert_eq!(s.score.get(&side_a), Some(&1)),
        other => panic!("expected a football score, got {other:?}"),
    }

    // `override_live_score` submits it anyway — the explicit escape hatch —
    // and, like any genuinely new score, completes the match.
    let overridden = matches_match_id_patch(
        &owner_config,
        &created.id,
        models::UpdateMatchInput {
            score: Some(Box::new(simple_score(&side_a, &side_b, 4, 4))),
            override_live_score: Some(true),
            ..Default::default()
        },
    )
    .await
    .expect("override the live score");
    assert_eq!(
        overridden.confirmed_score.as_ref().unwrap().winner_side_id,
        None,
        "overriding 1-0 with 4-4 must clear the live winner"
    );
    assert!(matches!(overridden.status, models::MatchStatus::Completed));
}

/// Padel is usually scored in tennis games, with a golden point at deuce.
#[tokio::test]
async fn a_padel_game_is_decided_by_a_golden_point() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let mut input = netball_match_input(&invitee.profile.id);
    input.match_type = models::MatchType::Padel;
    let created = matches_post(&owner_config, input)
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    let point =
        |side: &str| serde_json::json!({ "sport": "Padel", "kind": "Point", "side_id": side });
    // Three points each, then the golden point.
    let points = [
        &side_a, &side_b, &side_a, &side_b, &side_a, &side_b, &side_a,
    ]
    .map(|side| point(side))
    .to_vec();
    append_live_events_raw(&owner_config, &created.id, 0, points).await;

    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Padel(s) => {
            assert_eq!(s.sets.get(&side_a), Some(&vec![1]));
            assert!(s.game_points.is_empty());
        }
        other => panic!("expected a padel score, got {other:?}"),
    }
}

/// Any racket sport can be scored another way, such as one game to 7 points.
#[tokio::test]
async fn a_padel_match_can_be_a_single_game_to_seven() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let mut input = netball_match_input(&invitee.profile.id);
    input.match_type = models::MatchType::Padel;
    let mut format = models::PadelFormat::new(7);
    format.games_to_win = Some(1);
    input.format = Some(Box::new(models::MatchFormat::Padel(Box::new(
        models::MatchFormatPadelFormat {
            points_per_game: format.points_per_game,
            games_to_win: format.games_to_win,
            ..Default::default()
        },
    ))));
    let created = matches_post(&owner_config, input)
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();

    let points = (0..7)
        .map(|_| serde_json::json!({ "sport": "Padel", "kind": "Point", "side_id": side_a }))
        .collect();
    append_live_events_raw(&owner_config, &created.id, 0, points).await;

    let score = matches_match_id_score_get(&owner_config, &created.id)
        .await
        .expect("get score");
    match score {
        models::Score::Padel(s) => {
            assert_eq!(s.games.get(&side_a), Some(&vec![7]));
            assert_eq!(s.winner_side_id.as_ref(), Some(&side_a));
        }
        other => panic!("expected a padel score, got {other:?}"),
    }
}
