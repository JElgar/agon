//! Exercise the shared rules through real request models, without a database.
use super::*;
use crate::models::UpdateMatchInput;
use poem_openapi::types::ParseFromJSON;
use scoring::{Change, Editor};
use serde_json::{Value, json};

fn input() -> CreateMatchInput {
    CreateMatchInput::parse_from_json(Some(json!({
        "name": "Singles", "description": "", "match_type": "squash",
        "starts_at": "2020-03-01T10:00:00Z",
        "sides": [
            {"client_id":"a","colour":"red","max_players":1},
            {"client_id":"b","colour":"blue","max_players":1}
        ],
        "creator_side_client_id":"a",
        "invites":[{"side_client_id":"b","invited_user_ids":["opponent"],"invited_externals":[]}],
        "score":{"type":"Simple","entries":{"a":2,"b":2}},
        "winner_side_id":"a"
    })))
    .unwrap_or_else(|_| panic!("invalid create fixture"))
}

fn plan(input: CreateMatchInput) -> Result<NewMatch, String> {
    prepare_match(input, "owner", &tournament::Squads::default(), vec![])
}

fn patch(value: Value) -> UpdateMatchInput {
    UpdateMatchInput::parse_from_json(Some(value))
        .unwrap_or_else(|_| panic!("invalid update fixture"))
}

#[test]
fn initial_draw_is_pending_and_only_the_creators_side_has_confirmed() {
    let created = plan(input()).unwrap();
    let player = &created.aggregate.players[0];
    let pending = created.aggregate.match_.pending_score.unwrap();
    let history = created.submission.unwrap();
    assert_eq!(created.aggregate.match_.status, "completed");
    assert!(created.aggregate.match_.confirmed_score.is_none());
    assert_eq!(pending.winner_side_id, None);
    assert_eq!(history.winner_side_id, None);
    assert_eq!(pending.score, history.score);
    assert_eq!(pending.submission_id, history.submission_id);
    assert_eq!(pending.confirmations.len(), 1);
    assert_eq!(history.responses.len(), 1);
    assert_eq!(
        pending.confirmations[0].confirmed_by_player_id,
        player.player_id
    );
    assert_eq!(
        history.responses[0].side_id,
        player.side_id.as_deref().unwrap()
    );
    assert_eq!(history.submitted_by_player_id, player.player_id);
}

#[test]
fn same_draw_is_immediate_for_playing_admin_but_pending_for_side_admin() {
    let agg = plan(input()).unwrap().aggregate;
    let a = &agg.sides[0].side_id;
    let b = &agg.sides[1].side_id;
    let edit = patch(json!({
        "score":{"type":"Simple","entries":{(a):3,(b):3}},
        "winner_side_id":a
    }));
    let Change::Confirm(confirmed) =
        scoring::edit(&agg, &edit, "completed", Editor::MatchAdmin, "owner").unwrap()
    else {
        panic!("a playing match admin can settle the result")
    };
    assert_eq!(confirmed.winner_side_id, None);
    let Change::Pending(pair) =
        scoring::edit(&agg, &edit, "completed", Editor::SideAdmin(b), "off-roster").unwrap()
    else {
        panic!("a side admin needs approval from the other side")
    };
    assert_eq!(pair.pending.score, confirmed.score);
    assert_eq!(pair.pending.winner_side_id, None);
    assert_eq!(pair.history.submitted_by_player_id, "off-roster");
    assert_eq!(&pair.pending.confirmations[0].side_id, b);
    assert_eq!(pair.pending.submission_id, pair.history.submission_id);
}

#[test]
fn resending_a_confirmed_result_leaves_existing_submissions_untouched() {
    let mut agg = plan(input()).unwrap().aggregate;
    let edit = patch(json!({"score":{"type":"Simple","entries":{
        (&agg.sides[0].side_id):1, (&agg.sides[1].side_id):0
    }}}));
    let Change::Confirm(result) =
        scoring::edit(&agg, &edit, "completed", Editor::MatchAdmin, "owner").unwrap()
    else {
        panic!("expected a correction")
    };
    agg.match_.confirmed_score = Some(result);
    assert!(matches!(
        scoring::edit(&agg, &edit, "completed", Editor::MatchAdmin, "owner"),
        Ok(Change::Unchanged)
    ));
}

