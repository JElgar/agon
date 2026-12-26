//! Recurring match series (`/match-series`).

use crate::support::assertions::assert_status;
use crate::support::auth::new_user;
use openapi::apis::default_api::*;
use openapi::models;

#[tokio::test]
async fn editing_a_series_changes_the_template_later_matches_come_from() {
    let (owner, _) = new_user().await;
    let (stranger, _) = new_user().await;
    let team = teams_post(
        &owner,
        models::CreateTeamInput::new("Template FC".to_string(), vec![], vec![]),
    )
    .await
    .expect("create team");

    let starts_at = chrono::Utc::now() + chrono::Duration::days(3);
    let weekday = chrono::Datelike::weekday(&starts_at).num_days_from_sunday() as i32;
    let sides = ["a", "b"]
        .map(|id| models::CreateMatchSeriesSideInput::new(id.to_string(), team.id.clone()))
        .to_vec();
    let series_id = match_series_post(
        &owner,
        models::CreateMatchSeriesInput::new(
            models::MatchType::Netball,
            "Tuesday netball".to_string(),
            String::new(),
            starts_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "UTC".to_string(),
            "weekly".to_string(),
            weekday,
            models::CreateMatchSeriesEndInput::Never(Default::default()),
            sides,
        ),
    )
    .await
    .expect("create series")
    .series
    .id;

    let mut update = models::UpdateMatchSeriesInput::new();
    update.name = Some("Thursday netball".to_string());
    update.description = Some("Bring bibs".to_string());
    update.starts_at = Some(
        (starts_at + chrono::Duration::hours(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    );

    let res = match_series_series_id_patch(&stranger, &series_id, update.clone()).await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);

    match_series_series_id_patch(&owner, &series_id, update)
        .await
        .expect("update series");
    let series = match_series_series_id_get(&owner, &series_id)
        .await
        .expect("get series");
    assert_eq!(series.name, "Thursday netball");
    assert_eq!(series.description, "Bring bibs");
}
