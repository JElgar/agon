//! Converting a live match into rounds of a rotating tournament
//! (`POST /matches/{id}/convert-to-tournament`), and moving players between sides without
//! converting.
//!
//! Every test plays netball, a live-scored sport, so each round's score is
//! whatever the goals recorded on it add up to — the same source the conversion
//! endpoint reads when it ends a round.

use crate::support::assertions::{assert_status, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::live::{append_live_events, netball_goal_event_json};
use crate::support::matches::{
    accept_match_invitation, match_between, player_id_for_user, side_id_for_user,
};
use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;
use std::collections::{BTreeSet, HashMap};

struct FourPlayerMatch {
    owner: Client,
    ids: [String; 4],
    match_: models::Match,
}

impl FourPlayerMatch {
    /// The owner and `p1` on side "a", `p2` and `p3` on side "b", everyone
    /// joined, and the owner's configs kept for scoring. Index into `ids` for
    /// who is who.
    async fn start() -> Self {
        let (owner, owner_user) = new_user().await;
        let (c1, u1) = new_user().await;
        let (c2, u2) = new_user().await;
        let (c3, u3) = new_user().await;
        let ids = [
            owner_user.profile.id.clone(),
            u1.profile.id.clone(),
            u2.profile.id.clone(),
            u3.profile.id.clone(),
        ];
        let mut input = match_between("Tuesday netball", &[&ids[0], &ids[1]], &[&ids[2], &ids[3]]);
        input.match_type = models::MatchType::Netball;
        let created = owner
            .api()
            .create_match(&input)
            .result()
            .await
            .expect("create match");
        for c in [&c1, &c2, &c3] {
            accept_match_invitation(c, &created.id).await;
        }
        Self {
            owner,
            ids,
            match_: created,
        }
    }
}

/// Records `goals` for each `(side_id, count)` on `match_id`, from `last_seq`,
/// returning the new last seq.
async fn score_goals(
    config: &Client,
    match_id: &str,
    last_seq: u32,
    goals: &[(&str, usize)],
) -> u32 {
    let events: Vec<_> = goals
        .iter()
        .flat_map(|(side, n)| (0..*n).map(move |_| netball_goal_event_json(side, false)))
        .collect();
    append_live_events(config, match_id, last_seq, events)
        .await
        .last_seq
}

/// The given users' side in `match_`, as `(player id, side id)` assignment
/// entries — "put this user on that side".
fn assignments(match_: &models::Match, moves: &[(&str, &str)]) -> Vec<models::SetPlayerSideInput> {
    moves
        .iter()
        .map(|(user_id, side_id)| {
            let mut a = models::SetPlayerSideInput {
                player_id: player_id_for_user(match_, user_id),
                side_id: None,
            };
            a.side_id = Some(side_id.to_string());
            a
        })
        .collect()
}

async fn convert(config: &Client, match_: &models::Match, moves: &[(&str, &str)]) -> models::Match {
    config
        .api()
        .convert_match_to_tournament(
            &match_.id,
            &models::ConvertMatchToTournamentInput {
                side_assignments: assignments(match_, moves),
                score: None,
                winner_side_id: None,
            },
        )
        .result()
        .await
        .expect("convert match")
}

async fn get(config: &Client, match_id: &str) -> models::Match {
    config
        .api()
        .get_match(match_id)
        .result()
        .await
        .expect("get match")
}

/// Ends a live-scored match the way the live scoring screen does: complete it
/// with the score its goals add up to.
async fn finish(config: &Client, match_id: &str) {
    let score = config
        .api()
        .get_match_score(match_id)
        .result()
        .await
        .expect("get score");
    let mut update = models::UpdateMatchInput::default();
    update.status = Some(models::MatchStatus::Completed);
    update.score = Some(score);
    config
        .api()
        .update_match(match_id, &update)
        .result()
        .await
        .expect("finish match");
}

/// The users on the side that won `match_`.
fn winners(match_: &models::Match) -> BTreeSet<String> {
    let winner_side = match_
        .confirmed_score
        .as_ref()
        .and_then(|s| s.winner_side_id.clone())
        .expect("match has a winner");
    users_on_side(match_, &winner_side)
}

fn users_on_side(match_: &models::Match, side_id: &str) -> BTreeSet<String> {
    match_
        .players
        .iter()
        .filter(|p| p.side_id.as_deref() == Some(side_id))
        .filter_map(|p| match &p.member {
            models::Member::UserMember(u) => Some(u.user_id.clone()),
            _ => None,
        })
        .collect()
}

fn set(ids: &[&String]) -> BTreeSet<String> {
    ids.iter().map(|id| (*id).clone()).collect()
}

/// `(played, won, drawn, lost, points)` for each player in a tournament's
/// standings, keyed by user id.
async fn standings(
    config: &Client,
    tournament_id: &str,
) -> HashMap<String, (u32, u32, u32, u32, u32)> {
    config
        .api()
        .get_tournament_standings(tournament_id)
        .result()
        .await
        .expect("get standings")
        .rows
        .into_iter()
        .map(|r| (r.entrant_id, (r.played, r.won, r.drawn, r.lost, r.points)))
        .collect()
}

/// Converting a match, then converting the new round again, builds one
/// tournament across three matches, each with its own result, and the
/// standings count wins per player.
#[tokio::test]
async fn convert_twice_builds_a_three_round_tournament_with_wins_per_player() {
    let t = FourPlayerMatch::start().await;
    let [owner, p1, p2, p3] = &t.ids;

    // Round 1: owner + p1 beat p2 + p3, 2-1.
    let side_a = side_id_for_user(&t.match_, owner);
    let side_b = side_id_for_user(&t.match_, p2);
    score_goals(&t.owner, &t.match_.id, 0, &[(&side_a, 2), (&side_b, 1)]).await;

    // p1 and p2 swap sides for round 2.
    let round2 = convert(&t.owner, &t.match_, &[(p1, &side_b), (p2, &side_a)]).await;
    assert_eq!(round2.status, models::MatchStatus::InProgress);
    let info = round2
        .tournament
        .as_ref()
        .expect("round 2 is in a tournament");
    assert_eq!(info.round, 1);
    assert_eq!(info.format, models::TournamentFormat::Rotating);
    assert_eq!(info.tournament_name, "Tuesday netball");
    assert_eq!(info.status, "in_progress");
    let tournament_id = info.tournament_id.clone();

    // The first match was ended with its own result and is now round 0 of the
    // same tournament.
    let round1 = get(&t.owner, &t.match_.id).await;
    assert_eq!(round1.status, models::MatchStatus::Completed);
    let first = round1
        .tournament
        .as_ref()
        .expect("round 1 is in the tournament");
    assert_eq!(first.tournament_id, tournament_id);
    assert_eq!(first.round, 0);
    assert_eq!(winners(&round1), set(&[owner, p1]));

    // The new round carries the new teams, from fresh sides and a fresh score.
    let new_a = side_id_for_user(&round2, owner);
    let new_b = side_id_for_user(&round2, p1);
    assert_ne!(new_a, side_a);
    assert_eq!(users_on_side(&round2, &new_a), set(&[owner, p2]));
    assert_eq!(users_on_side(&round2, &new_b), set(&[p1, p3]));
    assert!(round2.confirmed_score.is_none());

    // Round 2: p1 + p3 beat owner + p2, 2-1.
    score_goals(&t.owner, &round2.id, 0, &[(&new_a, 1), (&new_b, 2)]).await;

    // Convert again: p3 and the owner swap.
    let round3 = convert(&t.owner, &round2, &[(owner, &new_b), (p3, &new_a)]).await;
    assert_eq!(round3.tournament.as_ref().expect("in tournament").round, 2);
    assert_eq!(
        round3
            .tournament
            .as_ref()
            .expect("in tournament")
            .tournament_id,
        tournament_id
    );
    let round2 = get(&t.owner, &round2.id).await;
    assert_eq!(round2.status, models::MatchStatus::Completed);
    assert_eq!(round2.tournament.as_ref().expect("in tournament").round, 1);
    assert_eq!(winners(&round2), set(&[p1, p3]));

    // Round 3: owner + p1 (side b) beat p2 + p3 (side a), 3-0, then finish it.
    let last_a = side_id_for_user(&round3, p3);
    let last_b = side_id_for_user(&round3, owner);
    assert_eq!(users_on_side(&round3, &last_a), set(&[p2, p3]));
    assert_eq!(users_on_side(&round3, &last_b), set(&[owner, p1]));
    score_goals(&t.owner, &round3.id, 0, &[(&last_b, 3)]).await;
    finish(&t.owner, &round3.id).await;
    let round3 = get(&t.owner, &round3.id).await;
    assert_eq!(round3.status, models::MatchStatus::Completed);
    assert_eq!(winners(&round3), set(&[owner, p1]));

    // The tournament: three matches, in round order, with each one's winner.
    let tournament = t
        .owner
        .api()
        .get_tournament(&tournament_id)
        .result()
        .await
        .expect("get tournament");
    assert_eq!(tournament.format, models::TournamentFormat::Rotating);
    assert_eq!(tournament.status, "in_progress");
    let listed = t
        .owner
        .api()
        .list_tournament_matches(&tournament_id, None, None)
        .result()
        .await
        .expect("list tournament matches")
        .items;
    assert_eq!(
        listed
            .iter()
            .map(|m| (m.id.as_str(), m.round))
            .collect::<Vec<_>>(),
        vec![
            (round1.id.as_str(), 0),
            (round2.id.as_str(), 1),
            (round3.id.as_str(), 2),
        ]
    );
    assert!(
        listed
            .iter()
            .all(|m| m.status == models::MatchStatus::Completed
                && m.confirmed_score
                    .as_ref()
                    .is_some_and(|s| s.winner_side_id.is_some())),
        "every round is completed with a winner: {listed:?}"
    );

    // Wins per player across the three rounds. Round 1: owner, p1 won.
    // Round 2: p1, p3 won. Round 3: owner, p1 won.
    let table = standings(&t.owner, &tournament_id).await;
    assert_eq!(table.len(), 4);
    assert_eq!(table[owner.as_str()], (3, 2, 0, 1, 2));
    assert_eq!(table[p1.as_str()], (3, 3, 0, 0, 3));
    assert_eq!(table[p2.as_str()], (3, 0, 0, 3, 0));
    assert_eq!(table[p3.as_str()], (3, 1, 0, 2, 1));
}

/// Moving a player between sides in a tournament round without converting
/// keeps the round as it is: no new match, and the result is credited to the
/// final teams.
#[tokio::test]
async fn changing_teams_mid_round_without_converting_credits_the_final_teams() {
    let t = FourPlayerMatch::start().await;
    let [owner, p1, p2, p3] = &t.ids;

    // Round 1: owner + p1 beat p2 + p3.
    let side_a = side_id_for_user(&t.match_, owner);
    let side_b = side_id_for_user(&t.match_, p2);
    score_goals(&t.owner, &t.match_.id, 0, &[(&side_a, 2), (&side_b, 1)]).await;

    // Convert to round 2 with p1 and p2 swapped: owner + p2 v p1 + p3.
    let round2 = convert(&t.owner, &t.match_, &[(p1, &side_b), (p2, &side_a)]).await;
    let tournament_id = round2
        .tournament
        .as_ref()
        .expect("in tournament")
        .tournament_id
        .clone();
    let new_a = side_id_for_user(&round2, owner);
    let new_b = side_id_for_user(&round2, p1);

    // Partway through round 2, p3 moves to the owner's side — a plain edit,
    // not a conversion.
    let mut update = models::UpdateMatchInput::default();
    update.side_assignments = Some(assignments(&round2, &[(p3, &new_a)]));
    t.owner
        .api()
        .update_match(&round2.id, &update)
        .result()
        .await
        .expect("move player");

    let after = get(&t.owner, &round2.id).await;
    assert_eq!(after.id, round2.id);
    assert_eq!(after.status, models::MatchStatus::InProgress);
    assert_eq!(users_on_side(&after, &new_a), set(&[owner, p2, p3]));
    assert_eq!(users_on_side(&after, &new_b), set(&[p1]));
    let matches = t
        .owner
        .api()
        .list_tournament_matches(&tournament_id, None, None)
        .result()
        .await
        .expect("list tournament matches")
        .items;
    assert_eq!(matches.len(), 2, "moving a player didn't start a round");

    // Owner's side wins round 2, so p3 is credited with the win even though
    // they started it on the other side.
    score_goals(&t.owner, &round2.id, 0, &[(&new_a, 2), (&new_b, 1)]).await;
    finish(&t.owner, &round2.id).await;
    let finished = get(&t.owner, &round2.id).await;
    assert_eq!(winners(&finished), set(&[owner, p2, p3]));

    // Round 1: owner, p1 won; p2, p3 lost. Round 2: owner, p2, p3 won; p1 lost.
    let table = standings(&t.owner, &tournament_id).await;
    assert_eq!(table[owner.as_str()], (2, 2, 0, 0, 2));
    assert_eq!(table[p1.as_str()], (2, 1, 0, 1, 1));
    assert_eq!(table[p2.as_str()], (2, 1, 0, 1, 1));
    assert_eq!(table[p3.as_str()], (2, 1, 0, 1, 1));
}

/// A match that hasn't started has nothing to end, so it can't be converted.
#[tokio::test]
async fn convert_is_refused_before_the_match_starts() {
    let t = FourPlayerMatch::start().await;
    let side_b = side_id_for_user(&t.match_, &t.ids[2]);

    let res = t
        .owner
        .api()
        .convert_match_to_tournament(
            &t.match_.id,
            &models::ConvertMatchToTournamentInput {
                side_assignments: assignments(&t.match_, &[(&t.ids[1], &side_b)]),
                score: None,
                winner_side_id: None,
            },
        )
        .result()
        .await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "in progress");
}

