use crate::access::{AuthSchema, require_uid};
use crate::assets::Assets;
use crate::hydrate::{hydrate_match, tournaments_for_matches};
use crate::joining::{
    JoinScope, caller_meets_eligibility_rules, caller_team_join_sides, full_reason,
    join_scope_from_link, open_full_reason, open_join_effective_policy, open_join_individual_scope,
    open_join_max_open_spots, resolve_join_target,
};
use crate::mapping;
use crate::mapping::{
    dao_internal, join_link_from_record, join_link_scope_from_record, join_link_scope_to_record,
    match_from_records, match_player_role_from_record, rating_ladder,
};
use crate::media::sign_match_headers;
use crate::membership::{CreateJoinLinkInput, JoinLink, JoinLinkPreview, JoinMatchInput};
use crate::models::{ApiError, ApiErrorKind, Match};
use crate::permissions::{
    caller_is_match_admin, caller_is_participant, caller_match_authority_role,
    caller_match_membership,
};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::http::StatusCode;
use poem::web::Data;
use poem::{Error, Result};
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

#[derive(ApiResponse)]
enum CreateJoinLinkResponse {
    #[oai(status = 200)]
    JoinLink(Json<JoinLink>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// Only a match admin may create a join link.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListJoinLinksResponse {
    #[oai(status = 200)]
    JoinLinks(Json<Vec<JoinLink>>),

    /// Only a match admin may list this match's join links.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum RevokeJoinLinkResponse {
    #[oai(status = 204)]
    Ok,

    /// Only a match admin may revoke this join link.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetJoinLinkPreviewResponse {
    #[oai(status = 200)]
    Preview(Json<JoinLinkPreview>),

    /// No such link, or it's been revoked.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum JoinMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    #[oai(status = 400)]
    ValidationError(Json<ApiError>),

    #[oai(status = 404)]
    NotFound(Json<ApiError>),

    /// The match or the targeted side is full, or the caller is already on
    /// the roster — see `ApiError::kind`.
    #[oai(status = 409)]
    Conflict(Json<ApiError>),
}

#[derive(ApiResponse)]
enum LeaveMatchResponse {
    /// The caller is no longer on the roster.
    #[oai(status = 204)]
    Ok,

