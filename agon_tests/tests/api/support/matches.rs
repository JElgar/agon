use agon_client::ApiCall;
use agon_client::Client;
use agon_client::models;

/// An RFC-3339 UTC timestamp `hours` from now (negative => in the past). Used to
/// build match times that satisfy the server's scheduled-in-future /
/// completed-in-past rule without hard-coding a date that eventually goes stale.
pub(crate) fn iso_offset_hours(hours: i64) -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() + chrono::Duration::hours(hours)
}

/// A minimal two-sided match: sides "a" and "b", one invited user on side "a".
/// Scheduled in the future (no score), so it passes create-time validation.
pub(crate) fn create_match_input(invited_user_id: &str) -> models::CreateMatchInput {
    models::CreateMatchInput {
        tournament_id: None,
        name: "Test Match".to_string(),
        description: "A test match".to_string(),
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
                max_players: None,
                team_join_enabled: None,
            },
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "b".to_string(),
                team_id: None,
                name: Some("Side B".to_string()),
                colour: Some("#2952D9".to_string()),
                max_players: None,
                team_join_enabled: None,
            },
        ],
        invites: vec![models::CreateMatchInviteInput {
            reserve_spot: None,
            side_client_id: Some("a".to_string()),
            invited_user_ids: vec![invited_user_id.to_string()],
            invited_externals: vec![],
        }],
        creator_side_client_id: None,
        score: None,
        winner_side_id: None,
        header_photo_asset_ids: None,
        format: None,
        allow_unassigned: None,
        ranked: None,
    }
}

/// A two-sided match wiring specific users onto each side. The first id on
/// `side_a`, when there is one, is the creator: they play in their own match via
/// `creator_side_client_id` (a self-invite is rejected). Everyone else is an
/// invited player. Every user carries a `user_id` from creation, so all of them
/// are fan-out participants immediately (before any acceptance) — which is what
/// the feed-scenario tests rely on. `side_a`/`side_b` are the user ids to put on
/// sides "a" and "b" respectively.
pub(crate) fn match_between(
    name: &str,
    side_a: &[&str],
    side_b: &[&str],
) -> models::CreateMatchInput {
    let (creator_plays, invited_a) = match side_a.split_first() {
        Some((_creator, rest)) => (true, rest),
        None => (false, side_a),
    };
    let invite_side = |client_id: &str, ids: &[&str]| models::CreateMatchInviteInput {
        reserve_spot: None,
        side_client_id: Some(client_id.to_string()),
        invited_user_ids: ids.iter().map(|id| id.to_string()).collect(),
        invited_externals: vec![],
    };
    models::CreateMatchInput {
        tournament_id: None,
        name: name.to_string(),
        description: "A test match".to_string(),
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
                max_players: None,
                team_join_enabled: None,
            },
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "b".to_string(),
                team_id: None,
                name: Some("Side B".to_string()),
                colour: Some("#2952D9".to_string()),
                max_players: None,
                team_join_enabled: None,
            },
        ],
        invites: vec![invite_side("a", invited_a), invite_side("b", side_b)],
        creator_side_client_id: creator_plays.then(|| "a".to_string()),
        score: None,
        winner_side_id: None,
        header_photo_asset_ids: None,
        format: None,
        allow_unassigned: None,
        ranked: None,
    }
}

/// Invite one or more Agon users onto a side.
pub(crate) fn invite_users(side_client_id: &str, ids: &[&str]) -> models::CreateMatchInviteInput {
    models::CreateMatchInviteInput {
        reserve_spot: None,
        side_client_id: Some(side_client_id.to_string()),
        invited_user_ids: ids.iter().map(|id| id.to_string()).collect(),
        invited_externals: vec![],
    }
}

/// Invite one or more external (unaccounted) people by name onto a side. Each
/// gets a minted invite token, surfaced on the created match's external player —
/// the credential the by-token accept flow (invite link) uses. `client_id` is
/// just `name` here (unique enough within a test), mirroring how a real
/// client would generate one per tagged guest before the match exists.
pub(crate) fn invite_externals(
    side_client_id: &str,
    names: &[&str],
) -> models::CreateMatchInviteInput {
    models::CreateMatchInviteInput {
        reserve_spot: None,
        side_client_id: Some(side_client_id.to_string()),
        invited_user_ids: vec![],
        invited_externals: names
            .iter()
            .map(|n| models::CreateMatchExternalInviteInput {
                client_id: n.to_string(),
                name: n.to_string(),
            })
            .collect(),
    }
}

