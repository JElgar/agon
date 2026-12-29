//! A tournament's tile in the feed, through the same stream -> worker -> feed
//! pipeline as matches.

use crate::support::assertions::eventually;
use crate::support::auth::new_user;
use crate::support::feed::{assert_match_reaches_feed, feed_contains};
use crate::support::matches::{iso_offset_hours, match_between, side_id_for_user, simple_score};
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

/// A rotating tournament starting in a day, with `pool` entered.
async fn rotating_tournament(owner: &Configuration, pool: &[&str]) -> models::Tournament {
    let input = models::CreateTournamentInput::new(
        models::MatchType::Tennis,
        "Feed night".to_string(),
        String::new(),
        models::TournamentFormat::Rotating,
        models::TournamentEntryAudience::Players,
        2,
        iso_offset_hours(24),
        "Europe/London".to_string(),
        models::TournamentSeeding::Random,
    );
    let tournament = tournaments_post(owner, input)
        .await
        .expect("create rotating tournament");
    for id in pool {
        tournaments_tournament_id_entries_post(
            owner,
            &tournament.id,
            models::AddTournamentEntryInput::new(id.to_string()),
        )
        .await
        .expect("add entrant");
    }
    tournament
}

/// One round between `a` and `b`, `hours` from now.
async fn add_round(
    owner: &Configuration,
    tournament_id: &str,
    a: &str,
    b: &str,
    hours: i64,
) -> models::Match {
    let mut input = match_between("Round", &[a], &[b]);
    input.tournament_id = Some(tournament_id.to_string());
    input.starts_at = iso_offset_hours(hours);
    matches_post(owner, input).await.expect("create round")
}

/// Poll the viewer's feed until the tournament's tile satisfies `ready`.
async fn tile_where(
    config: &Configuration,
    tournament_id: &str,
    what: &str,
    ready: impl Fn(&models::FeedItemFeedTournament) -> bool,
) -> models::FeedItemFeedTournament {
    let ready = &ready;
    eventually(what, || async move {
        let page = feed_get(config, None, Some(50), None, None, None, None)
            .await
            .ok()?;
        page.items.into_iter().find_map(|item| match item {
            models::FeedItem::Tournament(t) if t.id == tournament_id && ready(&t) => Some(*t),
            _ => None,
        })
    })
    .await
}

/// An open tournament shows its entrants a tile saying who is in and that
/// they are too.
#[tokio::test]
async fn an_open_tournament_reaches_an_entrants_feed() {
    let (owner, owner_user) = new_user().await;
    let (player, player_user) = new_user().await;
    let tournament =
        rotating_tournament(&owner, &[&owner_user.profile.id, &player_user.profile.id]).await;

    let tile = tile_where(&player, &tournament.id, "the open tournament's tile", |t| {
        t.tournament.entry_count == 2
    })
    .await;
    assert_eq!(tile.tournament.status, "open");
    assert_eq!(
        tile.tournament.viewer_entry_status.as_deref(),
        Some("accepted")
    );
    assert_eq!(tile.entrant_names, vec![owner_user.profile.name.clone()]);
    assert!(tile.matches.is_empty());
}

/// Matches within a day of the first round are part of the tile; one days
/// later gets its own item, naming the tournament.
#[tokio::test]
async fn only_first_day_matches_fold_into_the_tile() {
    let (owner, owner_user) = new_user().await;
    let (player, player_user) = new_user().await;
    let (a, b) = (&owner_user.profile.id, &player_user.profile.id);
    let tournament = rotating_tournament(&owner, &[a, b]).await;
    tournaments_tournament_id_start_post(&owner, &tournament.id)
        .await
        .expect("start");

    let first = add_round(&owner, &tournament.id, a, b, 24).await;
    let later = add_round(&owner, &tournament.id, a, b, 96).await;

    assert_match_reaches_feed(&player, &later.id, "player's feed").await;
    let tile = tile_where(&player, &tournament.id, "a tile with both rounds", |t| {
        t.total_matches == 2
    })
    .await;
    assert!(!feed_contains(&player, &first.id).await);
    assert_eq!(tile.viewer_side_ids, vec![side_id_for_user(&later, b)]);

    let page = feed_get(&player, None, Some(50), None, None, None, None)
        .await
        .expect("list feed");
    let strip = page
        .items
        .iter()
        .find_map(|item| match item {
            models::FeedItem::Match(m) if m.id == later.id => m.tournament.as_ref(),
            _ => None,
        })
        .expect("the later match names its tournament");
    assert_eq!(strip.tournament_id, tournament.id);
}

/// A finished tournament's tile carries the final table.
#[tokio::test]
async fn a_finished_tournament_tile_has_the_final_table() {
    let (owner, owner_user) = new_user().await;
    let (_, player_user) = new_user().await;
    let (a, b) = (&owner_user.profile.id, &player_user.profile.id);
    let tournament = rotating_tournament(&owner, &[a, b]).await;
    tournaments_tournament_id_start_post(&owner, &tournament.id)
        .await
        .expect("start");

    let round = add_round(&owner, &tournament.id, a, b, 24).await;
    let (side_a, side_b) = (side_id_for_user(&round, a), side_id_for_user(&round, b));
    matches_match_id_patch(
        &owner,
        &round.id,
        models::UpdateMatchInput {
            score: Some(Box::new(simple_score(&side_a, &side_b, 6, 3))),
            winner_side_id: Some(side_a.clone()),
            ..Default::default()
        },
    )
    .await
    .expect("score the round");
    tournaments_tournament_id_end_post(&owner, &tournament.id)
        .await
        .expect("end");

    let tile = tile_where(&owner, &tournament.id, "the finished tile", |t| {
        t.tournament.status == "completed"
    })
    .await;
    assert_eq!(tile.leaders_count, 1);
    let winner = tile.standings.first().expect("a table");
    assert_eq!(&winner.entrant_id, a);
    assert_eq!(winner.won, 1);
    assert!(winner.is_viewer);
}
