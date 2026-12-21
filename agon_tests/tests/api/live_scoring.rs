use crate::support::assertions::assert_status_with_content;
use crate::support::auth::new_user;
use crate::support::live::{
    append_live_events, football_match_input, netball_foul_event_json, netball_goal_event_json,
    netball_match_input,
};
use crate::support::matches::simple_score;
use agon_client::ApiCall;
use agon_client::models;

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

    let created = owner_config
        .api()
        .create_match(&netball_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    let snapshot = append_live_events(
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

    let score = owner_config
        .api()
        .get_match_score(&created.id)
        .result()
        .await
        .expect("get score");
    match score {
        models::Score::NetballScore(s) => {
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

    let created = owner_config
        .api()
        .create_match(&netball_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    append_live_events(
        &owner_config,
        &created.id,
        0,
        vec![
            netball_period_event_json("quarter_one_end", &[(&side_a, 12), (&side_b, 9)]),
            netball_period_event_json("quarter_two_end", &[(&side_a, 22), (&side_b, 18)]),
        ],
    )
    .await;

    let score = owner_config
        .api()
        .get_match_score(&created.id)
        .result()
        .await
        .expect("get score");
    match score {
        models::Score::NetballScore(s) => {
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

    let created = owner_config
        .api()
        .create_match(&football_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");
    let side_a = created.sides[0].id.clone();
    let side_b = created.sides[1].id.clone();

    // Live-score a single goal for side A — recording the first event
    // auto-flips a still-`scheduled` match to `in_progress`.
    append_live_events(
        &owner_config,
        &created.id,
        0,
        vec![
            football_kick_off_event_json(),
            football_goal_event_json(&side_a),
        ],
    )
    .await;

    let mid_scoring = owner_config
        .api()
        .get_match(&created.id)
        .result()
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
    let response = owner_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 4, 4)),
                ..Default::default()
            },
        )
        .result()
        .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::CONFLICT,
        "doesn't match the match's live result",
    );

    // The rejected attempt left the live-scored detail untouched.
    let score = owner_config
        .api()
        .get_match_score(&created.id)
        .result()
        .await
        .expect("get score");
    match score {
        models::Score::FootballScore(s) => assert_eq!(s.score.get(&side_a), Some(&1)),
        other => panic!("expected a football score, got {other:?}"),
    }

    // `override_live_score` submits it anyway — the explicit escape hatch —
    // and, like any genuinely new score, completes the match.
    let overridden = owner_config
        .api()
        .update_match(
            &created.id,
            &models::UpdateMatchInput {
                score: Some(simple_score(&side_a, &side_b, 4, 4)),
                override_live_score: Some(true),
                ..Default::default()
            },
        )
        .result()
        .await
        .expect("override the live score");
    assert_eq!(
        overridden.confirmed_score.as_ref().unwrap().winner_side_id,
        None,
        "overriding 1-0 with 4-4 must clear the live winner"
    );
    assert!(matches!(overridden.status, models::MatchStatus::Completed));
}
