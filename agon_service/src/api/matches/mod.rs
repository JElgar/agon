//! List, read and write match routes. Keep all methods for each path in
//! this one OpenAPI implementation so schema generation retains every verb.

mod convert_to_tournament;
mod create;
mod update;

use crate::access::{AuthSchema, DeviceTouchCache, require_uid_scoped};
use crate::assets::Assets;
use crate::auth::JwtClaims;
use crate::hydrate::{
    batch_team_metas, hydrate_confirmed_pending_score_players, hydrate_match,
    hydrate_sides_from_cache, tournaments_for_matches, viewer_rating_delta,
};
use crate::joining::caller_team_join_sides;
use crate::mapping::{
    dao_internal, match_from_records, match_player_role_from_record, match_status_str,
    match_type_tag, search_match_from_records,
};
use crate::media::{sign_match_headers, sign_search_match_headers};
use crate::models::{ConvertMatchToTournamentInput, CreateMatchInput, UpdateMatchInput};
use crate::models::{
    ErrorMessage, Match, MatchPage, MatchStatus, MatchType, SearchMatch, SortOrder,
};
use crate::pagination::{opensearch_internal, page_limit, search_cursor, search_offset};
use crate::permissions::{caller_is_participant, caller_match_authority_role};
use crate::team::TeamMatchMode;
use agon_core::scope::Scope;
use agon_services_core::dao;
use convert_to_tournament::ConvertMatchToTournamentResponse;
pub(crate) use create::{CreateMatchResponse, create_match};
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::Json;
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;
pub(crate) use update::{UpdateMatchResponse, update_match};

#[derive(ApiResponse)]
pub(crate) enum GetMatchResponse {
    #[oai(status = 200)]
    Match(Json<Match>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 404 in this file uses.
    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
pub(crate) enum ListMatchesResponse {
    #[oai(status = 200)]
    Matches(Json<MatchPage>),

    /// See `ErrorMessage`'s doc comment on why this is JSON, not the
    /// `PlainText` every other 400 in this file uses.
    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),
}

pub(crate) async fn get_match(
    dao: &dao::Dao,
    device_touch: &DeviceTouchCache,
    assets: &Assets,
    jwt_data: JwtClaims,
    match_id: String,
) -> Result<GetMatchResponse> {
    info!("Getting match {match_id}");
    // Scoped (not just require_uid): a paired device (which holds
    // `matches:read` for its picker, see docs/garmin-live-scoring.md) or an
    // OAuth client can read a match it was authorized for.
    let uid = require_uid_scoped(dao, device_touch, &jwt_data, Scope::MatchesRead).await?;
    let agg = match dao.get_match(&match_id).await.map_err(dao_internal)? {
        Some(a) => a,
        None => {
            return Ok(GetMatchResponse::NotFound(Json(ErrorMessage {
                message: "match not found".into(),
            })));
        }
    };
    let i_liked = dao
        .has_liked_match(&match_id, &uid)
        .await
        .map_err(dao_internal)?;
    let tournaments = tournaments_for_matches(dao, [&agg.match_]).await?;
    let mut m = match_from_records(&agg.match_, &agg.sides, &agg.players, i_liked, &tournaments);
    m.viewer_role =
        caller_match_authority_role(&agg.match_, &uid).map(match_player_role_from_record);
    // Only worth the extra team lookups for a non-participant on a match
    // that actually offers team self-join somewhere. Checked against the
    // roster (`caller_is_participant`), not `viewer_role`: a match's
    // owner/admin can hold authority without ever being on the roster
    // (e.g. a series occurrence's organiser never plays in the
    // template), so gating on `viewer_role.is_none()` hid this caller's
    // own eligibility to join their own match as a player.
    if !caller_is_participant(&agg.players, &uid) && agg.sides.iter().any(|s| s.team_join_enabled) {
        let eligible = caller_team_join_sides(dao, &agg, &uid).await?;
        m.viewer_team_join_side_ids = (!eligible.is_empty()).then_some(eligible);
    }
    m.viewer_rating_delta = viewer_rating_delta(dao, &agg.match_, &uid).await?;
    sign_match_headers(assets, &mut m);
    let m = hydrate_match(dao, m).await?;
    Ok(GetMatchResponse::Match(Json(m)))
}

/// The filters of a match search, as `GET /matches` and the MCP
/// `search_matches` tool take them.
#[derive(Default)]
pub(crate) struct MatchSearch {
    pub(crate) query: Option<String>,
    pub(crate) participant: Option<String>,
    pub(crate) team_ids: Vec<String>,
    pub(crate) team_match: Option<TeamMatchMode>,
    pub(crate) match_types: Vec<MatchType>,
    pub(crate) status: Option<MatchStatus>,
    pub(crate) open: Option<bool>,
    pub(crate) open_has_space: Option<bool>,
    pub(crate) kind: Option<crate::team_stats::TeamMatchKind>,
    pub(crate) tournament_id: Option<String>,
    pub(crate) from: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) to: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) sort: Option<SortOrder>,
    pub(crate) cursor: Option<String>,
    pub(crate) limit: Option<u32>,
}