/// Only the match's owner or an admin can convert it; a player can't.
#[tokio::test]
async fn convert_is_refused_for_a_plain_player() {
    let (owner, owner_user) = new_user().await;
    let (player, player_user) = new_user().await;
    let mut input = match_between(
        "Tuesday netball",
        &[&owner_user.profile.id],
        &[&player_user.profile.id],
    );
    input.match_type = models::MatchType::Netball;
    let created = owner
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&player, &created.id).await;
    let side_a = side_id_for_user(&created, &owner_user.profile.id);
    score_goals(&owner, &created.id, 0, &[(&side_a, 1)]).await;

    let res = player
        .api()
        .convert_match_to_tournament(
            &created.id,
            &models::ConvertMatchToTournamentInput {
                side_assignments: assignments(&created, &[(&player_user.profile.id, &side_a)]),
                score: None,
                winner_side_id: None,
            },
        )
        .result()
        .await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);
}

/// Converting a match that belongs to a series leaves the series as it was:
/// the converted match keeps its place as the series occurrence, the series
/// reports the tournament it became, and the later rounds, which aren't
/// occurrences, are not added to the series.
#[tokio::test]
async fn converting_a_series_match_shows_the_tournament_in_the_series() {
    let (owner, _owner_user) = new_user().await;
    let team = owner
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Series FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    // A weekly derby (both sides are the same team) starting three days out.
    let starts_at = chrono::Utc::now() + chrono::Duration::days(3);
    let weekday = chrono::Datelike::weekday(&starts_at).num_days_from_sunday() as u8;
    let mut bibs = models::CreateMatchSeriesSideInput {
        client_id: "a".to_string(),
        team_id: team.id.clone(),
        name: None,
        colour: None,
        max_players: None,
    };
    bibs.name = Some("Bibs".to_string());
    bibs.colour = Some("#e8590c".to_string());
    let mut skins = models::CreateMatchSeriesSideInput {
        client_id: "b".to_string(),
        team_id: team.id.clone(),
        name: None,
        colour: None,
        max_players: None,
    };
    skins.name = Some("Skins".to_string());
    skins.colour = Some("#2952D9".to_string());
    let created = owner
        .api()
        .create_match_series(&models::CreateMatchSeriesInput {
            match_type: models::MatchType::Netball,
            name: "Tuesday netball".to_string(),
            description: String::new(),
            location: None,
            starts_at,
            timezone: "UTC".to_string(),
            frequency: "weekly".to_string(),
            weekday,
            ends: models::CreateMatchSeriesEndInput::NeverInput(
                models::CreateMatchSeriesEndInputCreateMatchSeriesEndNeverInput {
                    type_:
                        models::CreateMatchSeriesEndInputCreateMatchSeriesEndNeverInputType::Never,
                },
            ),
            sides: vec![bibs, skins],
            ranked: None,
        })
        .result()
        .await
        .expect("create series");
    let series_id = created.series.id.clone();
    let first_id = created.first_match_id.clone();

    // FourPlayerMatch players join the first occurrence, two a side.
    let mut users = Vec::new();
    for _ in 0..4 {
        users.push(new_user().await.1.profile.id);
    }
    let first = get(&owner, &first_id).await;
    let side_named = |m: &models::Match, name: &str| {
        m.sides
            .iter()
            .find(|s| s.name.as_deref() == Some(name))
            .expect("side by name")
            .id
            .clone()
    };
    let (bibs_id, skins_id) = (side_named(&first, "Bibs"), side_named(&first, "Skins"));
    let mut update = models::UpdateMatchInput::default();
    update.added_players = Some(
        users
            .iter()
            .enumerate()
            .map(|(i, user_id)| {
                let mut p = models::AddMatchPlayerInput::default();
                p.user_id = Some(user_id.clone());
                p.side_id = Some(if i < 2 {
                    bibs_id.clone()
                } else {
                    skins_id.clone()
                });
                p
            })
            .collect(),
    );
    owner
        .api()
        .update_match(&first_id, &update)
        .result()
        .await
        .expect("add players");
    assert_eq!(
        get(&owner, &first_id).await.series_id.as_deref(),
        Some(series_id.as_str())
    );
    let before = owner
        .api()
        .get_match_series(&series_id)
        .result()
        .await
        .expect("get series");

    // Play, then convert with one player from each side swapping.
    score_goals(&owner, &first_id, 0, &[(&bibs_id, 2), (&skins_id, 1)]).await;
    let first = get(&owner, &first_id).await;
    let round2 = convert(
        &owner,
        &first,
        &[(&users[0], &skins_id), (&users[2], &bibs_id)],
    )
    .await;
    let tournament = round2.tournament.as_ref().expect("round 2 in a tournament");
    assert_eq!(tournament.round, 1);

    // The new round isn't part of the series; the first match still is, and is
    // now round 0 of the tournament.
    assert_eq!(round2.series_id, None);
    let first = get(&owner, &first_id).await;
    assert_eq!(first.series_id.as_deref(), Some(series_id.as_str()));
    assert_eq!(
        first
            .tournament
            .as_ref()
            .expect("first round in tournament")
            .round,
        0
    );

    // The series itself is unchanged: same status, same number of occurrences.
    let after = owner
        .api()
        .get_match_series(&series_id)
        .result()
        .await
        .expect("get series");
    assert_eq!(after.status, before.status);
    assert_eq!(after.occurrences_generated, before.occurrences_generated);

    // Its match list points at the tournament in place of the converted match, and
    // doesn't list the later round.
    let occurrences = owner
        .api()
        .list_match_series_occurrences(&series_id, None, None)
        .result()
        .await
        .expect("list occurrences")
        .items;
    let converted_one = occurrences
        .iter()
        .find(|o| o.match_id == first_id)
        .expect("the converted match is still an occurrence");
    assert_eq!(converted_one.index, 0);
    assert_eq!(
        converted_one.tournament_id.as_deref(),
        Some(tournament.tournament_id.as_str())
    );
    assert_eq!(
        converted_one.tournament_name.as_deref(),
        Some("Tuesday netball")
    );
    assert!(occurrences.iter().all(|o| o.match_id != round2.id));
    assert!(
        occurrences
            .iter()
            .filter(|o| o.match_id != first_id)
            .all(|o| o.tournament_id.is_none()),
        "other occurrences are untouched"
    );
}

