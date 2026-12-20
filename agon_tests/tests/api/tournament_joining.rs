//! Players entering a players tournament themselves: through a join link, the
//! open-join policy (with or without approval), leaving again, and guests in a
//! squad tournament.

use crate::support::assertions::{assert_status, assert_status_with_content};
use crate::support::auth::new_user;
use agon_client::Client;
use agon_client::api::*;
use agon_client::models;

async fn players_tournament(
    owner: &Client,
    format: models::TournamentFormat,
    max: Option<u32>,
) -> models::Tournament {
    let mut input = models::CreateTournamentInput {
        match_type: models::MatchType::Netball,
        name: "Club night".to_string(),
        description: String::new(),
        format,
        match_format: None,
        entry_audience: models::TournamentEntryAudience::Players,
        team_formation: None,
        team_formation_auto_by: None,
        squad_size: None,
        min_teams: 2,
        max_teams: None,
        location: None,
        frequency: None,
        weekday: None,
        first_round_starts_at: crate::support::matches::iso_offset_hours(24),
        timezone: "Europe/London".to_string(),
        points_win: None,
        points_draw: None,
        points_loss: None,
        seeding: models::TournamentSeeding::Random,
        generation: None,
        open_join: None,
    };
    input.max_teams = max;
    if format == models::TournamentFormat::League {
        input.team_formation = Some("manual".to_string());
    }
    tournaments_post(owner, input)
        .await
        .expect("create players tournament")
}

fn join_input(token: Option<&str>) -> models::JoinTournamentInput {
    let mut input = models::JoinTournamentInput::default();
    input.token = token.map(str::to_string);
    input
}

async fn entry_statuses(config: &Client, tournament_id: &str) -> Vec<(String, String)> {
    tournaments_tournament_id_entries_get(config, tournament_id, None, Some(50))
        .await
        .expect("list entries")
        .items
        .into_iter()
        .map(|e| (e.entrant_id, e.status))
        .collect()
}

/// A new tournament is private: without a link nobody can join, and a link
/// lets anyone in until it is revoked.
#[tokio::test]
async fn a_private_tournament_is_joined_through_a_join_link() {
    let (owner, _) = new_user().await;
    let (player, player_user) = new_user().await;
    let (late, _) = new_user().await;
    let tournament = players_tournament(&owner, models::TournamentFormat::Rotating, None).await;
    assert!(tournament.open_join.is_none());

    let res = tournaments_tournament_id_join_post(&player, &tournament.id, join_input(None)).await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "private");

    // Only an admin can make a link.
    let res = tournaments_tournament_id_join_links_post(&player, &tournament.id).await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);
    let link = tournaments_tournament_id_join_links_post(&owner, &tournament.id)
        .await
        .expect("create join link");

    // Asking again reuses the active link.
    let again = tournaments_tournament_id_join_links_post(&owner, &tournament.id)
        .await
        .expect("create join link again");
    assert_eq!(link.id, again.id);

    // Anyone can preview it before signing in.
    let public = Client::anonymous(&std::env::var("AGON_SERVICE_URL").unwrap()).unwrap();
    let preview = tournament_join_links_by_token_token_get(&public, &link.token)
        .await
        .expect("preview");
    assert_eq!(preview.tournament_id, tournament.id);
    assert_eq!(preview.status, "open");

    let entry =
        tournaments_tournament_id_join_post(&player, &tournament.id, join_input(Some(&link.token)))
            .await
            .expect("join through link");
    assert_eq!(entry.status, "accepted");
    assert_eq!(entry.entrant_id, player_user.profile.id);
    let res =
        tournaments_tournament_id_join_post(&player, &tournament.id, join_input(Some(&link.token)))
            .await;
    assert_status(res, reqwest::StatusCode::CONFLICT);

    let after = tournaments_tournament_id_get(&owner, &tournament.id)
        .await
        .expect("get tournament");
    assert_eq!(after.entry_count, 1);

    tournaments_tournament_id_join_links_join_link_id_delete(&owner, &tournament.id, &link.id)
        .await
        .expect("revoke link");
    let res =
        tournaments_tournament_id_join_post(&late, &tournament.id, join_input(Some(&link.token)))
            .await;
    assert_status(res, reqwest::StatusCode::NOT_FOUND);
}