/// Search matches through the OpenSearch `matches` index for `caller_uid`.
pub(crate) async fn search_matches(
    dao: &dao::Dao,
    stats: &crate::team_stats::StatsStore,
    assets: &Assets,
    caller_uid: String,
    search: MatchSearch,
) -> Result<ListMatchesResponse> {
    let MatchSearch {
        query,
        participant,
        team_ids,
        team_match,
        match_types,
        status,
        open,
        open_has_space,
        kind,
        tournament_id,
        from,
        to,
        sort,
        cursor,
        limit,
    } = search;
    info!("Searching matches");
    // Match discovery is served by the OpenSearch `matches` index, NOT
    // DynamoDB — it supports arbitrary combinations of text / participant /
    // team / sport / date-range with date sorting. This is distinct from
    // GET /feed (the caller's social feed). Powers the profile "recent
    // activity" view (participant = the profile's user), a team profile's
    // matches tab (one team_id), team-vs-team / head-to-head lookups (two+
    // team_ids with team_match=all), and general match search.
    if let (Some(from), Some(to)) = (from, to)
        && from > to
    {
        return Ok(ListMatchesResponse::ValidationError(Json(ErrorMessage {
            message: "`from` must be before `to`".to_string(),
        })));
    }

    let offset = match search_offset(cursor.as_deref()) {
        Ok(o) => o,
        Err(()) => {
            return Ok(ListMatchesResponse::ValidationError(Json(ErrorMessage {
                message: "Invalid cursor".to_string(),
            })));
        }
    };

    let os = crate::team_stats::store(stats);
    let from = from.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let to = to.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let sports: Vec<&str> = match_types.iter().map(match_type_tag).collect();
    let team_id_refs: Vec<&str> = team_ids.iter().map(String::as_str).collect();
    let status_tag = status.as_ref().map(match_status_str);
    let own_history = participant.as_deref() == Some(caller_uid.as_str());
    let filters = agon_services_core::opensearch::matches::MatchFilters {
        include_lineup: own_history,
        q: query.as_deref(),
        sports: &sports,
        status: status_tag,
        from: from.as_deref(),
        to: to.as_deref(),
        participant: participant.as_deref(),
        team_ids: &team_id_refs,
        all_teams: matches!(team_match, Some(TeamMatchMode::All)),
        kind: kind.map(crate::team_stats::kind_tag),
        tournament_id: tournament_id.as_deref(),
        open,
        open_has_space: open_has_space == Some(true),
        ascending: matches!(sort, Some(SortOrder::Asc)),
    };
    // `participant` doubles as the outcome subject: the same id scoping
    // the filter is who each hit's won/lost/draw is resolved for.
    let (hits, total) = agon_services_core::opensearch::matches::search_matches(
        os,
        filters,
        offset,
        page_limit(limit),
    )
    .await
    .map_err(opensearch_internal)?;
    let consumed = offset.saturating_add(hits.len() as u32);
    let next_offset = ((consumed as u64) < total).then_some(consumed);
    let match_ids: Vec<String> = hits.iter().map(|h| h.row.match_id.clone()).collect();

    // Hydrate each match's meta + sides (never players — search results
    // don't render the full roster, see `SearchMatch`) and this caller's
    // like state, in two round-trips total instead of a `get_match` +
    // `has_liked_match` per hit.
    let (summaries, liked) = tokio::try_join!(
        dao.batch_get_match_summaries(&match_ids),
        dao.batch_has_liked_matches(&match_ids, &caller_uid),
    )
    .map_err(dao_internal)?;

    // Side `roster_preview` entries' live name/avatar, and team meta for
    // the side-name/side-logo fallback chain (same two batch reads the
    // feed makes; no per-viewer `known_participants` here, so no user-id
    // union from that source).
    let mut user_ids: Vec<String> = Vec::new();
    for summary in summaries.values() {
        for side in &summary.sides {
            user_ids.extend(side.roster_preview.iter().filter_map(|p| p.user_id.clone()));
        }
    }
    let team_ids: Vec<String> = summaries
        .values()
        .flat_map(|s| s.sides.iter().filter_map(|s| s.team_id.clone()))
        .collect();
    let (users, team_metas) = tokio::try_join!(
        async { dao.batch_get_users(&user_ids).await.map_err(dao_internal) },
        async { batch_team_metas(dao, &team_ids).await },
    )?;
    let tournaments = tournaments_for_matches(dao, summaries.values().map(|s| &s.match_)).await?;

    let mut items: Vec<SearchMatch> = Vec::with_capacity(hits.len());
    for hit in &hits {
        if let Some(summary) = summaries.get(&hit.row.match_id) {
            let i_liked = liked.contains(&hit.row.match_id);
            let mut m = search_match_from_records(
                &summary.match_,
                &summary.sides,
                &users,
                hit.outcome,
                i_liked,
                &tournaments,
            );
            if own_history && m.confirmed_score.is_some() {
                m.viewer_lineup = hit.lineup.as_ref().map(|side| crate::models::ViewerLineup {
                    side_id: side.side_id.clone(),
                    teammate_user_ids: side
                        .player_ids
                        .iter()
                        .filter(|id| *id != &caller_uid)
                        .cloned()
                        .collect(),
                });
            }
            hydrate_sides_from_cache(&mut m.sides, &team_metas);
            sign_search_match_headers(assets, &mut m);
            items.push(m);
        }
    }

    // `confirmed_score`/`pending_score`'s scorer/batter names — same
    // batched-across-the-page treatment as everything else here, not a
    // per-match live-score fetch (see
    // `hydrate_confirmed_pending_score_players`'s doc comment).
    let mut score_refs: Vec<_> = items
        .iter_mut()
        .map(|m| (m.id.as_str(), &mut m.confirmed_score, &mut m.pending_score))
        .collect();
    hydrate_confirmed_pending_score_players(dao, &mut score_refs).await?;

    Ok(ListMatchesResponse::Matches(Json(MatchPage {
        items,
        next_cursor: search_cursor(next_offset),
    })))
}

