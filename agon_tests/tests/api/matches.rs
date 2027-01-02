use crate::support::assertions::{assert_not_found, assert_status_with_content};
use crate::support::auth::new_user;
use crate::support::matches::{
    create_match_input, invite_externals, iso_offset_hours, match_between, side_id_for_user,
};
use openapi::apis::default_api::*;
use openapi::models;

#[tokio::test]
async fn create_and_get_match() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&config, create_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    assert_eq!(created.name, "Test Match");
    assert_eq!(created.sides.len(), 2);

    let fetched = matches_match_id_get(&config, &created.id)
        .await
        .expect("get match");
    assert_eq!(fetched.id, created.id);
    assert_eq!(fetched.match_type, models::MatchType::Tennis);
    // Sides must survive the round-trip through get_match (a DAO query-bound bug
    // once dropped them, which broke score validation — guard against regressing).
    assert_eq!(fetched.sides.len(), 2, "get_match returns both sides");
    assert_eq!(
        fetched.players.len(),
        1,
        "get_match returns the invited player"
    );
}

#[tokio::test]
async fn patch_match_updates_name() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&config, create_match_input(&invitee.profile.id))
        .await
        .expect("create match");

    let updated = matches_match_id_patch(
        &config,
        &created.id,
        models::UpdateMatchInput {
            name: Some("Renamed Match".to_string()),
            ..Default::default()
        },
    )
    .await
    .expect("patch match");
    assert_eq!(updated.name, "Renamed Match");
}

/// A match's ad-hoc side names (given at create time) can be edited afterwards
/// via `side_names`. Both sides here are uncapped with no team, so clearing
/// side "a"'s name outright is rejected even though it has a player: a side
/// like that always needs a name. Clearing empty side "b"'s name is
/// exercised separately (see `clearing_the_name_of_an_empty_side_is_rejected`).
#[tokio::test]
async fn patch_match_renames_sides() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&config, create_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    // Response side order isn't creation order (sides sort by their
    // generated id), so resolve "a"/"b" by roster rather than by index.
    let side_a = side_id_for_user(&created, &invitee.profile.id);
    let side_b = created
        .sides
        .iter()
        .find(|s| s.id != side_a)
        .expect("a second side")
        .id
        .clone();
    assert_eq!(
        created
            .sides
            .iter()
            .find(|s| s.id == side_a)
            .unwrap()
            .name
            .as_deref(),
        Some("Side A")
    );
    assert_eq!(
        created
            .sides
            .iter()
            .find(|s| s.id == side_b)
            .unwrap()
            .name
            .as_deref(),
        Some("Side B")
    );

    let renamed = matches_match_id_patch(
        &config,
        &created.id,
        models::UpdateMatchInput {
            side_names: Some(vec![models::UpdateMatchSideNameInput {
                side_id: side_b.clone(),
                name: Some("The Champions".to_string()),
            }]),
            ..Default::default()
        },
    )
    .await
    .expect("patch side name");
    let renamed_b = renamed.sides.iter().find(|s| s.id == side_b).unwrap();
    let untouched_a = renamed.sides.iter().find(|s| s.id == side_a).unwrap();
    assert_eq!(renamed_b.name.as_deref(), Some("The Champions"));
    assert_eq!(
        untouched_a.name.as_deref(),
        Some("Side A"),
        "a side not named in the request is left alone"
    );

    let cleared = matches_match_id_patch(
        &config,
        &created.id,
        models::UpdateMatchInput {
            side_names: Some(vec![models::UpdateMatchSideNameInput {
                side_id: side_a.clone(),
                name: None,
            }]),
            ..Default::default()
        },
    )
    .await;
    assert_status_with_content(cleared, reqwest::StatusCode::BAD_REQUEST, "needs a name");
}

/// Side "b" has no players and no team, so its custom name is the only thing
/// keeping it identifiable — clearing it (rather than replacing it) is
/// rejected, same as at create time.
#[tokio::test]
async fn clearing_the_name_of_an_empty_side_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&config, create_match_input(&invitee.profile.id))
        .await
        .expect("create match");
    let side_a = side_id_for_user(&created, &invitee.profile.id);
    let side_b = created
        .sides
        .iter()
        .find(|s| s.id != side_a)
        .expect("a second side")
        .id
        .clone();

    let response = matches_match_id_patch(
        &config,
        &created.id,
        models::UpdateMatchInput {
            side_names: Some(vec![models::UpdateMatchSideNameInput {
                side_id: side_b,
                name: None,
            }]),
            ..Default::default()
        },
    )
    .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "would have no players",
    );
}