/// An open tournament lets anyone join straight away, up to its maximum, and
/// players can leave while it's still open.
#[tokio::test]
async fn an_open_tournament_takes_players_up_to_its_maximum() {
    let (owner, _) = new_user().await;
    let (a, a_user) = new_user().await;
    let (b, _) = new_user().await;
    let (c, _) = new_user().await;
    let tournament = players_tournament(&owner, models::TournamentFormat::Rotating, Some(2)).await;

    let res = tournaments_tournament_id_open_join_put(
        &a,
        &tournament.id,
        models::OpenJoinPolicyInput {
            audience: models::OpenJoinAudience::Individuals,
            min_matches_played: None,
            requires_approval: false,
            max_open_spots: None,
        },
    )
    .await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);
    let opened = tournaments_tournament_id_open_join_put(
        &owner,
        &tournament.id,
        models::OpenJoinPolicyInput {
            audience: models::OpenJoinAudience::Individuals,
            min_matches_played: None,
            requires_approval: false,
            max_open_spots: None,
        },
    )
    .await
    .expect("open tournament");
    assert!(opened.open_join.is_some());

    for config in [&a, &b] {
        let entry = tournaments_tournament_id_join_post(config, &tournament.id, join_input(None))
            .await
            .expect("join open tournament");
        assert_eq!(entry.status, "accepted");
    }
    let res = tournaments_tournament_id_join_post(&c, &tournament.id, join_input(None)).await;
    assert_status_with_content(res, reqwest::StatusCode::CONFLICT, "full");

    // A leaves, which frees the spot for C.
    tournaments_tournament_id_leave_post(&a, &tournament.id)
        .await
        .expect("leave");
    assert!(
        !entry_statuses(&owner, &tournament.id)
            .await
            .iter()
            .any(|(id, _)| id == &a_user.profile.id)
    );
    tournaments_tournament_id_join_post(&c, &tournament.id, join_input(None))
        .await
        .expect("join after a spot frees up");

    // Closing it again stops new joins.
    tournaments_tournament_id_open_join_delete(&owner, &tournament.id)
        .await
        .expect("close tournament");
    let res = tournaments_tournament_id_join_post(&a, &tournament.id, join_input(None)).await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "private");
}

/// With approval required, joining files a request that only counts once an
/// admin approves it; declining removes it.
#[tokio::test]
async fn asking_to_join_waits_for_an_admin() {
    let (owner, _) = new_user().await;
    let (a, a_user) = new_user().await;
    let (b, b_user) = new_user().await;
    let tournament = players_tournament(&owner, models::TournamentFormat::Rotating, None).await;
    let mut policy = models::OpenJoinPolicyInput {
        audience: models::OpenJoinAudience::Individuals,
        min_matches_played: None,
        requires_approval: false,
        max_open_spots: None,
    };
    policy.requires_approval = true;
    tournaments_tournament_id_open_join_put(&owner, &tournament.id, policy)
        .await
        .expect("open with approval");

    for config in [&a, &b] {
        let entry = tournaments_tournament_id_join_post(config, &tournament.id, join_input(None))
            .await
            .expect("ask to join");
        assert_eq!(entry.status, "requested");
    }
    let res = tournaments_tournament_id_join_post(&a, &tournament.id, join_input(None)).await;
    assert_status_with_content(res, reqwest::StatusCode::CONFLICT, "already asked");
    let pending = tournaments_tournament_id_get(&owner, &tournament.id)
        .await
        .expect("get tournament");
    assert_eq!(pending.entry_count, 0);

    // Only an admin can approve.
    let res = tournaments_tournament_id_entries_entrant_id_approve_post(
        &b,
        &tournament.id,
        &a_user.profile.id,
    )
    .await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);
    let approved = tournaments_tournament_id_entries_entrant_id_approve_post(
        &owner,
        &tournament.id,
        &a_user.profile.id,
    )
    .await
    .expect("approve");
    assert_eq!(approved.status, "accepted");
    tournaments_tournament_id_entries_entrant_id_delete(&owner, &tournament.id, &b_user.profile.id)
        .await
        .expect("decline");

    let after = tournaments_tournament_id_get(&owner, &tournament.id)
        .await
        .expect("get tournament");
    assert_eq!(after.entry_count, 1);
    assert_eq!(
        entry_statuses(&owner, &tournament.id).await,
        vec![(a_user.profile.id.clone(), "accepted".to_string())]
    );
}

