//! Players entering a players tournament themselves: through a join link, the
//! open-join policy (with or without approval), leaving again, and guests in a
//! squad tournament.

use crate::support::assertions::{assert_status, assert_status_with_content};
use crate::support::auth::new_user;
use agon_client::ApiCall;
use agon_client::Client;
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
    owner
        .api()
        .create_tournament(&input)
        .result()
        .await
        .expect("create players tournament")
}

fn join_input(token: Option<&str>) -> models::JoinTournamentInput {
    let mut input = models::JoinTournamentInput::default();
    input.token = token.map(str::to_string);
    input
}

async fn entry_statuses(config: &Client, tournament_id: &str) -> Vec<(String, String)> {
    config
        .api()
        .list_tournament_entries(tournament_id, None, Some(50))
        .result()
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

    let res = player
        .api()
        .join_tournament(&tournament.id, &join_input(None))
        .result()
        .await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "private");

    // Only an admin can make a link.
    let res = player
        .api()
        .create_tournament_join_link(&tournament.id)
        .result()
        .await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);
    let link = owner
        .api()
        .create_tournament_join_link(&tournament.id)
        .result()
        .await
        .expect("create join link");

    // Asking again reuses the active link.
    let again = owner
        .api()
        .create_tournament_join_link(&tournament.id)
        .result()
        .await
        .expect("create join link again");
    assert_eq!(link.id, again.id);

    // Anyone can preview it before signing in.
    let public = Client::anonymous(&std::env::var("AGON_SERVICE_URL").unwrap()).unwrap();
    let preview = public
        .api()
        .get_tournament_join_link_preview(&link.token)
        .result()
        .await
        .expect("preview");
    assert_eq!(preview.tournament_id, tournament.id);
    assert_eq!(preview.status, "open");

    let entry = player
        .api()
        .join_tournament(&tournament.id, &join_input(Some(&link.token)))
        .result()
        .await
        .expect("join through link");
    assert_eq!(entry.status, "accepted");
    assert_eq!(entry.entrant_id, player_user.profile.id);
    let res = player
        .api()
        .join_tournament(&tournament.id, &join_input(Some(&link.token)))
        .result()
        .await;
    assert_status(res, reqwest::StatusCode::CONFLICT);

    let after = owner
        .api()
        .get_tournament(&tournament.id)
        .result()
        .await
        .expect("get tournament");
    assert_eq!(after.entry_count, 1);

    owner
        .api()
        .revoke_tournament_join_link(&tournament.id, &link.id)
        .result()
        .await
        .expect("revoke link");
    let res = late
        .api()
        .join_tournament(&tournament.id, &join_input(Some(&link.token)))
        .result()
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

    let res = a
        .api()
        .set_tournament_open_join(
            &tournament.id,
            &models::OpenJoinPolicyInput {
                audience: models::OpenJoinAudience::Individuals,
                min_matches_played: None,
                requires_approval: false,
                max_open_spots: None,
            },
        )
        .result()
        .await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);
    let opened = owner
        .api()
        .set_tournament_open_join(
            &tournament.id,
            &models::OpenJoinPolicyInput {
                audience: models::OpenJoinAudience::Individuals,
                min_matches_played: None,
                requires_approval: false,
                max_open_spots: None,
            },
        )
        .result()
        .await
        .expect("open tournament");
    assert!(opened.open_join.is_some());

    for config in [&a, &b] {
        let entry = config
            .api()
            .join_tournament(&tournament.id, &join_input(None))
            .result()
            .await
            .expect("join open tournament");
        assert_eq!(entry.status, "accepted");
    }
    let res = c
        .api()
        .join_tournament(&tournament.id, &join_input(None))
        .result()
        .await;
    assert_status_with_content(res, reqwest::StatusCode::CONFLICT, "full");

    // A leaves, which frees the spot for C.
    a.api()
        .leave_tournament(&tournament.id)
        .result()
        .await
        .expect("leave");
    assert!(
        !entry_statuses(&owner, &tournament.id)
            .await
            .iter()
            .any(|(id, _)| id == &a_user.profile.id)
    );
    c.api()
        .join_tournament(&tournament.id, &join_input(None))
        .result()
        .await
        .expect("join after a spot frees up");

    // Closing it again stops new joins.
    owner
        .api()
        .clear_tournament_open_join(&tournament.id)
        .result()
        .await
        .expect("close tournament");
    let res = a
        .api()
        .join_tournament(&tournament.id, &join_input(None))
        .result()
        .await;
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
    owner
        .api()
        .set_tournament_open_join(&tournament.id, &policy)
        .result()
        .await
        .expect("open with approval");

    for config in [&a, &b] {
        let entry = config
            .api()
            .join_tournament(&tournament.id, &join_input(None))
            .result()
            .await
            .expect("ask to join");
        assert_eq!(entry.status, "requested");
    }
    let res = a
        .api()
        .join_tournament(&tournament.id, &join_input(None))
        .result()
        .await;
    assert_status_with_content(res, reqwest::StatusCode::CONFLICT, "already asked");
    let pending = owner
        .api()
        .get_tournament(&tournament.id)
        .result()
        .await
        .expect("get tournament");
    assert_eq!(pending.entry_count, 0);

    // Only an admin can approve.
    let res = b
        .api()
        .approve_tournament_entry(&tournament.id, &a_user.profile.id)
        .result()
        .await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);
    let approved = owner
        .api()
        .approve_tournament_entry(&tournament.id, &a_user.profile.id)
        .result()
        .await
        .expect("approve");
    assert_eq!(approved.status, "accepted");
    owner
        .api()
        .withdraw_tournament_entry(&tournament.id, &b_user.profile.id)
        .result()
        .await
        .expect("decline");

    let after = owner
        .api()
        .get_tournament(&tournament.id)
        .result()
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
    owner
        .api()
        .set_tournament_open_join(
            &tournament.id,
            &models::OpenJoinPolicyInput {
                audience: models::OpenJoinAudience::Individuals,
                min_matches_played: None,
                requires_approval: false,
                max_open_spots: None,
            },
        )
        .result()
        .await
        .expect("open tournament");
    owner
        .api()
        .add_tournament_entry(
            &tournament.id,
            &models::AddTournamentEntryInput {
                entrant_id: owner_user.profile.id.clone(),
                seed: None,
                guest_name: None,
            },
        )
        .result()
        .await
        .expect("add owner");
    a.api()
        .join_tournament(&tournament.id, &join_input(None))
        .result()
        .await
        .expect("join");
    owner
        .api()
        .start_tournament(&tournament.id)
        .result()
        .await
        .expect("start");

    let res = late
        .api()
        .join_tournament(&tournament.id, &join_input(None))
        .result()
        .await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "started");
    let res = a.api().leave_tournament(&tournament.id).result().await;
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
    let tournament = owner
        .api()
        .create_tournament(&input)
        .result()
        .await
        .expect("create");
    let res = owner
        .api()
        .set_tournament_open_join(
            &tournament.id,
            &models::OpenJoinPolicyInput {
                audience: models::OpenJoinAudience::Individuals,
                min_matches_played: None,
                requires_approval: false,
                max_open_spots: None,
            },
        )
        .result()
        .await;
    assert_status(res, reqwest::StatusCode::BAD_REQUEST);
    let res = owner
        .api()
        .create_tournament_join_link(&tournament.id)
        .result()
        .await;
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
    let guest_entry = owner
        .api()
        .add_tournament_entry(&tournament.id, &guest)
        .result()
        .await
        .expect("add guest");
    assert_eq!(guest_entry.display_name.as_deref(), Some("Sam"));
    owner
        .api()
        .add_tournament_entry(
            &tournament.id,
            &models::AddTournamentEntryInput {
                entrant_id: owner_user.profile.id.clone(),
                seed: None,
                guest_name: None,
            },
        )
        .result()
        .await
        .expect("add owner");

    for (squad, entrant, name, colour) in [
        (0, &guest_entry.entrant_id, "Reds", "red"),
        (1, &owner_user.profile.id, "Blues", "blue"),
    ] {
        owner
            .api()
            .assign_tournament_entry_squad(
                &tournament.id,
                entrant,
                &models::AssignTournamentEntrySquadInput { squad },
            )
            .result()
            .await
            .expect("assign squad");
        owner
            .api()
            .set_tournament_squad_label(
                &tournament.id,
                squad,
                &models::SetSquadLabelInput {
                    name: name.to_string(),
                    colour: colour.to_string(),
                },
            )
            .result()
            .await
            .expect("label squad");
    }
    owner
        .api()
        .start_tournament(&tournament.id)
        .result()
        .await
        .expect("start");

    let matches = owner
        .api()
        .list_tournament_matches(&tournament.id, None, Some(50))
        .result()
        .await
        .expect("list matches");
    let first = matches.items.first().expect("a fixture");
    let match_ = owner
        .api()
        .get_match(&first.id)
        .result()
        .await
        .expect("get match");
    let guest = match_
        .players
        .iter()
        .find_map(|p| match &p.member {
            models::Member::ExternalMember(m) if m.id == guest_entry.entrant_id => Some(m),
            _ => None,
        })
        .expect("the guest plays in the fixture under their entry id");
    assert_eq!(guest.display_name, "Sam");
}