/// A side with no team, for the side-name rule tests below.
fn ad_hoc_side(
    client_id: &str,
    name: Option<&str>,
    max_players: Option<i32>,
) -> models::CreateMatchSideInput {
    models::CreateMatchSideInput {
        tournament_squad: None,
        client_id: client_id.to_string(),
        team_id: None,
        name: name.map(str::to_string),
        colour: Some("#2952D9".to_string()),
        max_players,
        team_join_enabled: None,
    }
}

/// A match between `side_a` and a named side "b" the owner plays on, with
/// `side_a_players` invited to `side_a` as guests.
fn side_name_rule_match(
    match_type: models::MatchType,
    side_a: models::CreateMatchSideInput,
    side_a_players: &[&str],
) -> models::CreateMatchInput {
    models::CreateMatchInput {
        tournament_id: None,
        name: "Test Match".to_string(),
        description: "A test match".to_string(),
        match_type,
        starts_at: iso_offset_hours(24),
        location: None,
        sides: vec![side_a, ad_hoc_side("b", Some("Side B"), None)],
        invites: vec![invite_externals("a", side_a_players)],
        creator_side_client_id: Some("b".to_string()),
        score: None,
        winner_side_id: None,
        header_photo_asset_ids: None,
        format: None,
        allow_unassigned: None,
        ranked: None,
    }
}

fn side_of<'a>(m: &'a models::Match, player_name: &str) -> &'a models::MatchSide {
    let side_id = m
        .players
        .iter()
        .find_map(|p| match &*p.member {
            models::Member::External(e) if e.display_name == player_name => p.side_id.clone(),
            _ => None,
        })
        .expect("player is on a side");
    m.sides.iter().find(|s| s.id == side_id).unwrap()
}

/// A side with no team needs a name unless it's capped at 2 or fewer
/// players, whatever the sport: the cap, not the sport, says whether its
/// players' names can stand in for one.
#[tokio::test]
async fn unnamed_side_without_a_small_cap_is_rejected() {
    let (owner_config, _owner) = new_user().await;
    for max_players in [None, Some(3)] {
        let response = matches_post(
            &owner_config,
            side_name_rule_match(
                models::MatchType::Tennis,
                ad_hoc_side("a", None, max_players),
                &["Alex"],
            ),
        )
        .await;
        assert_status_with_content(response, reqwest::StatusCode::BAD_REQUEST, "needs a name");
    }
}

/// With no cap, one or two a side are shown by their players only once the
/// match has been played: before that, more may join.
#[tokio::test]
async fn uncapped_small_sides_are_identified_by_players_once_played() {
    let (owner_config, _owner) = new_user().await;
    let created = matches_post(
        &owner_config,
        side_name_rule_match(
            models::MatchType::Football,
            ad_hoc_side("a", Some("Lights"), None),
            &["Alex"],
        ),
    )
    .await
    .expect("create match");
    assert!(created.sides.iter().all(|s| !s.identified_by_players));

    let mut update = models::UpdateMatchInput::new();
    update.status = Some(models::MatchStatus::InProgress);
    let started = matches_match_id_patch(&owner_config, &created.id, update)
        .await
        .expect("start match");
    assert!(started.sides.iter().all(|s| s.identified_by_players));
}

/// A small side needs no name or colour even before anyone is on it, so its players
/// can be added after the match is created.
#[tokio::test]
async fn empty_unnamed_side_capped_at_two_is_allowed() {
    let (owner_config, _owner) = new_user().await;
    let mut side = ad_hoc_side("a", None, Some(2));
    side.colour = None;
    let created = matches_post(
        &owner_config,
        side_name_rule_match(models::MatchType::Padel, side, &[]),
    )
    .await
    .expect("create match");
    assert!(
        created
            .sides
            .iter()
            .any(|s| s.name.is_none() && s.colour.is_none())
    );
}

/// An unnamed side capped at 2 is allowed in any sport: the API returns no
/// name, and the side's roster preview carries both players for clients to
/// show instead.
#[tokio::test]
async fn unnamed_side_capped_at_two_is_allowed_in_any_sport() {
    let (owner_config, _owner) = new_user().await;
    let created = matches_post(
        &owner_config,
        side_name_rule_match(
            models::MatchType::Football,
            ad_hoc_side("a", None, Some(2)),
            &["Luke Wickenden", "Rob Perry"],
        ),
    )
    .await
    .expect("create match");

    let side = side_of(&created, "Luke Wickenden");
    assert_eq!(side.name, None, "the API returns only a custom name");
    let roster: Vec<&str> = side
        .roster_preview
        .iter()
        .flatten()
        .map(|p| p.name.as_str())
        .collect();
    assert!(
        roster.contains(&"Luke Wickenden") && roster.contains(&"Rob Perry"),
        "expected both players in the roster preview, got {roster:?}"
    );
}

