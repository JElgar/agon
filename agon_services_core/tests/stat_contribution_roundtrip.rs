//! The stats write path (`Dao::reconcile_match_contribution`) against DynamoDB
//! Local. See `netball_score_record_roundtrip.rs` for how to run it.

mod common;

use agon_services_core::dao::records::{HeartRateSampleRecord, MetricSamplesRecord, UserRecord};
use agon_services_core::dao::stats::{MatchContribution, MatchOutcome};
use common::local_env;

fn unique(prefix: &str) -> String {
    format!(
        "{prefix}-{}",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
    )
}

/// A watch's metric batch creates the contribution item before the match has a
/// score, without any of the result attributes. Confirming the score must
/// still credit the player, keep the metrics, and follow a later re-score.
#[tokio::test]
async fn a_player_with_watch_metrics_is_still_credited() {
    let Some(env) = local_env().await else {
        eprintln!("skipping: see netball_score_record_roundtrip.rs's header for setup.");
        return;
    };
    let user_id = unique("test-stats-user");
    let match_id = unique("test-stats-match");
    let email = format!("{user_id}@example.com");
    env.dao
        .create_user(
            &user_id,
            &UserRecord {
                id: user_id.clone(),
                email,
                name: "Stats".into(),
                profile_image_url: None,
                follower_count: 0,
                following_count: 0,
                unread_count: 0,
                stats: Default::default(),
                ratings: Default::default(),
                created_at: "2026-01-01T00:00:00.000Z".into(),
                is_admin: false,
            },
        )
        .await
        .expect("create user");

    env.dao
        .append_metric_batch(
            &match_id,
            &user_id,
            "2026-01-01T10:00:00Z",
            MetricSamplesRecord::HeartRate(vec![HeartRateSampleRecord {
                offset_s: 0,
                bpm: 150,
            }]),
            "2026-01-01T10:05:00Z",
        )
        .await
        .expect("append heart rate");

    let reconcile = async |outcome| {
        env.dao
            .reconcile_match_contribution(
                &match_id,
                &user_id,
                "football",
                &MatchContribution { outcome },
            )
            .await
    };
    let football = async || {
        env.dao
            .get_user(&user_id)
            .await
            .expect("get_user")
            .expect("user exists")
            .stats
            .football
            .unwrap_or_default()
    };

    // A like on the still-unscored match, then the confirmed score.
    reconcile(None).await.expect("unscored");
    reconcile(Some(MatchOutcome::Won)).await.expect("confirmed");
    let stats = football().await;
    assert_eq!((stats.matches_played, stats.wins, stats.losses), (1, 1, 0));

    reconcile(Some(MatchOutcome::Lost))
        .await
        .expect("re-scored");
    let stats = football().await;
    assert_eq!((stats.matches_played, stats.wins, stats.losses), (1, 0, 1));

    let metrics = env
        .dao
        .get_metrics_summary(&match_id, &user_id)
        .await
        .expect("metrics")
        .expect("metrics kept");
    assert_eq!(metrics.heart_rate.expect("heart rate").max_bpm, 150);
}