#[test]
fn both_paths_reject_team_overrides_until_another_side_shares_the_team() {
    let mut request = input();
    request.sides[0].team_id = Some("club".into());
    request.sides[0].name = Some("First".into());
    assert!(
        validation::new_sides(&request.sides, &HashMap::new())
            .unwrap_err()
            .contains("both a name and a team")
    );
    request.sides[0].name = None;
    assert!(
        validation::new_sides(&request.sides, &HashMap::new())
            .unwrap_err()
            .contains("both a colour and a team")
    );
    request.sides[0].colour = None;
    let mut agg = plan(request).unwrap().aggregate;
    let side = agg.sides.iter().position(|s| s.team_id.is_some()).unwrap();
    let id = &agg.sides[side].side_id;
    let rename = patch(json!({"side_names":[{"side_id":id,"name":"First"}]}));
    let colour = patch(json!({"side_colours":[{"side_id":id,"colour":"green"}]}));
    for change in [&rename, &colour] {
        assert!(
            validation::edited_sides(&agg, change, &[])
                .unwrap_err()
                .contains("shares that team")
        );
    }
    agg.sides[1 - side].team_id = Some("club".into());
    for change in [&rename, &colour] {
        validation::edited_sides(&agg, change, &[]).unwrap();
    }
    let mut derby = input();
    for side in &mut derby.sides {
        side.team_id = Some("club".into());
        side.name = Some(side.client_id.clone());
    }
    plan(derby).unwrap();
}

#[test]
fn preserve_legacy_unnamed_sides_but_reject_new_identity_violations() {
    let mut agg = plan(input()).unwrap().aggregate;
    let id = agg.sides[0].side_id.clone();
    let settings = vec![(id, None, false)];
    assert!(
        validation::edited_sides(&agg, &patch(json!({})), &settings)
            .unwrap_err()
            .contains("needs a name")
    );
    agg.sides[0].max_players = None;
    validation::edited_sides(&agg, &patch(json!({"description":"Edit"})), &[]).unwrap();
    let mut request = input();
    request.sides[0].max_players = None;
    assert!(plan(request).err().unwrap().contains("needs a name"));
}

#[test]
fn removing_the_only_player_and_naming_the_empty_side_in_one_edit_is_allowed() {
    let agg = plan(input()).unwrap().aggregate;
    let owner = &agg.players[0];
    let mut changes = json!({"removed_player_ids":[owner.player_id]});
    assert!(
        validation::edited_sides(&agg, &patch(changes.clone()), &[])
            .unwrap_err()
            .contains("would have no players")
    );
    changes["side_names"] = json!([{"side_id":owner.side_id,"name":"Hosts"}]);
    validation::edited_sides(&agg, &patch(changes), &[]).unwrap();
}

#[test]
fn only_reserved_invitations_consume_capacity() {
    let mut request = input();
    request.invites[0].invited_user_ids.push("another".into());
    request.invites[0].reserve_spot = Some(true);
    assert!(
        plan(request)
            .err()
            .unwrap()
            .contains("over its max_players")
    );
    let mut request = input();
    request.invites[0].invited_user_ids.push("another".into());
    let created = plan(request).unwrap();
    assert_eq!(created.invitations.len(), 2);
    assert_eq!(created.aggregate.players.len(), 3);
}

#[test]
fn scheduled_and_completed_matches_have_different_time_boundaries() {
    let now = chrono::Utc::now();
    let boundary = now - MAX_SCHEDULED_START_IN_PAST;
    assert!(validate_start(boundary, false, now).is_err());
    assert!(validate_start(boundary + chrono::Duration::seconds(1), false, now).is_ok());
    assert!(validate_start(now, true, now).is_ok());
    assert!(validate_start(now + chrono::Duration::seconds(1), true, now).is_err());
}

#[test]
fn invalid_sport_for_ranking_fails_on_create_and_on_switch() {
    let mut request = input();
    request.match_type = crate::models::MatchType::Other;
    request.ranked = Some(true);
    let error = plan(request).err().unwrap();
    assert!(error.contains("no rating ladder"));
    let mut agg = plan(input()).unwrap().aggregate;
    agg.match_.match_type = "other".into();
    let enable = patch(json!({"ranked":true}));
    let result = ranked::edit(&agg, &enable, "completed", None, chrono::Utc::now());
    assert_eq!(result.unwrap_err(), error);
}

#[test]
fn side_admin_on_the_roster_uses_player_id_and_assigned_side_for_the_submission() {
    let mut agg = plan(input()).unwrap().aggregate;
    agg.players[1].invitation = None;
    let player = &agg.players[1];
    let side = player.side_id.as_deref().unwrap();
    let change = patch(json!({"score":{"type":"Simple","entries":{(side):1}}}));
    let Change::Pending(pair) = scoring::edit(
        &agg,
        &change,
        "completed",
        Editor::SideAdmin(side),
        "opponent",
    )
    .unwrap() else {
        panic!("side admins must submit for confirmation")
    };
    assert_eq!(pair.history.submitted_by_player_id, player.player_id);
    assert_eq!(pair.history.responses[0].side_id, side);
}