/// A side's custom name comes back as given, even when the side is small
/// enough that it could have gone without one.
#[tokio::test]
async fn named_side_shows_its_name_not_the_player() {
    let (owner_config, _owner) = new_user().await;
    let created = matches_post(
        &owner_config,
        side_name_rule_match(
            models::MatchType::Football,
            ad_hoc_side("a", Some("Blues"), Some(2)),
            &["Alex"],
        ),
    )
    .await
    .expect("create match");
    assert_eq!(side_of(&created, "Alex").name.as_deref(), Some("Blues"));
}

/// Raising an unnamed side's cap past 2 (or removing it) is rejected until
/// the side gets a name — in the same request is fine.
#[tokio::test]
async fn raising_unnamed_side_cap_needs_a_name() {
    let (owner_config, _owner) = new_user().await;
    let created = matches_post(
        &owner_config,
        side_name_rule_match(
            models::MatchType::Tennis,
            ad_hoc_side("a", None, Some(2)),
            &["Alex"],
        ),
    )
    .await
    .expect("create match");
    let side_id = side_of(&created, "Alex").id.clone();
    let settings = |max_players| {
        Some(vec![models::SetSideJoinSettingsInput {
            side_id: side_id.clone(),
            max_players,
            team_join_enabled: false,
        }])
    };

    for max_players in [Some(4), None] {
        let response = matches_match_id_patch(
            &owner_config,
            &created.id,
            models::UpdateMatchInput {
                side_join_settings: settings(max_players),
                ..Default::default()
            },
        )
        .await;
        assert_status_with_content(response, reqwest::StatusCode::BAD_REQUEST, "needs a name");
    }

    let updated = matches_match_id_patch(
        &owner_config,
        &created.id,
        models::UpdateMatchInput {
            side_names: Some(vec![models::UpdateMatchSideNameInput {
                side_id: side_id.clone(),
                name: Some("Alex's lot".to_string()),
            }]),
            side_join_settings: settings(Some(4)),
            ..Default::default()
        },
    )
    .await
    .expect("rename and raise the cap together");
    let side = updated.sides.iter().find(|s| s.id == side_id).unwrap();
    assert_eq!(side.max_players, Some(4));
    assert_eq!(side.name.as_deref(), Some("Alex's lot"));
}

/// Renaming a side that isn't part of the match is rejected.
#[tokio::test]
async fn patch_match_rename_unknown_side_is_rejected() {
    let (config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let created = matches_post(&config, create_match_input(&invitee.profile.id))
        .await
        .expect("create match");

    let response = matches_match_id_patch(
        &config,
        &created.id,
        models::UpdateMatchInput {
            side_names: Some(vec![models::UpdateMatchSideNameInput {
                side_id: "not-a-real-side".to_string(),
                name: Some("Ghost Team".to_string()),
            }]),
            ..Default::default()
        },
    )
    .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "not part of this match",
    );
}

/// The same team/name exclusivity rule enforced at create time
/// (`match_with_a_team_side_fans_out_to_team_followers`'s sibling case) also
/// applies to a post-creation rename: a side linked to a team can't be given
/// a custom name unless another side shares that team.
#[tokio::test]
async fn patch_match_rename_team_side_without_shared_team_is_rejected() {
    let (owner_config, owner) = new_user().await;
    let (_opponent_config, opponent) = new_user().await;

    let team = teams_post(
        &owner_config,
        models::CreateTeamInput {
            name: "Rename FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        },
    )
    .await
    .expect("create team");

    let mut input = match_between(
        "Team Rename Match",
        &[&owner.profile.id],
        &[&opponent.profile.id],
    );
    input.sides[0].team_id = Some(team.id.clone());
    input.sides[0].name = None;
    input.sides[0].colour = None;
    let created = matches_post(&owner_config, input)
        .await
        .expect("create match");
    // Sides come back sorted by their server-assigned id, not input order, so
    // find the team-linked side by its `team_id` rather than assuming index 0.
    let team_side = created
        .sides
        .iter()
        .find(|s| s.team_id.as_deref() == Some(team.id.as_str()))
        .expect("team side present")
        .id
        .clone();

    let response = matches_match_id_patch(
        &owner_config,
        &created.id,
        models::UpdateMatchInput {
            side_names: Some(vec![models::UpdateMatchSideNameInput {
                side_id: team_side,
                name: Some("Not Allowed".to_string()),
            }]),
            ..Default::default()
        },
    )
    .await;
    assert_status_with_content(
        response,
        reqwest::StatusCode::BAD_REQUEST,
        "can't have both a name and a team",
    );
}

#[tokio::test]
async fn get_missing_match_returns_not_found() {
    let (config, _user) = new_user().await;

    let response = matches_match_id_get(&config, "does-not-exist").await;
    assert_not_found(response);
}
