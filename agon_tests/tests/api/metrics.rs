use crate::support::auth::new_user;
use crate::support::live::football_match_input;
use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;

async fn post_metric_batch(
    config: &Client,
    match_id: &str,
    body: serde_json::Value,
) -> Result<(), agon_client::Error> {
    let batch = serde_json::from_value(body).expect("typed metric fixture");
    config
        .api()
        .append_metric_batch(match_id, &batch)
        .result()
        .await
}

async fn gps_series(
    config: &Client,
    match_id: &str,
    user_id: &str,
) -> models::PlayerMetricSeriesGpsSeries {
    let models::PlayerMetricSeries::GpsSeries(series) = config
        .api()
        .get_player_metric_series(match_id, user_id, models::MetricKind::Gps)
        .result()
        .await
        .unwrap()
    else {
        panic!("expected GPS")
    };
    series
}

fn heart_rate_batch(started_at: &str, bpms: &[u32]) -> serde_json::Value {
    serde_json::json!({
        "metric": "heart_rate",
        "started_at": started_at,
        "samples": bpms.iter().enumerate()
            .map(|(i, bpm)| serde_json::json!({ "offset_s": i as i64 * 5, "bpm": bpm }))
            .collect::<Vec<_>>(),
    })
}

fn gps_batch(started_at: &str, fixes: usize, quality: u8) -> serde_json::Value {
    serde_json::json!({
        "metric": "gps",
        "started_at": started_at,
        "samples": (0..fixes)
            .map(|i| serde_json::json!({
                "offset_s": i as i64 * 5,
                "lat": 51.5 + i as f64 * 0.00001,
                "lng": -0.12,
                "quality": quality,
            }))
            .collect::<Vec<_>>(),
    })
}

