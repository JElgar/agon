use crate::support::matches::iso_offset_hours;
use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

/// A two-sided match the creator plays in (side "a"), with room on side "b"
/// for others to self-serve join — no invitees. `allow_unassigned`/the
/// per-side caps are the knobs each test in this section varies.
pub(crate) fn joinable_match_input(
    allow_unassigned: Option<bool>,
    side_a_max: Option<i32>,
    side_b_max: Option<i32>,
) -> models::CreateMatchInput {
    models::CreateMatchInput {
        tournament_id: None,
        name: "Joinable Match".to_string(),
        description: "join-link test".to_string(),
        match_type: models::MatchType::Tennis,
        starts_at: iso_offset_hours(24),
        location: None,
        sides: vec![
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "a".to_string(),
                team_id: None,
                name: Some("Side A".to_string()),
                colour: Some("#2952D9".to_string()),
                max_players: side_a_max,
                team_join_enabled: None,
            },
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "b".to_string(),
                team_id: None,
                name: Some("Side B".to_string()),
                colour: Some("#2952D9".to_string()),
                max_players: side_b_max,
                team_join_enabled: None,
            },
        ],
        invites: vec![],
        creator_side_client_id: Some("a".to_string()),
        score: None,
        winner_side_id: None,
        header_photo_asset_ids: None,
        format: None,
        allow_unassigned,
        ranked: None,
    }
}

/// A join-link scope allowing any of the match's sides, plus unassigned —
/// capped by the match's own `allow_unassigned` at resolve time (see
/// `JoinLinkScope`'s doc comment).
pub(crate) fn any_side_scope() -> models::JoinLinkScope {
    models::JoinLinkScope {
        side_ids: None,
        allow_unassigned: Some(true),
    }
}

/// A join-link scope restricted to exactly these sides — no unassigned
/// fallback.
pub(crate) fn sides_scope(side_ids: Vec<String>) -> models::JoinLinkScope {
    models::JoinLinkScope {
        side_ids: Some(side_ids),
        allow_unassigned: Some(false),
    }
}

/// The other of the match's two sides from `known_side_id` (both created by
/// `joinable_match_input`, so there are always exactly two).
pub(crate) fn other_side_id(match_: &models::Match, known_side_id: &str) -> String {
    match_
        .sides
        .iter()
        .find(|s| s.id != known_side_id)
        .expect("a second side")
        .id
        .clone()
}

/// The id of `config`'s own invitation to `match_id`, found in their inbox.
async fn match_invitation_id(config: &Configuration, match_id: &str) -> String {
    users_me_invitations_get(config, None, None, None)
        .await
        .expect("inbox")
        .items
        .into_iter()
        .find(|i| {
            matches!(&*i.context, models::InvitationContext::Match(ctx) if ctx.match_id == match_id)
        })
        .expect("match invitation in inbox")
        .invitation
        .id
}

/// Accept `config`'s own invitation to `match_id` by id.
pub(crate) async fn accept_invitation(
    config: &Configuration,
    match_id: &str,
) -> Result<models::Invitation, openapi::apis::Error<InvitationsInvitationIdRespondPostError>> {
    let invitation_id = match_invitation_id(config, match_id).await;
    invitations_invitation_id_respond_post(
        config,
        &invitation_id,
        models::RespondToInvitationInput {
            response: models::InvitationResponse::Accepted,
            side_id: None,
        },
    )
    .await
}