    /// The caller is the match's owner — they must transfer ownership (`POST
    /// /matches/:match_id/transfer-ownership`) before they can leave.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    /// The match doesn't exist, or the caller isn't an accepted player on it.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Whether two scopes allow the same joins: same sides (order aside) and the
/// same unassigned setting.
fn same_join_scope(
    a: &dao::records::JoinLinkScopeRecord,
    b: &dao::records::JoinLinkScopeRecord,
) -> bool {
    let sorted = |ids: &Option<Vec<String>>| {
        ids.as_ref().map(|v| {
            let mut v = v.clone();
            v.sort();
            v.dedup();
            v
        })
    };
    a.allow_unassigned == b.allow_unassigned && sorted(&a.side_ids) == sorted(&b.side_ids)
}

pub(super) struct JoinLinksApi;

#[OpenApi]
impl JoinLinksApi {
    /// Create a match join link.
    ///
    /// Mint a shareable, many-use join link for a match. Unlike
    /// `POST /matches/:id/invitations` (single-use, pre-bound to one named
    /// person), the same link's token may be used by any number of different
    /// people, bounded only by the match's own capacity — see
    /// `POST /matches/:id/join`. If an active link with the same scope
    /// already exists it is returned instead of creating another.
    #[oai(
        path = "/matches/:match_id/join-links",
        method = "post",
        operation_id = "create_join_link"
    )]
    async fn create_join_link(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<CreateJoinLinkInput>,
    ) -> Result<CreateJoinLinkResponse> {
        info!("Creating join link for match {match_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(CreateJoinLinkResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };

        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(CreateJoinLinkResponse::Forbidden(PlainText(
                "only a match admin can create a join link".into(),
            )));
        }

        if let Some(ids) = &input.scope.side_ids {
            if let Some(bad) = ids
                .iter()
                .find(|sid| !agg.sides.iter().any(|s| &s.side_id == *sid))
            {
                return Ok(CreateJoinLinkResponse::ValidationError(PlainText(format!(
                    "side `{bad}` is not part of this match"
                ))));
            }
            // An empty list means "no side is allowed" (force-unassigned —
            // see `JoinLinkScope`'s doc comment); without unassigned also
            // available, this link could never resolve to anything. Checked
            // against the *effective* (match-capped) availability, not just
            // this link's own `allow_unassigned` — a link that only declares
            // it truthfully but the match's own `allow_unassigned` caps away
            // would be just as dead-on-arrival, silently.
            if ids.is_empty() && !(input.scope.allow_unassigned && agg.match_.allow_unassigned) {
                return Ok(CreateJoinLinkResponse::ValidationError(PlainText(
                    "this link would never be joinable — allow at least one side, or unassigned \
                     (the match itself must also allow unassigned)"
                        .into(),
                )));
            }
        }

        // Sharing asks for "a link with these settings": hand back the
        // existing active one rather than minting a duplicate each time.
        let wanted = join_link_scope_to_record(&input.scope);
        let existing = dao
            .list_match_join_links(&match_id, None, 100)
            .await
            .map_err(dao_internal)?;
        if let Some(found) = existing
            .items
            .iter()
            .find(|l| l.revoked_at.is_none() && same_join_scope(&l.scope, &wanted))
        {
            return Ok(CreateJoinLinkResponse::JoinLink(Json(
                join_link_from_record(found),
            )));
        }

        let now = now_iso();
        let link = dao::records::JoinLinkRecord {
            id: new_id(),
            token: new_id(),
            context: dao::records::InvitationContextRecord::Match {
                match_id: match_id.clone(),
                match_name: agg.match_.name.clone(),
            },
            scope: wanted,
            created_by_user_id: uid,
            created_at: now,
            revoked_at: None,
        };
        dao.create_join_link(&link).await.map_err(dao_internal)?;

        Ok(CreateJoinLinkResponse::JoinLink(Json(
            join_link_from_record(&link),
        )))
    }