pub(super) struct MatchesApi;

#[OpenApi]
impl MatchesApi {
    #[oai(path = "/matches", method = "get")]
    async fn list_matches(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        Data(stats): Data<&crate::team_stats::StatsStore>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        /// Free-text query over match name / participants.
        #[oai(name = "q")]
        Query(query): Query<Option<String>>,
        /// Only matches this user played in (member id or user id).
        Query(participant): Query<Option<String>>,
        /// Only matches these teams were involved in (a side's `team_id`).
        /// One id powers a team profile's matches tab, the same way
        /// `participant` powers a user profile's; two or more, combined via
        /// `team_match`, power team-vs-team lookups (e.g. head-to-head).
        // `Vec<T>` query params are `required` by default in the generated
        // schema even though an absent one just parses as empty — `default`
        // marks it optional there too (falling back to `Vec::default()`,
        // the same empty-vec behavior), so existing callers that don't pass
        // `team_id` at all (e.g. a plain `participant` search) still
        // typecheck against the generated client.
        #[oai(name = "team_id", default)]
        Query(team_ids): Query<Vec<String>>,
        /// How multiple `team_id` values combine: `any` (default) matches a
        /// game involving at least one of them, `all` matches a game
        /// involving every one of them (head-to-head between exactly two
        /// teams is the `all` case). Ignored with fewer than two `team_id`s.
        Query(team_match): Query<Option<TeamMatchMode>>,
        /// Only matches of these sports (any one of them matches — same
        /// `Vec` + `default` shape as `team_id` above, for the same reason:
        /// a plain single-sport caller still passes one value).
        #[oai(name = "match_type", default)]
        Query(match_types): Query<Vec<MatchType>>,
        /// Only matches in this lifecycle state (e.g. `scheduled`) — powers the
        /// "all scheduled matches" browse view.
        Query(status): Query<Option<MatchStatus>>,
        /// Only matches with an open-join policy set — the Discover "open to
        /// ringers" filter.
        Query(open): Query<Option<bool>>,
        /// Only matches that are `open` and currently have room for another
        /// individual arrival — see `agon_services_core::dao::open_join::
        /// open_has_space`'s doc comment on what this approximates. Ignored
        /// (not applied) unless `open` is also `true`.
        Query(open_has_space): Query<Option<bool>>,
        /// Only matches of this kind (a team's friendlies, league fixtures,
        /// squad games, ...).
        Query(kind): Query<Option<crate::team_stats::TeamMatchKind>>,
        /// Only matches in this tournament (a league season or a cup).
        Query(tournament_id): Query<Option<String>>,
        /// Only matches at or after this time (inclusive).
        Query(from): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Only matches at or before this time (inclusive).
        Query(to): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Sort order on `starts_at`: `desc` (default, newest first — the
        /// existing behavior) or `asc` (soonest first, for browsing upcoming
        /// matches).
        Query(sort): Query<Option<SortOrder>>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListMatchesResponse> {
        // Scoped (not just require_uid) so a paired device can list matches
        // to pick which one to score — see docs/garmin-live-scoring.md.
        let caller_uid =
            require_uid_scoped(dao, device_touch, &jwt_data, Scope::LiveScoring).await?;
        search_matches(
            dao,
            stats,
            assets,
            caller_uid,
            MatchSearch {
                query,
                participant,
                team_ids,
                team_match,
                match_types,
                status,
                open,
                open_has_space,
                kind,
                tournament_id,
                from,
                to,
                sort,
                cursor,
                limit,
            },
        )
        .await
    }

    #[oai(path = "/matches/:match_id", method = "get")]
    async fn get_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<GetMatchResponse> {
        get_match(dao, device_touch, assets, jwt_data, match_id).await
    }

    #[oai(path = "/matches", method = "post")]
    async fn create_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateMatchInput>,
    ) -> Result<CreateMatchResponse> {
        create::create_match(dao, device_touch, assets, jwt_data, input.0).await
    }

    /// Ends a match that's in progress as one round of a rotating
    /// tournament and opens the next round with the new sides. The first
    /// conversion creates the tournament (named after the match, with the match's
    /// owner and admins as its organisers) and makes this match its first
    /// round; converting a match that's already a round of a rotating
    /// tournament adds another round to it. The new round copies this
    /// match's details, sides and joined players, and starts out in
    /// progress. Players who are still only invited stay on this match.
    ///
    /// Owner or admin only. Rejects a match that isn't in progress, or one
    /// that belongs to a league or knockout tournament.
    #[oai(path = "/matches/:match_id/convert-to-tournament", method = "post")]
    async fn convert_match_to_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<ConvertMatchToTournamentInput>,
    ) -> Result<ConvertMatchToTournamentResponse> {
        convert_to_tournament::convert_match_to_tournament(dao, assets, jwt_data, match_id, input.0)
            .await
    }