/// A guest (a player with no account) keeps the same id in every round of a
/// tournament, so the standings give them one row, under their name, for all
/// the rounds they played.
#[tokio::test]
async fn a_guest_keeps_one_id_and_one_standings_row_across_rounds() {
    let (owner, owner_user) = new_user().await;
    let (friend, friend_user) = new_user().await;
    let owner_id = owner_user.profile.id.clone();
    let friend_id = friend_user.profile.id.clone();
    let mut input = match_between("Tuesday netball", &[&owner_id], &[&friend_id]);
    input.match_type = models::MatchType::Netball;
    let created = owner
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&friend, &created.id).await;
    let side_a = side_id_for_user(&created, &owner_id);
    let side_b = side_id_for_user(&created, &friend_id);

    let mut update = models::UpdateMatchInput::default();
    let mut guest = models::AddMatchPlayerInput::default();
    guest.display_name = Some("Dave".to_string());
    guest.side_id = Some(side_a.clone());
    update.added_players = Some(vec![guest]);
    owner
        .api()
        .update_match(&created.id, &update)
        .result()
        .await
        .expect("add guest");
    let round1 = get(&owner, &created.id).await;
    let guest_id = guest_player_id(&round1, "Dave");

    // Round 1: owner and Dave beat the friend. Round 2: Dave switches sides
    // and the friend's side wins.
    score_goals(&owner, &round1.id, 0, &[(&side_a, 2), (&side_b, 1)]).await;
    let guest_move = models::SetPlayerSideInput {
        player_id: guest_id.clone(),
        side_id: Some(side_b.clone()),
    };
    let round2 = owner
        .api()
        .convert_match_to_tournament(
            &round1.id,
            &models::ConvertMatchToTournamentInput {
                side_assignments: vec![guest_move],
                score: None,
                winner_side_id: None,
            },
        )
        .result()
        .await
        .expect("convert");
    assert_eq!(guest_player_id(&round2, "Dave"), guest_id);
    let new_b = side_id_for_user(&round2, &friend_id);
    let new_a = side_id_for_user(&round2, &owner_id);
    assert_eq!(
        round2
            .players
            .iter()
            .find(|p| match &p.member {
                models::Member::ExternalMember(e) => e.id == guest_id,
                _ => false,
            })
            .and_then(|p| p.side_id.clone()),
        Some(new_b.clone())
    );
    score_goals(&owner, &round2.id, 0, &[(&new_a, 1), (&new_b, 2)]).await;
    finish(&owner, &round2.id).await;

    let tournament_id = round2
        .tournament
        .as_ref()
        .expect("in tournament")
        .tournament_id
        .clone();
    let rows = owner
        .api()
        .get_tournament_standings(&tournament_id)
        .result()
        .await
        .expect("get standings")
        .rows;
    assert_eq!(rows.len(), 3);
    let dave = rows
        .iter()
        .find(|r| r.entrant_id == guest_id)
        .expect("a row for the guest");
    assert_eq!(dave.display_name.as_deref(), Some("Dave"));
    // Dave won round 1 with the owner, then won round 2 with the friend.
    assert_eq!((dave.played, dave.won, dave.lost), (2, 2, 0));
    let owner_row = rows
        .iter()
        .find(|r| r.entrant_id == owner_id)
        .expect("owner row");
    assert_eq!(owner_row.display_name, None);
    assert_eq!((owner_row.played, owner_row.won, owner_row.lost), (2, 1, 1));
}