/// Once started, nobody joins or leaves by themselves.
#[tokio::test]
async fn nobody_joins_after_the_start() {
    let (owner, owner_user) = new_user().await;
    let (a, a_user) = new_user().await;
    let (late, _) = new_user().await;
    let tournament = players_tournament(&owner, models::TournamentFormat::Rotating, None).await;
    tournaments_tournament_id_open_join_put(
        &owner,
        &tournament.id,
        models::OpenJoinPolicyInput {
            audience: models::OpenJoinAudience::Individuals,
            min_matches_played: None,
            requires_approval: false,
            max_open_spots: None,
        },
    )
    .await
    .expect("open tournament");
    tournaments_tournament_id_entries_post(
        &owner,
        &tournament.id,
        models::AddTournamentEntryInput {
            entrant_id: owner_user.profile.id.clone(),
            seed: None,
            guest_name: None,
        },
    )
    .await
    .expect("add owner");
    tournaments_tournament_id_join_post(&a, &tournament.id, join_input(None))
        .await
        .expect("join");
    tournaments_tournament_id_start_post(&owner, &tournament.id)
        .await
        .expect("start");

    let res = tournaments_tournament_id_join_post(&late, &tournament.id, join_input(None)).await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "started");
    let res = tournaments_tournament_id_leave_post(&a, &tournament.id).await;
    assert_status(res, reqwest::StatusCode::BAD_REQUEST);
    assert!(
        entry_statuses(&owner, &tournament.id)
            .await
            .iter()
            .any(|(id, _)| id == &a_user.profile.id)
    );
}

/// A teams tournament can't be opened to individuals.
#[tokio::test]
async fn a_teams_tournament_cannot_be_opened_to_individuals() {
    let (owner, _) = new_user().await;
    let input = models::CreateTournamentInput {
        match_type: models::MatchType::Netball,
        name: "Club cup".to_string(),
        description: String::new(),
        format: models::TournamentFormat::Knockout,
        match_format: None,
        entry_audience: models::TournamentEntryAudience::Teams,
        team_formation: None,
        team_formation_auto_by: None,
        squad_size: None,
        min_teams: 2,
        max_teams: None,
        location: None,
        frequency: None,
        weekday: None,
        first_round_starts_at: crate::support::matches::iso_offset_hours(24),
        timezone: "Europe/London".to_string(),
        points_win: None,
        points_draw: None,
        points_loss: None,
        seeding: models::TournamentSeeding::Random,
        generation: None,
        open_join: None,
    };
    let tournament = tournaments_post(&owner, input).await.expect("create");
    let res = tournaments_tournament_id_open_join_put(
        &owner,
        &tournament.id,
        models::OpenJoinPolicyInput {
            audience: models::OpenJoinAudience::Individuals,
            min_matches_played: None,
            requires_approval: false,
            max_open_spots: None,
        },
    )
    .await;
    assert_status(res, reqwest::StatusCode::BAD_REQUEST);
    let res = tournaments_tournament_id_join_links_post(&owner, &tournament.id).await;
    assert_status(res, reqwest::StatusCode::BAD_REQUEST);
}

/// A squad tournament takes guests too, and they play in its matches under
/// their name.
#[tokio::test]
async fn a_squad_tournament_takes_guests() {
    let (owner, owner_user) = new_user().await;
    let tournament = players_tournament(&owner, models::TournamentFormat::League, None).await;
    let mut guest = models::AddTournamentEntryInput {
        entrant_id: String::new(),
        seed: None,
        guest_name: None,
    };
    guest.guest_name = Some("Sam".to_string());
    let guest_entry = tournaments_tournament_id_entries_post(&owner, &tournament.id, guest)
        .await
        .expect("add guest");
    assert_eq!(guest_entry.display_name.as_deref(), Some("Sam"));
    tournaments_tournament_id_entries_post(
        &owner,
        &tournament.id,
        models::AddTournamentEntryInput {
            entrant_id: owner_user.profile.id.clone(),
            seed: None,
            guest_name: None,
        },
    )
    .await
    .expect("add owner");

    for (squad, entrant, name, colour) in [
        (0, &guest_entry.entrant_id, "Reds", "red"),
        (1, &owner_user.profile.id, "Blues", "blue"),
    ] {
        tournaments_tournament_id_entries_entrant_id_squad_post(
            &owner,
            &tournament.id,
            entrant,
            models::AssignTournamentEntrySquadInput { squad },
        )
        .await
        .expect("assign squad");
        tournaments_tournament_id_squads_squad_put(
            &owner,
            &tournament.id,
            squad,
            models::SetSquadLabelInput {
                name: name.to_string(),
                colour: colour.to_string(),
            },
        )
        .await
        .expect("label squad");
    }
    tournaments_tournament_id_start_post(&owner, &tournament.id)
        .await
        .expect("start");

    let matches = tournaments_tournament_id_matches_get(&owner, &tournament.id, None, Some(50))
        .await
        .expect("list matches");
    let first = matches.items.first().expect("a fixture");
    let match_ = matches_match_id_get(&owner, &first.id)
        .await
        .expect("get match");
    let guest = match_
        .players
        .iter()
        .find_map(|p| match &p.member {
            models::Member::External(m) if m.id == guest_entry.entrant_id => Some(m),
            _ => None,
        })
        .expect("the guest plays in the fixture under their entry id");
    assert_eq!(guest.display_name, "Sam");
}