/// A completed (already-played) tennis match: the creator plays on side "a" and
/// submits a final score (creator wins), with `invites` placing the opponent(s)
/// on side "b". A past `starts_at` + a score => status Completed, so accepting an
/// invitation into it credits the accepter's stats (a scheduled match wouldn't).
pub(crate) fn completed_match(
    invites: Vec<models::CreateMatchInviteInput>,
) -> models::CreateMatchInput {
    models::CreateMatchInput {
        tournament_id: None,
        name: "Completed Match".to_string(),
        description: "already played".to_string(),
        match_type: models::MatchType::Tennis,
        starts_at: iso_offset_hours(-2),
        location: None,
        sides: vec![
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "a".to_string(),
                team_id: None,
                name: Some("Side A".to_string()),
                colour: Some("#2952D9".to_string()),
                max_players: None,
                team_join_enabled: None,
            },
            models::CreateMatchSideInput {
                tournament_squad: None,
                client_id: "b".to_string(),
                team_id: None,
                name: Some("Side B".to_string()),
                colour: Some("#2952D9".to_string()),
                max_players: None,
                team_join_enabled: None,
            },
        ],
        invites,
        creator_side_client_id: Some("a".to_string()),
        score: Some(simple_score("a", "b", 6, 3)),
        winner_side_id: Some("a".to_string()),
        header_photo_asset_ids: None,
        format: None,
        allow_unassigned: None,
        ranked: None,
    }
}

/// A simple score for the two default sides ("a"/"b" client ids map to real
/// side ids on the created match, so we read them off the created match).
pub(crate) fn simple_score(side_a: &str, side_b: &str, a: u32, b: u32) -> models::Score {
    models::Score::SimpleScore(models::ScoreSimpleScore {
        type_: models::ScoreSimpleScoreType::Simple,
        entries: std::collections::HashMap::from([
            (side_a.to_string(), a),
            (side_b.to_string(), b),
        ]),
    })
}

/// The bearer token minted for an external (unaccounted) invitee, pulled off a
/// created match's players. Panics if no external player carries a token invite —
/// the by-token accept flow depends on this credential existing.
pub(crate) fn external_invite_token(match_: &models::Match) -> String {
    match_
        .players
        .iter()
        .find_map(|p| match &p.member {
            models::Member::ExternalMember(ext) => {
                ext.invitation.as_ref().and_then(|inv| match &inv.kind {
                    models::InvitationKind::TokenInvitation(t) => Some(t.invite_token.clone()),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("an external player with a token invitation")
}

/// The real side id a linked Agon user is assigned to on a match. Sides are
/// returned keyed (and sorted) by side id, not creation order, so
/// `match_.sides[0]`/`[1]` don't reliably correspond to a particular
/// `side_client_id` used at create time — resolve by roster membership
/// instead.
pub(crate) fn side_id_for_user(match_: &models::Match, user_id: &str) -> String {
    match_
        .players
        .iter()
        .find(|p| matches!(&p.member, models::Member::UserMember(u) if u.user_id == user_id))
        .and_then(|p| p.side_id.clone())
        .expect("player with a side assigned")
}

/// The stable, match-scoped player id a linked Agon user is assigned —
/// what score events (batting/bowling entries, goal scorers/assists) key by,
/// as opposed to their (stable, cross-match) Agon user id.
pub(crate) fn player_id_for_user(match_: &models::Match, user_id: &str) -> String {
    match_
        .players
        .iter()
        .find_map(|p| match &p.member {
            models::Member::UserMember(u) if u.user_id == user_id => Some(u.id.clone()),
            _ => None,
        })
        .expect("player with that user id")
}

/// Accept `config`'s own pending invitation to `match_id`, found in their
/// inbox. A genuinely invited (non-creator) participant's contribution only
/// counts toward their stats once accepted — the creator/self-added case has
/// no invitation to accept in the first place.
pub(crate) async fn accept_match_invitation(config: &Client, match_id: &str) {
    let inbox = config
        .api()
        .list_my_invitations(None, None, None)
        .result()
        .await
        .expect("inbox");
    let detail = inbox
        .items
        .iter()
        .find(|i| {
            matches!(&i.context, models::InvitationContext::MatchContext(ctx) if ctx.match_id == match_id)
        })
        .expect("match invitation in inbox");
    config
        .api()
        .respond_to_invitation(
            &detail.invitation.id,
            &models::RespondToInvitationInput {
                response: models::InvitationResponse::Accepted,
                side_id: None,
            },
        )
        .result()
        .await
        .expect("accept invitation");
}

/// Makes `user_id` a `SideAdmin` of `side_id`. A plain player can't submit a
/// score, and a match admin's own score confirms immediately, so a score that
/// waits on the other side comes from a side admin.
pub(crate) async fn grant_side_admin(
    admin_config: &Client,
    match_id: &str,
    side_id: &str,
    user_id: &str,
) {
    admin_config
        .api()
        .set_side_admins(
            match_id,
            side_id,
            &models::SetSideAdminsInput {
                user_ids: vec![user_id.to_string()],
            },
        )
        .result()
        .await
        .expect("grant side admin");
}