fn guest_player_id(match_: &models::Match, name: &str) -> String {
    match_
        .players
        .iter()
        .find_map(|p| match &p.member {
            models::Member::ExternalMember(e) if e.display_name == name => Some(e.id.clone()),
            _ => None,
        })
        .expect("guest on the roster")
}

/// Adds each user to a rotating tournament's pool.
async fn add_to_pool(config: &Client, tournament_id: &str, user_ids: &[&String]) {
    for id in user_ids {
        config
            .api()
            .add_tournament_entry(
                tournament_id,
                &models::AddTournamentEntryInput {
                    entrant_id: (*id).clone(),
                    seed: None,
                    guest_name: None,
                },
            )
            .result()
            .await
            .expect("add to pool");
    }
}

/// A rotating tournament can be created up front, and every match created
/// into it becomes the next round with its own sides, so players change teams
/// from one round to the next without any conversion.
#[tokio::test]
async fn a_rotating_tournament_can_be_created_directly_and_rounds_added() {
    let (owner, owner_user) = new_user().await;
    let (_, u1) = new_user().await;
    let (_, u2) = new_user().await;
    let ids = [
        owner_user.profile.id.clone(),
        u1.profile.id.clone(),
        u2.profile.id.clone(),
    ];

    let mut input = models::CreateTournamentInput {
        match_type: models::MatchType::Netball,
        name: "Thursday rotation".to_string(),
        description: String::new(),
        format: models::TournamentFormat::Rotating,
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
    input.max_teams = None;
    let tournament = owner
        .api()
        .create_tournament(&input)
        .result()
        .await
        .expect("create rotating tournament");
    assert_eq!(tournament.status, "open");
    // Rounds can only be added once it has been started.
    let mut early = match_between("Early", &[&ids[0]], &[&ids[1]]);
    early.match_type = models::MatchType::Netball;
    early.tournament_id = Some(tournament.id.clone());
    assert!(owner.api().create_match(&early).result().await.is_err());
    add_to_pool(&owner, &tournament.id, &[&ids[0], &ids[1], &ids[2]]).await;
    let tournament = owner
        .api()
        .start_tournament(&tournament.id)
        .result()
        .await
        .expect("start rotating tournament");
    assert_eq!(tournament.status, "in_progress");

    let mut rounds = Vec::new();
    for (a, b) in [
        ([&ids[0], &ids[1]], [&ids[2]]),
        ([&ids[0], &ids[2]], [&ids[1]]),
    ] {
        let mut m = match_between("Round", &a.map(|s| s.as_str()), &b.map(|s| s.as_str()));
        m.match_type = models::MatchType::Netball;
        m.tournament_id = Some(tournament.id.clone());
        let created = owner
            .api()
            .create_match(&m)
            .result()
            .await
            .expect("create round");
        rounds.push(created);
    }
    for (i, r) in rounds.iter().enumerate() {
        let info = r.tournament.as_ref().expect("in the tournament");
        assert_eq!(info.tournament_id, tournament.id);
        assert_eq!(info.round, i as u32);
    }

    let mut team_side = match_between("Bad", &[&ids[0]], &[&ids[1]]);
    team_side.match_type = models::MatchType::Netball;
    team_side.tournament_id = Some(tournament.id.clone());
    team_side.sides[0].team_id = Some("someteam".to_string());
    assert!(owner.api().create_match(&team_side).result().await.is_err());
}

/// A tournament can have more players than fit in one match: a round created
/// directly may include players who weren't in the previous round, and leave
/// out some who were.
#[tokio::test]
async fn a_direct_round_can_bring_in_new_players_and_let_others_sit_out() {
    let (owner, owner_user) = new_user().await;
    let (_, u1) = new_user().await;
    let (_, u2) = new_user().await;
    let (_, u3) = new_user().await;
    let ids = [
        owner_user.profile.id.clone(),
        u1.profile.id.clone(),
        u2.profile.id.clone(),
        u3.profile.id.clone(),
    ];

    let mut input = models::CreateTournamentInput {
        match_type: models::MatchType::Netball,
        name: "Social rotation".to_string(),
        description: String::new(),
        format: models::TournamentFormat::Rotating,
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
    input.max_teams = None;
    let tournament = owner
        .api()
        .create_tournament(&input)
        .result()
        .await
        .expect("create rotating tournament");
    assert_eq!(tournament.status, "open");
    add_to_pool(
        &owner,
        &tournament.id,
        &[&ids[0], &ids[1], &ids[2], &ids[3]],
    )
    .await;
    let tournament = owner
        .api()
        .start_tournament(&tournament.id)
        .result()
        .await
        .expect("start rotating tournament");

    let round = |a: &[&str], b: &[&str]| {
        let mut m = match_between("Round", a, b);
        m.match_type = models::MatchType::Netball;
        m.tournament_id = Some(tournament.id.clone());
        m
    };
    owner
        .api()
        .create_match(&round(&[&ids[0], &ids[1]], &[&ids[2]]))
        .result()
        .await
        .expect("first round");
    // u3 is new to the tournament and u2 sits this one out.
    let second = owner
        .api()
        .create_match(&round(&[&ids[0], &ids[3]], &[&ids[1]]))
        .result()
        .await
        .expect("second round with a new player");

    let on_match: BTreeSet<String> = second
        .players
        .iter()
        .filter_map(|p| match &p.member {
            models::Member::UserMember(u) => Some(u.user_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(on_match, set(&[&ids[0], &ids[1], &ids[3]]));
}

/// Converting a match to a tournament only moves players already on it;
/// bringing someone new in is refused.
#[tokio::test]
async fn converting_cannot_add_a_player_who_is_not_on_the_match() {
    let t = FourPlayerMatch::start().await;
    let side_a = side_id_for_user(&t.match_, &t.ids[0]);
    score_goals(&t.owner, &t.match_.id, 0, &[(&side_a, 1)]).await;
    let mut a = models::SetPlayerSideInput {
        player_id: "not-a-player-on-this-match".to_string(),
        side_id: None,
    };
    a.side_id = Some(side_a);
    let res = t
        .owner
        .api()
        .convert_match_to_tournament(
            &t.match_.id,
            &models::ConvertMatchToTournamentInput {
                side_assignments: vec![a],
                score: None,
                winner_side_id: None,
            },
        )
        .result()
        .await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "not on this match");
}

/// The entries are the pool: a guest is added by name, keeps one id when put
/// into a round, and the table lists the whole pool before anyone has played.
#[tokio::test]
async fn the_pool_includes_guests_who_keep_their_id_in_rounds() {
    let (owner, owner_user) = new_user().await;
    let (_, u1) = new_user().await;
    let ids = [owner_user.profile.id.clone(), u1.profile.id.clone()];

    let mut input = models::CreateTournamentInput {
        match_type: models::MatchType::Netball,
        name: "Pool night".to_string(),
        description: String::new(),
        format: models::TournamentFormat::Rotating,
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
    input.max_teams = None;
    let tournament = owner
        .api()
        .create_tournament(&input)
        .result()
        .await
        .expect("create");

    // Starting needs two players.
    add_to_pool(&owner, &tournament.id, &[&ids[0]]).await;
    assert!(
        owner
            .api()
            .start_tournament(&tournament.id)
            .result()
            .await
            .is_err()
    );
    let mut guest_input = models::AddTournamentEntryInput {
        entrant_id: String::new(),
        seed: None,
        guest_name: None,
    };
    guest_input.guest_name = Some("Dave".to_string());
    let guest_entry = owner
        .api()
        .add_tournament_entry(&tournament.id, &guest_input)
        .result()
        .await
        .expect("add guest");
    assert_eq!(guest_entry.display_name.as_deref(), Some("Dave"));
    add_to_pool(&owner, &tournament.id, &[&ids[1]]).await;
    owner
        .api()
        .start_tournament(&tournament.id)
        .result()
        .await
        .expect("start");

    // Everyone in the pool is on the table before a round is played.
    let rows = owner
        .api()
        .get_tournament_standings(&tournament.id)
        .result()
        .await
        .expect("standings")
        .rows;
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.played == 0));

    // A round with the whole pool: the guest is added under their entry id.
    let mut m = match_between("Round", &[&ids[0]], &[&ids[1]]);
    m.match_type = models::MatchType::Netball;
    m.tournament_id = Some(tournament.id.clone());
    let round = owner
        .api()
        .create_match(&m)
        .result()
        .await
        .expect("create round");
    let side_a = side_id_for_user(&round, &ids[0]);
    let mut guest = models::AddMatchPlayerInput::default();
    guest.display_name = Some("Dave".to_string());
    guest.player_id = Some(guest_entry.entrant_id.clone());
    guest.side_id = Some(side_a);
    let mut update = models::UpdateMatchInput::default();
    update.added_players = Some(vec![guest]);
    owner
        .api()
        .update_match(&round.id, &update)
        .result()
        .await
        .expect("add guest to round");
    let round = get(&owner, &round.id).await;
    assert_eq!(
        guest_player_id(&round, "Dave"),
        guest_entry.entrant_id,
        "the guest keeps their entry id in the round"
    );

    // An id that isn't a guest of this tournament is refused.
    let mut stranger = models::AddMatchPlayerInput::default();
    stranger.display_name = Some("Eve".to_string());
    stranger.player_id = Some("not-a-guest".to_string());
    let mut update = models::UpdateMatchInput::default();
    update.added_players = Some(vec![stranger]);
    assert!(
        owner
            .api()
            .update_match(&round.id, &update)
            .result()
            .await
            .is_err()
    );
}

/// Converting a match seeds the pool from its joined players, guests included.
#[tokio::test]
async fn converting_seeds_the_pool_from_the_match() {
    let t = FourPlayerMatch::start().await;
    let side_a = side_id_for_user(&t.match_, &t.ids[0]);
    let side_b = side_id_for_user(&t.match_, &t.ids[2]);
    let mut guest = models::AddMatchPlayerInput::default();
    guest.display_name = Some("Dave".to_string());
    guest.side_id = Some(side_b.clone());
    let mut update = models::UpdateMatchInput::default();
    update.added_players = Some(vec![guest]);
    t.owner
        .api()
        .update_match(&t.match_.id, &update)
        .result()
        .await
        .expect("add guest");
    score_goals(&t.owner, &t.match_.id, 0, &[(&side_a, 1)]).await;
    let match_ = get(&t.owner, &t.match_.id).await;
    let round2 = convert(&t.owner, &match_, &[]).await;
    let tournament_id = round2
        .tournament
        .as_ref()
        .expect("in tournament")
        .tournament_id
        .clone();

    let entries = t
        .owner
        .api()
        .list_tournament_entries(&tournament_id, None, None)
        .result()
        .await
        .expect("entries")
        .items;
    assert_eq!(entries.len(), 5);
    let dave = entries
        .iter()
        .find(|e| e.display_name.as_deref() == Some("Dave"))
        .expect("guest in the pool");
    assert_eq!(dave.entrant_id, guest_player_id(&round2, "Dave"));
    for id in &t.ids {
        assert!(entries.iter().any(|e| &e.entrant_id == id));
    }
}

/// A rotating tournament can cap how many players join its pool.
#[tokio::test]
async fn a_rotating_tournament_can_cap_its_pool() {
    let (owner, owner_user) = new_user().await;
    let (_, u1) = new_user().await;
    let (_, u2) = new_user().await;

    let mut input = models::CreateTournamentInput {
        match_type: models::MatchType::Netball,
        name: "Capped".to_string(),
        description: String::new(),
        format: models::TournamentFormat::Rotating,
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
    input.max_teams = Some(2);
    let tournament = owner
        .api()
        .create_tournament(&input)
        .result()
        .await
        .expect("create");
    assert_eq!(tournament.max_teams, Some(2));
    add_to_pool(
        &owner,
        &tournament.id,
        &[&owner_user.profile.id, &u1.profile.id],
    )
    .await;
    let third = owner
        .api()
        .add_tournament_entry(
            &tournament.id,
            &models::AddTournamentEntryInput {
                entrant_id: u2.profile.id.clone(),
                seed: None,
                guest_name: None,
            },
        )
        .result()
        .await;
    assert!(third.is_err(), "the pool is full");
}

/// An existing pool has two entries. Only the new guest needs a place.
async fn convert_with_guest(capacity: u32) {
    let (owner, user) = new_user().await;
    let (opponent, other) = new_user().await;
    let mut input = models::CreateTournamentInput {
        match_type: models::MatchType::Netball,
        name: "Pool".into(),
        description: String::new(),
        format: models::TournamentFormat::Rotating,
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
        timezone: "Europe/London".into(),
        points_win: None,
        points_draw: None,
        points_loss: None,
        seeding: models::TournamentSeeding::Random,
        generation: None,
        open_join: None,
    };
    input.max_teams = Some(capacity);
    let id = owner
        .api()
        .create_tournament(&input)
        .result()
        .await
        .unwrap()
        .id;
    add_to_pool(&owner, &id, &[&user.profile.id, &other.profile.id]).await;
    owner.api().start_tournament(&id).result().await.unwrap();
    let mut input = match_between("Round", &[&user.profile.id], &[&other.profile.id]);
    input.tournament_id = Some(id.clone());
    input.match_type = models::MatchType::Netball;
    let original = owner.api().create_match(&input).result().await.unwrap();
    accept_match_invitation(&opponent, &original.id).await;
    let side = side_id_for_user(&original, &user.profile.id);
    let mut guest = models::AddMatchPlayerInput::default();
    guest.display_name = Some("Sam".into());
    guest.side_id = Some(side.clone());
    let mut patch = models::UpdateMatchInput::default();
    patch.added_players = Some(vec![guest]);
    owner
        .api()
        .update_match(&original.id, &patch)
        .result()
        .await
        .unwrap();
    score_goals(&owner, &original.id, 0, &[(&side, 1)]).await;
    let result = owner
        .api()
        .convert_match_to_tournament(
            &original.id,
            &models::ConvertMatchToTournamentInput {
                side_assignments: vec![],
                score: None,
                winner_side_id: None,
            },
        )
        .result()
        .await;
    let rounds = owner
        .api()
        .list_tournament_matches(&id, None, None)
        .result()
        .await
        .unwrap()
        .items;
    let entries = owner
        .api()
        .list_tournament_entries(&id, None, None)
        .result()
        .await
        .unwrap()
        .items;
    let saved = owner.api().get_tournament(&id).result().await.unwrap();
    if capacity == 2 {
        assert_status(result, reqwest::StatusCode::CONFLICT);
        assert_eq!(
            get(&owner, &original.id).await.status,
            models::MatchStatus::InProgress
        );
        assert_eq!(rounds.len(), 1);
        assert_eq!(entries.len(), 2);
    } else {
        let next = result.expect("two existing entrants must not consume new places");
        assert_eq!(next.tournament.as_ref().unwrap().round, 1);
        assert_eq!(rounds.len(), 2);
        assert_eq!(entries.len(), 3);
        assert!(
            entries
                .iter()
                .any(|e| e.entrant_id == guest_player_id(&next, "Sam"))
        );
    }
    assert_eq!(saved.entry_count, entries.len() as u64);
}

#[tokio::test]
async fn full_pool_rejects_conversion_without_starting_or_ending_a_round() {
    convert_with_guest(2).await;
}

#[tokio::test]
async fn conversion_only_adds_missing_players_to_the_pool() {
    convert_with_guest(3).await;
}

/// Converting a match that hasn't started makes an open tournament with no
/// rounds whose pool is the match's joined players (guests keep their match
/// player id), and cancels the match. Players who are only invited stay out.
#[tokio::test]
async fn converting_a_scheduled_match_opens_a_tournament_with_no_rounds() {
    let (owner, owner_user) = new_user().await;
    let (joined, joined_user) = new_user().await;
    let (_invited, invited_user) = new_user().await;
    let mut input = match_between(
        "Tuesday netball",
        &[&owner_user.profile.id],
        &[&joined_user.profile.id, &invited_user.profile.id],
    );
    input.match_type = models::MatchType::Netball;
    let created = owner
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");
    accept_match_invitation(&joined, &created.id).await;
    let side_b = side_id_for_user(&created, &joined_user.profile.id);
    let mut guest = models::AddMatchPlayerInput::default();
    guest.display_name = Some("Dave".to_string());
    guest.side_id = Some(side_b);
    let mut update = models::UpdateMatchInput::default();
    update.added_players = Some(vec![guest]);
    owner
        .api()
        .update_match(&created.id, &update)
        .result()
        .await
        .expect("add guest");
    let match_ = get(&owner, &created.id).await;

    let tournament = owner
        .api()
        .convert_scheduled_match_to_tournament(&match_.id)
        .result()
        .await
        .expect("convert scheduled match");
    assert_eq!(tournament.name, "Tuesday netball");
    assert_eq!(tournament.status, "open");
    assert_eq!(tournament.format, models::TournamentFormat::Rotating);

    let entries = owner
        .api()
        .list_tournament_entries(&tournament.id, None, None)
        .result()
        .await
        .expect("entries")
        .items;
    assert_eq!(entries.len(), 3);
    for id in [&owner_user.profile.id, &joined_user.profile.id] {
        assert!(entries.iter().any(|e| &e.entrant_id == id));
    }
    assert!(
        !entries
            .iter()
            .any(|e| e.entrant_id == invited_user.profile.id)
    );
    let dave = entries
        .iter()
        .find(|e| e.display_name.as_deref() == Some("Dave"))
        .expect("guest in the pool");
    assert_eq!(dave.entrant_id, guest_player_id(&match_, "Dave"));

    let rounds = owner
        .api()
        .list_tournament_matches(&tournament.id, None, None)
        .result()
        .await
        .expect("tournament matches");
    assert!(rounds.items.is_empty());
    assert_eq!(
        get(&owner, &match_.id).await.status,
        models::MatchStatus::Cancelled
    );
}

/// Only an owner or admin can convert, and only a match that hasn't started.
#[tokio::test]
async fn converting_a_scheduled_match_is_refused_for_a_player_or_a_started_match() {
    let t = FourPlayerMatch::start().await;
    let (player, player_user) = new_user().await;
    let _ = player_user;
    let res = player
        .api()
        .convert_scheduled_match_to_tournament(&t.match_.id)
        .result()
        .await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);

    let side_a = side_id_for_user(&t.match_, &t.ids[0]);
    score_goals(&t.owner, &t.match_.id, 0, &[(&side_a, 1)]).await;
    let res = t
        .owner
        .api()
        .convert_scheduled_match_to_tournament(&t.match_.id)
        .result()
        .await;
    assert_status_with_content(res, reqwest::StatusCode::BAD_REQUEST, "hasn't started");
}

/// Ending a rotating tournament completes it and stops further rounds; a plain
/// player can't end it.
#[tokio::test]
async fn ending_a_rotating_tournament_completes_it() {
    let t = FourPlayerMatch::start().await;
    let [owner, p1, p2, _p3] = &t.ids;
    let side_a = side_id_for_user(&t.match_, owner);
    let side_b = side_id_for_user(&t.match_, p2);
    score_goals(&t.owner, &t.match_.id, 0, &[(&side_a, 2), (&side_b, 1)]).await;
    let round2 = convert(&t.owner, &t.match_, &[(p1, &side_b), (p2, &side_a)]).await;
    let tournament_id = round2
        .tournament
        .expect("round 2 is in a tournament")
        .tournament_id;

    let (stranger, _) = new_user().await;
    let res = stranger.api().end_tournament(&tournament_id).result().await;
    assert_status(res, reqwest::StatusCode::FORBIDDEN);

    let ended = t
        .owner
        .api()
        .end_tournament(&tournament_id)
        .result()
        .await
        .expect("end tournament");
    assert_eq!(ended.status, "completed");

    let again = t.owner.api().end_tournament(&tournament_id).result().await;
    assert_status(again, reqwest::StatusCode::BAD_REQUEST);

    let saved = t
        .owner
        .api()
        .get_tournament(&tournament_id)
        .result()
        .await
        .expect("read back ended tournament");
    assert_eq!(saved.status, "completed");
}