async fn match_with_owner() -> (Client, models::User, String) {
    let (owner_config, owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;
    let created = owner_config
        .api()
        .create_match(&football_match_input(&invitee.profile.id))
        .result()
        .await
        .expect("create match");
    (owner_config, owner, created.id)
}

#[tokio::test]
async fn heart_rate_and_distance_batches_build_a_summary_and_series() {
    let (config, owner, match_id) = match_with_owner().await;
    let uid = owner.profile.id;

    assert!(
        post_metric_batch(
            &config,
            &match_id,
            heart_rate_batch("2026-06-01T10:00:00.000Z", &[120, 150, 180])
        )
        .await
        .is_ok()
    );
    assert!(
        post_metric_batch(
            &config,
            &match_id,
            heart_rate_batch("2026-06-01T10:02:00.000Z", &[130, 140])
        )
        .await
        .is_ok()
    );
    assert!(
        post_metric_batch(
            &config,
            &match_id,
            serde_json::json!({
                "metric": "distance",
                "started_at": "2026-06-01T10:00:00.000Z",
                "samples": [
                    { "offset_s": 0, "metres": 10.5 },
                    { "offset_s": 5, "metres": 20.0 },
                ],
            })
        )
        .await
        .is_ok()
    );

    let summary = config
        .api()
        .get_player_metrics_summary(&match_id, &uid)
        .result()
        .await
        .unwrap();
    assert_eq!(summary.max_heart_rate_bpm, Some(180));
    assert_eq!(summary.avg_heart_rate_bpm, Some(144)); // (120+150+180+130+140)/5
    assert_eq!(summary.distance_m, Some(30.5));
    assert_eq!(summary.gps_heat_map_available, false);

    let all = config
        .api()
        .get_match_metrics_summary(&match_id)
        .result()
        .await
        .unwrap();
    assert_eq!(all.players.len(), 1);

    let models::PlayerMetricSeries::HeartRateSeries(series) = config
        .api()
        .get_player_metric_series(&match_id, &uid, models::MetricKind::HeartRate)
        .result()
        .await
        .unwrap()
    else {
        panic!("expected heart_rate")
    };
    let points = series.points;
    assert_eq!(points.len(), 5);
    assert_eq!(points[0].bpm, 120);
    assert_eq!(points[3].bpm, 130);
    let first = points[0].at.to_rfc3339();
    assert!(first.starts_with("2026-06-01T10:00:00"), "{first}");
    let fourth = points[3].at.to_rfc3339();
    assert!(fourth.starts_with("2026-06-01T10:02:00"), "{fourth}");

    let models::PlayerMetricSeries::DistanceSeries(distance) = config
        .api()
        .get_player_metric_series(&match_id, &uid, models::MetricKind::Distance)
        .result()
        .await
        .unwrap()
    else {
        panic!("expected distance")
    };
    assert_eq!(distance.points.len(), 2);
}

#[tokio::test]
async fn a_resent_batch_is_not_counted_twice() {
    let (config, owner, match_id) = match_with_owner().await;
    let uid = owner.profile.id;
    let batch = heart_rate_batch("2026-06-01T10:00:00.000Z", &[100, 200]);

    assert!(
        post_metric_batch(&config, &match_id, batch.clone())
            .await
            .is_ok()
    );
    assert!(post_metric_batch(&config, &match_id, batch).await.is_ok());

    let summary = config
        .api()
        .get_player_metrics_summary(&match_id, &uid)
        .result()
        .await
        .unwrap();
    assert_eq!(summary.avg_heart_rate_bpm, Some(150));
    let models::PlayerMetricSeries::HeartRateSeries(series) = config
        .api()
        .get_player_metric_series(&match_id, &uid, models::MetricKind::HeartRate)
        .result()
        .await
        .unwrap()
    else {
        panic!("expected heart_rate")
    };
    assert_eq!(series.points.len(), 2);
}

#[tokio::test]
async fn metrics_survive_a_score_change_on_the_match() {
    // The stats reconciler deletes a contribution with no box score unless it
    // carries metrics; a like on the match triggers a reconcile.
    let (config, owner, match_id) = match_with_owner().await;
    let uid = owner.profile.id;
    assert!(
        post_metric_batch(
            &config,
            &match_id,
            heart_rate_batch("2026-06-01T10:00:00.000Z", &[140])
        )
        .await
        .is_ok()
    );
    let (other_config, _other) = new_user().await;
    other_config
        .api()
        .like_match(&match_id)
        .result()
        .await
        .expect("like match");

    let summary = config
        .api()
        .get_player_metrics_summary(&match_id, &uid)
        .result()
        .await
        .unwrap();
    assert_eq!(summary.max_heart_rate_bpm, Some(140));
}

#[tokio::test]
async fn gps_heat_map_needs_enough_good_fixes() {
    let (config, owner, match_id) = match_with_owner().await;
    let uid = owner.profile.id;

    // Too few fixes, however good.
    assert!(
        post_metric_batch(
            &config,
            &match_id,
            gps_batch("2026-06-01T10:00:00.000Z", 10, 4)
        )
        .await
        .is_ok()
    );
    let series = gps_series(&config, &match_id, &uid).await;
    assert_eq!(series.available, false);
    assert!(series.points.is_empty());

    // Enough fixes overall, but mostly poor quality.
    assert!(
        post_metric_batch(
            &config,
            &match_id,
            gps_batch("2026-06-01T10:01:00.000Z", 100, 2)
        )
        .await
        .is_ok()
    );
    assert_eq!(gps_series(&config, &match_id, &uid).await.available, false);

    // Good fixes bring the good share above 80%.
    assert!(
        post_metric_batch(
            &config,
            &match_id,
            gps_batch("2026-06-01T10:10:00.000Z", 400, 4)
        )
        .await
        .is_ok()
    );
    let series = gps_series(&config, &match_id, &uid).await;
    assert_eq!(series.available, true);
    // Only the good fixes (10 + 400) are returned, not the 100 poor ones.
    assert_eq!(series.points.len(), 410);

    let summary = config
        .api()
        .get_player_metrics_summary(&match_id, &uid)
        .result()
        .await
        .unwrap();
    assert_eq!(summary.gps_heat_map_available, true);
}

#[tokio::test]
async fn metric_batches_are_validated() {
    let (config, _owner, match_id) = match_with_owner().await;

    let empty = serde_json::json!({
        "metric": "heart_rate",
        "started_at": "2026-06-01T10:00:00.000Z",
        "samples": [],
    });
    crate::support::assertions::assert_status(
        post_metric_batch(&config, &match_id, empty).await,
        reqwest::StatusCode::BAD_REQUEST,
    );

    let bad_latitude = serde_json::json!({
        "metric": "gps",
        "started_at": "2026-06-01T10:00:00.000Z",
        "samples": [{ "offset_s": 0, "lat": 123.0, "lng": 0.0, "quality": 4 }],
    });
    crate::support::assertions::assert_status(
        post_metric_batch(&config, &match_id, bad_latitude).await,
        reqwest::StatusCode::BAD_REQUEST,
    );

    let too_many = heart_rate_batch("2026-06-01T10:00:00.000Z", &vec![100; 501]);
    crate::support::assertions::assert_status(
        post_metric_batch(&config, &match_id, too_many).await,
        reqwest::StatusCode::BAD_REQUEST,
    );

    // A sample shaped for another metric is rejected as malformed.
    let wrong_shape = serde_json::json!({
        "metric": "distance",
        "started_at": "2026-06-01T10:00:00.000Z",
        "samples": [{ "offset_s": 0, "bpm": 120 }],
    });
    assert!(
        config
            .request(
                reqwest::Method::POST,
                &format!("/matches/{match_id}/metrics")
            )
            .unwrap()
            .json(&wrong_shape)
            .send()
            .await
            .unwrap()
            .status()
            .is_client_error()
    );
}

#[tokio::test]
async fn only_players_in_the_match_can_record_metrics() {
    let (_config, _owner, match_id) = match_with_owner().await;
    let (stranger, _user) = new_user().await;
    let batch = heart_rate_batch("2026-06-01T10:00:00.000Z", &[120]);

    crate::support::assertions::assert_status(
        post_metric_batch(&stranger, &match_id, batch.clone()).await,
        reqwest::StatusCode::FORBIDDEN,
    );
    crate::support::assertions::assert_status(
        post_metric_batch(&stranger, "no-such-match", batch).await,
        reqwest::StatusCode::NOT_FOUND,
    );
}

#[tokio::test]
async fn a_player_with_no_metrics_has_an_empty_summary() {
    let (config, owner, match_id) = match_with_owner().await;
    let uid = owner.profile.id;
    let summary = config
        .api()
        .get_player_metrics_summary(&match_id, &uid)
        .result()
        .await
        .unwrap();
    assert!(summary.max_heart_rate_bpm.is_none());
    assert!(summary.distance_m.is_none());
    assert_eq!(summary.gps_heat_map_available, false);
}