    /// Turns a match that hasn't started into an open rotating tournament
    /// with no rounds. Everyone who has joined the match (guests included)
    /// becomes an entry in the tournament's pool. The match is cancelled.
    /// Players who are only invited are not carried over.
    ///
    /// Owner or admin only. Rejects a match that has started, one in a
    /// series, or one already in a tournament.
    #[oai(
        path = "/matches/:match_id/convert-to-open-tournament",
        method = "post"
    )]
    async fn convert_scheduled_match_to_tournament(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<convert_to_tournament::ConvertScheduledMatchResponse> {
        convert_to_tournament::convert_scheduled_match_to_tournament(dao, jwt_data, match_id).await
    }

    #[oai(path = "/matches/:match_id", method = "patch")]
    async fn update_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<UpdateMatchInput>,
    ) -> Result<UpdateMatchResponse> {
        update::update_match(dao, assets, device_touch, jwt_data, match_id, input.0).await
    }

    /// Finish a match: the same as `PATCH /matches/:match_id` with `status:
    /// completed`, for clients that can't send a PATCH (the Garmin watch
    /// app). A paired device may call this and nothing else on the match.
    /// For a live-scored match the score is derived from its live events.
    #[oai(path = "/matches/:match_id/finish", method = "post")]
    async fn finish_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<UpdateMatchResponse> {
        use poem_openapi::types::ParseFromJSON;
        let input =
            UpdateMatchInput::parse_from_json(Some(serde_json::json!({ "status": "completed" })))
                .map_err(|e| {
                poem::Error::from_string(
                    e.into_message(),
                    poem::http::StatusCode::INTERNAL_SERVER_ERROR,
                )
            })?;
        update::update_match(dao, assets, device_touch, jwt_data, match_id, input).await
    }
}