    /// List a match's join links, newest first.
    #[oai(
        path = "/matches/:match_id/join-links",
        method = "get",
        operation_id = "list_join_links"
    )]
    async fn list_join_links(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<ListJoinLinksResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(ListJoinLinksResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(ListJoinLinksResponse::Forbidden(PlainText(
                "only a match admin can list this match's join links".into(),
            )));
        }

        // A single page is plenty — a match realistically has a handful of
        // links at most; add cursor pagination to the response if that stops
        // holding.
        let page = dao
            .list_match_join_links(&match_id, None, 100)
            .await
            .map_err(dao_internal)?;
        Ok(ListJoinLinksResponse::JoinLinks(Json(
            page.items.iter().map(join_link_from_record).collect(),
        )))
    }

    /// Revoke a join link.
    ///
    /// Soft — the link stops accepting new joins, but players who already
    /// joined through it stay on the roster.
    #[oai(
        path = "/matches/:match_id/join-links/:join_link_id",
        method = "delete",
        operation_id = "revoke_join_link"
    )]
    async fn revoke_join_link(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(join_link_id): Path<String>,
    ) -> Result<RevokeJoinLinkResponse> {
        let uid = require_uid(dao, &jwt_data).await?;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(RevokeJoinLinkResponse::NotFound(PlainText(
                    "match not found".into(),
                )));
            }
        };
        if !caller_is_match_admin(dao, &agg, &uid).await? {
            return Ok(RevokeJoinLinkResponse::Forbidden(PlainText(
                "only a match admin can revoke this match's join links".into(),
            )));
        }

        match dao
            .get_join_link(&join_link_id)
            .await
            .map_err(dao_internal)?
        {
            Some(link) if matches!(&link.context, dao::records::InvitationContextRecord::Match { match_id: m, .. } if m == &match_id) =>
                {}
            _ => {
                return Ok(RevokeJoinLinkResponse::NotFound(PlainText(
                    "join link not found".into(),
                )));
            }
        }

        dao.revoke_join_link(&join_link_id, &now_iso())
            .await
            .map_err(|e| match e {
                dao::DaoError::NotFound(_) => {
                    Error::from_string("join link not found", StatusCode::NOT_FOUND)
                }
                other => dao_internal(other),
            })?;
        Ok(RevokeJoinLinkResponse::Ok)
    }

    /// Preview a join link by token.
    ///
    /// Public, unauthenticated preview of a join link — same shape of
    /// exception as `GET /invitations/by-token/:token`: a link has to be
    /// previewable before the holder has signed in. Enough for a client to
    /// render "Join Sunday 5-a-side (Team A) — 6/10 joined".
    #[oai(
        path = "/join-links/by-token/:token",
        method = "get",
        operation_id = "get_join_link_preview"
    )]
    async fn get_join_link_preview(
        &self,
        Data(dao): Data<&dao::Dao>,
        Path(token): Path<String>,
    ) -> Result<GetJoinLinkPreviewResponse> {
        let link = match dao
            .get_join_link_by_token(&token)
            .await
            .map_err(dao_internal)?
        {
            Some(l) if l.revoked_at.is_none() => l,
            _ => {
                return Ok(GetJoinLinkPreviewResponse::NotFound(PlainText(
                    "no join link matches that token".into(),
                )));
            }
        };
        let dao::records::InvitationContextRecord::Match {
            match_id,
            match_name,
        } = &link.context
        else {
            return Ok(GetJoinLinkPreviewResponse::NotFound(PlainText(
                "no join link matches that token".into(),
            )));
        };
        let Some(agg) = dao.get_match(match_id).await.map_err(dao_internal)? else {
            return Ok(GetJoinLinkPreviewResponse::NotFound(PlainText(
                "no join link matches that token".into(),
            )));
        };

        Ok(GetJoinLinkPreviewResponse::Preview(Json(JoinLinkPreview {
            match_id: match_id.clone(),
            match_name: match_name.clone(),
            starts_at: mapping::parse_ts(&agg.match_.starts_at),
            scope: join_link_scope_from_record(&link.scope),
            total_player_count: agg.match_.total_player_count as u32,
            max_players: agg.effective_max_players(),
            ranked: agg.match_.ranked,
            rating_ladder: rating_ladder(&agg.match_),
        })))
    }

    /// Join a match.
    ///
    /// Join a match — via a join link's token, or (omitting `token`)
    /// team-roster self-join, resolved via `caller_team_join_sides`. Both
    /// branches share this same capacity-checked primitive from here on.
    #[oai(
        path = "/matches/:match_id/join",
        method = "post",
        operation_id = "join_match"
    )]
    async fn join_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<JoinMatchInput>,
    ) -> Result<JoinMatchResponse> {
        info!("Joining match {match_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let input = input.0;

        let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
            Some(a) => a,
            None => {
                return Ok(JoinMatchResponse::NotFound(Json(ApiError::new(
                    ApiErrorKind::NotFound,
                    "match not found",
                ))));
            }
        };

        if caller_is_participant(&agg.players, &uid) {
            return Ok(JoinMatchResponse::Conflict(Json(ApiError::new(
                ApiErrorKind::AlreadyOnRoster,
                "you're already on this match's roster",
            ))));
        }

        // Two ways in: a join-link token, or (no token) team self-join —
        // an accepted member of a side's team, where that side has opted
        // into it (`MatchSide.team_join_enabled`). Either way resolves to
        // the same `JoinScope`, so everything from here on (side
        // resolution, capacity, the actual write) is shared.
        let (scope, joined_via) = match &input.token {
            Some(token) => {
                let link = match dao
                    .get_join_link_by_token(token)
                    .await
                    .map_err(dao_internal)?
                {
                    Some(l) if l.revoked_at.is_none() => l,
                    _ => {
                        return Ok(JoinMatchResponse::NotFound(Json(ApiError::new(
                            ApiErrorKind::NotFound,
                            "join link not found",
                        ))));
                    }
                };
                match &link.context {
                    dao::records::InvitationContextRecord::Match { match_id: m, .. }
                        if m == &match_id => {}
                    _ => {
                        return Ok(JoinMatchResponse::NotFound(Json(ApiError::new(
                            ApiErrorKind::NotFound,
                            "join link not found",
                        ))));
                    }
                }
                let scope = join_scope_from_link(&link, agg.match_.allow_unassigned);
                let joined_via = dao::records::JoinSourceRecord::Link {
                    link_id: link.id.clone(),
                };
                (scope, joined_via)
            }
            None => {
                let eligible = caller_team_join_sides(dao, &agg, &uid).await?;
                if !eligible.is_empty() {
                    let scope = JoinScope {
                        allowed_side_ids: Some(eligible),
                        allow_unassigned: agg.match_.allow_unassigned,
                    };
                    (scope, dao::records::JoinSourceRecord::SelfServe)
                } else if let Some(scope) = open_join_individual_scope(&agg) {
                    (scope, dao::records::JoinSourceRecord::Open)
                } else {
                    return Ok(JoinMatchResponse::ValidationError(Json(ApiError::new(
                        ApiErrorKind::ValidationError,
                        "you're not eligible to join this match directly — ask for a join link \
                         or invite instead",
                    ))));
                }
            }
        };
        let is_open_join = matches!(joined_via, dao::records::JoinSourceRecord::Open);

        let target_side_id = match resolve_join_target(&scope, input.side_id.as_deref(), &agg.sides)
        {
            Ok(t) => t,
            Err(msg) => {
                return Ok(JoinMatchResponse::ValidationError(Json(ApiError::new(
                    ApiErrorKind::ValidationError,
                    msg,
                ))));
            }
        };

        if is_open_join {
            // `open_join_individual_scope` only ever offers a target
            // (side or unassigned) that has an effective policy, so this
            // is safe. Checked against the *resolved* target rather than
            // up front, since under `PerSide` each candidate side can carry
            // different rules/approval.
            let policy = open_join_effective_policy(&agg, target_side_id.as_deref())
                .expect("a resolved open-join target always has an effective policy");
            if policy.requires_approval {
                return Ok(JoinMatchResponse::ValidationError(Json(ApiError::new(
                    ApiErrorKind::ValidationError,
                    "this match asks you to request to join first — see \
                     POST /matches/:match_id/join-requests",
                ))));
            }
            if let Some(reason) =
                caller_meets_eligibility_rules(dao, policy.rules, &agg, &uid).await?
            {
                return Ok(JoinMatchResponse::ValidationError(Json(ApiError::new(
                    ApiErrorKind::ValidationError,
                    reason,
                ))));
            }
        }

        // Capacity, checked here for a precise error; `Dao::join_match_tx`/
        // `Dao::join_open_match_tx` re-checks atomically as the last-moment
        // race guard (its own doc comment covers why the split). An open
        // join additionally respects the open/ringer-specific caps, via
        // `open_full_reason`.
        let effective_max = agg.effective_max_players();
        let full = if is_open_join {
            let max_open_spots = agg.match_.open_join.as_ref().map(open_join_max_open_spots);
            open_full_reason(&agg, target_side_id.as_deref(), max_open_spots.flatten())
        } else {
            full_reason(&agg, target_side_id.as_deref())
        };
        if let Some((kind, message)) = full {
            return Ok(JoinMatchResponse::Conflict(Json(ApiError::new(
                kind, message,
            ))));
        }

        let target_side = target_side_id
            .as_ref()
            .and_then(|sid| agg.sides.iter().find(|s| &s.side_id == sid));

        let player = dao::records::MatchPlayerRecord {
            player_id: new_id(),
            user_id: Some(uid.clone()),
            display_name: None,
            side_id: target_side_id.clone(),
            is_member_of_team: None,
            invitation: None,
            joined_via: Some(joined_via),
        };

        let join_result = if is_open_join {
            let max_open_spots = agg
                .match_
                .open_join
                .as_ref()
                .and_then(open_join_max_open_spots);
            let side_max_open_spots = target_side.and_then(|s| s.max_open_spots);
            dao.join_open_match_tx(
                &match_id,
                &player,
                target_side.and_then(|s| s.max_players),
                effective_max,
                side_max_open_spots,
                max_open_spots,
                &agg.match_.starts_at,
                &now_iso(),
            )
            .await
        } else {
            dao.join_match_tx(
                &match_id,
                &player,
                target_side.and_then(|s| s.max_players),
                effective_max,
                &agg.match_.starts_at,
                &now_iso(),
            )
            .await
        };
        if let Err(e) = join_result {
            return match e {
                // The atomic guard caught a race the pre-check above missed —
                // capacity changed underneath it (the player put's own
                // condition, keyed on a fresh id, effectively never fails, so
                // this is always the cap `ADD` guard). Re-classify from a
                // fresh read rather than guessing; `MatchFull` is the honest
                // fallback if the match vanished entirely in between.
                dao::DaoError::Conflict(_) => {
                    let fresh = dao.get_match(&match_id).await.map_err(dao_internal)?;
                    let (kind, message) = fresh
                        .as_ref()
                        .and_then(|agg| match (is_open_join, agg.match_.open_join.as_ref()) {
                            (true, Some(scope)) => open_full_reason(
                                agg,
                                target_side_id.as_deref(),
                                open_join_max_open_spots(scope),
                            ),
                            (true, None) => None,
                            (false, _) => full_reason(agg, target_side_id.as_deref()),
                        })
                        .unwrap_or((ApiErrorKind::MatchFull, "this match is full"));
                    Ok(JoinMatchResponse::Conflict(Json(ApiError::new(
                        kind, message,
                    ))))
                }
                other => Err(dao_internal(other)),
            };
        }

        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(JoinMatchResponse::NotFound(Json(ApiError::new(
                ApiErrorKind::NotFound,
                "match not found",
            ))));
        };
        let tournaments = tournaments_for_matches(dao, [&agg.match_]).await?;
        let mut m = match_from_records(&agg.match_, &agg.sides, &agg.players, false, &tournaments);
        m.viewer_role =
            caller_match_authority_role(&agg.match_, &uid).map(match_player_role_from_record);
        sign_match_headers(assets, &mut m);
        let m = hydrate_match(dao, m).await?;
        Ok(JoinMatchResponse::Match(Json(m)))
    }

    /// Leave a match.
    ///
    /// Leave a match the caller is an accepted player on. Mirrors `POST
    /// /teams/:team_id/leave` exactly: the owner can't leave this way —
    /// `POST /matches/:match_id/transfer-ownership` first, which hands the
    /// role to someone else and demotes the caller to admin, at which point
    /// this works. Without that block a leaving owner would take the role
    /// with them, leaving the match permanently ownerless. This is the one
    /// action left to a plain player once they're no longer able to edit the
    /// match, manage its roster, or record its result themselves.
    #[oai(
        path = "/matches/:match_id/leave",
        method = "post",
        operation_id = "leave_match"
    )]
    async fn leave_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<LeaveMatchResponse> {
        info!("Leaving match {match_id}");
        let uid = require_uid(dao, &jwt_data).await?;

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(LeaveMatchResponse::NotFound(PlainText(
                "match not found".into(),
            )));
        };
        let Some(player) = caller_match_membership(&agg.players, &uid) else {
            return Ok(LeaveMatchResponse::NotFound(PlainText(
                "you're not a player on this match".into(),
            )));
        };
        if caller_match_authority_role(&agg.match_, &uid)
            == Some(dao::records::MatchPlayerRole::Owner)
        {
            return Ok(LeaveMatchResponse::ValidationError(PlainText(
                "transfer ownership to someone else before leaving".into(),
            )));
        }

        dao.remove_match_players(&match_id, std::slice::from_ref(player))
            .await
            .map_err(dao_internal)?;
        dao.refresh_side_roster_previews(&match_id)
            .await
            .map_err(dao_internal)?;
        Ok(LeaveMatchResponse::Ok)
    }
}
