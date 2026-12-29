//! Cancelling a tournament calls off the matches that haven't been completed.

use crate::support::assertions::assert_status;
use crate::support::auth::new_user;
use crate::support::live::{append_live_events_raw, netball_goal_event_json};
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

async fn match_statuses(
    config: &Configuration,
    tournament_id: &str,
) -> Vec<(String, models::MatchStatus)> {
    let listed = tournaments_tournament_id_matches_get(config, tournament_id, None, Some(50))
        .await
        .expect("list matches");
    let mut statuses = Vec::new();
    for item in listed.items {
        let match_ = matches_match_id_get(config, &item.id)
            .await
            .expect("get match");
        statuses.push((match_.id, match_.status));
    }
    statuses
}

/// Scores a goal in `match_id`, which puts it in progress.
async fn score_a_goal(config: &Configuration, match_id: &str) {
    let match_ = matches_match_id_get(config, match_id)
        .await
        .expect("get match");
    let goal = netball_goal_event_json(&match_.sides[0].id, false);
    append_live_events_raw(config, match_id, 0, vec![goal]).await;
}

#[tokio::test]
async fn cancelling_a_tournament_cancels_its_unfinished_matches() {
    let (owner, _) = new_user().await;
    let (stranger, _) = new_user().await;
    let mut input = models::CreateTournamentInput::new(
        models::MatchType::Netball,
        "Club league".to_string(),
        String::new(),
        models::TournamentFormat::League,
        models::TournamentEntryAudience::Players,
        2,
        crate::support::matches::iso_offset_hours(24),
        "Europe/London".to_string(),
        models::TournamentSeeding::Random,
    );
    input.team_formation = Some("manual".to_string());
    let tournament = tournaments_post(&owner, input)
        .await
        .expect("create tournament");

    // Three one-guest squads make three fixtures.
    for (squad, name) in [(0, "Sam"), (1, "Alex"), (2, "Kit")] {
        let mut guest = models::AddTournamentEntryInput::new(String::new());
        guest.guest_name = Some(name.to_string());
        let entry = tournaments_tournament_id_entries_post(&owner, &tournament.id, guest)
            .await
            .expect("add guest");
        tournaments_tournament_id_entries_entrant_id_squad_post(
            &owner,
            &tournament.id,
            &entry.entrant_id,
            models::AssignTournamentEntrySquadInput::new(squad),
        )
        .await
        .expect("assign squad");
        tournaments_tournament_id_squads_squad_put(
            &owner,
            &tournament.id,
            squad,
            models::SetSquadLabelInput::new(name.to_string(), "red".to_string()),
        )
        .await
        .expect("label squad");
    }
    tournaments_tournament_id_start_post(&owner, &tournament.id)
        .await
        .expect("start");

    let ids: Vec<String> = match_statuses(&owner, &tournament.id)
        .await
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let [finished, live, unplayed] = &ids[..] else {
        panic!("expected three fixtures, got {}", ids.len());
    };
    score_a_goal(&owner, finished).await;
    let score = matches_match_id_score_get(&owner, finished)
        .await
        .expect("get score");
    let mut update = models::UpdateMatchInput::new();
    update.status = Some(models::MatchStatus::Completed);
    update.score = Some(Box::new(score));
    matches_match_id_patch(&owner, finished, update)
        .await
        .expect("finish match");
    score_a_goal(&owner, live).await;

    let res = tournaments_tournament_id_cancel_post(&stranger, &tournament.id).await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);

    let cancelled = tournaments_tournament_id_cancel_post(&owner, &tournament.id)
        .await
        .expect("cancel");
    assert_eq!(cancelled.status, "cancelled");

    let statuses = match_statuses(&owner, &tournament.id).await;
    for (id, expected) in [
        (finished, models::MatchStatus::Completed),
        (live, models::MatchStatus::Cancelled),
        (unplayed, models::MatchStatus::Cancelled),
    ] {
        assert!(statuses.contains(&(id.clone(), expected)), "{statuses:?}");
    }

    // Repeating it is harmless.
    tournaments_tournament_id_cancel_post(&owner, &tournament.id)
        .await
        .expect("cancel again");
}
