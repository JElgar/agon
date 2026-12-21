use crate::access::{AuthSchema, require_uid};
use crate::assets::Assets;
use crate::hydrate::{
    batch_team_metas, hydrate_confirmed_pending_score_players, hydrate_sides_from_cache,
    tournaments_for_matches,
};
use crate::mapping::{
    dao_internal, feed_match_from_records, match_status_str, match_type_tag,
    user_profile_from_record,
};
use crate::media::sign_feed_match_headers;
use crate::models::{FeedItem, FeedMatch, FeedPage, MatchStatus, MatchType};
use crate::pagination::{feed_page_limit, within_range};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Query;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

#[derive(ApiResponse)]
enum GetFeedResponse {
    #[oai(status = 200)]
    Feed(Json<FeedPage>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

pub(super) struct FeedApi;

#[OpenApi]
impl FeedApi {
    #[oai(path = "/feed", method = "get", operation_id = "get_user_feed")]
    async fn get_user_feed(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        /// Opaque cursor from the previous page's `next_cursor`. Omit for the first page.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 20 —
        /// tighter than other list endpoints, see `FEED_MAX_PAGE_LIMIT`).
        Query(limit): Query<Option<u32>>,
        /// Only include items at or after this time (inclusive).
        Query(from): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Only include items at or before this time (inclusive).
        Query(to): Query<Option<chrono::DateTime<chrono::Utc>>>,
        /// Only include matches in this lifecycle state — e.g. `scheduled`,
        /// for "browse the scheduled matches my feed would show". Unlike
        /// `GET /matches`'s `status`/`match_type` (search-index filters over
        /// every match in the app), this filters the caller's own fan-out
        /// feed page in memory post-hydration — the feed has no search index
        /// of its own, but pages are small (`FEED_MAX_PAGE_LIMIT`) so this
        /// stays cheap. A page can come back with fewer than `limit` items
        /// (or none) when most of it doesn't match; page again with
        /// `next_cursor` as usual, same as the date-range filter above.
        Query(status): Query<Option<MatchStatus>>,
        /// Only include matches of this sport. See `status`'s doc comment.
        Query(match_type): Query<Option<MatchType>>,
    ) -> Result<GetFeedResponse> {
        info!("Getting caller's social feed");
        let uid = require_uid(dao, &jwt_data).await?;

        // The feed is always the authenticated caller's own social feed (matches
        // from people/teams they follow). Free-text search / arbitrary-user
        // discovery is still `GET /matches` (search-index-backed) — `status`/
        // `match_type` here only narrow the feed's own audience-scoped items,
        // for "the scheduled matches my feed would show" (not "every scheduled
        // match in the app", which `GET /matches` without `participant` gives).

        let limit = feed_page_limit(limit);

        // Reject an inverted date range early.
        if let (Some(from), Some(to)) = (from, to)
            && from > to
        {
            return Ok(GetFeedResponse::ValidationError(PlainText(
                "`from` must be before `to`".to_string(),
            )));
        }

        // Read the caller's fan-out feed partition (UFEED#<caller>), newest
        // first. The cursor is the DAO's opaque LastEvaluatedKey (400 if
        // malformed). Feed entries are thin pointers, so hydrate each referenced
        // match from DynamoDB — entries never carry stale copies.
        let page = match dao.list_feed(&uid, cursor.as_deref(), limit).await {
            Ok(p) => p,
            Err(dao::DaoError::Malformed(_)) => {
                return Ok(GetFeedResponse::ValidationError(PlainText(
                    "Invalid cursor".to_string(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        };

        // (match_id, known_player_ids) for entries that pass the date filter —
        // `known_player_ids`/`viewer_side_id` are already on the feed entry
        // (denormalized at fan-out time), never fetched here.
        struct EligibleEntry {
            match_id: String,
            known_player_ids: Vec<String>,
            known_player_count: u32,
            viewer_side_id: Option<String>,
            viewer_is_going: bool,
            viewer_invitation_pending: bool,
            viewer_can_join_side_ids: Vec<String>,
        }
        let mut eligible: Vec<EligibleEntry> = Vec::with_capacity(page.items.len());
        for entry in &page.items {
            // Apply the optional date range on the entry's start time (cheap;
            // avoids hydrating matches outside the window).
            if !within_range(&entry.starts_at, from, to) {
                continue;
            }
            // Currently every feed entry references a match.
            if entry.ref_type != "match" {
                continue;
            }
            eligible.push(EligibleEntry {
                match_id: entry.ref_id.clone(),
                known_player_ids: entry.known_player_ids.clone(),
                known_player_count: entry.known_player_count,
                viewer_side_id: entry.viewer_side_id.clone(),
                viewer_is_going: entry.viewer_is_going,
                viewer_invitation_pending: entry.viewer_invitation_pending,
                viewer_can_join_side_ids: entry.viewer_can_join_side_ids.clone(),
            });
        }
        let match_ids: Vec<String> = eligible.iter().map(|e| e.match_id.clone()).collect();

        // Hydrate every referenced match's meta + sides (never players — the
        // feed doesn't render the full roster, see `FeedMatch`) and this
        // viewer's likes, in two round-trips total, run concurrently. Neither
        // call's DB request count grows with page size.
        let (summaries, liked) = tokio::try_join!(
            dao.batch_get_match_summaries(&match_ids),
            dao.batch_has_liked_matches(&match_ids, &uid),
        )
        .map_err(dao_internal)?;

        // One more round-trip: every user this page needs to hydrate by name/
        // avatar — the union of each entry's `known_participants` and each
        // match's small per-side `roster_preview`s (both id-only; see
        // `MatchSideRecord::roster_preview`'s doc comment on why a live name/
        // avatar beats a possibly-stale cached one). `batch_get_users` chunks
        // internally if the union happens to exceed one `BatchGetItem`, but
        // page size is capped specifically so it normally won't need to.
        let mut user_ids: Vec<String> = Vec::new();
        for entry in &eligible {
            user_ids.extend(entry.known_player_ids.iter().cloned());
        }
        for summary in summaries.values() {
            for side in &summary.sides {
                user_ids.extend(side.roster_preview.iter().filter_map(|p| p.user_id.clone()));
            }
        }
        let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

        // Side names/logos need the same team-meta fallback `Match` gets (via
        // `hydrate_matches`) — without it a team-linked side with no custom
        // name would render blank. `roster_preview` already covers the
        // players'-names case, so only team meta needs a batch fetch.
        let team_ids: Vec<String> = summaries
            .values()
            .flat_map(|s| s.sides.iter().filter_map(|s| s.team_id.clone()))
            .collect();
        let team_metas = batch_team_metas(dao, &team_ids).await?;
        let tournaments =
            tournaments_for_matches(dao, summaries.values().map(|s| &s.match_)).await?;

        let mut built: Vec<FeedMatch> = Vec::with_capacity(eligible.len());
        for entry in &eligible {
            if let Some(summary) = summaries.get(&entry.match_id) {
                // A cancelled match never belongs in the feed, regardless of
                // the `status` filter above — there's nothing to show once
                // the match has been called off.
                if summary.match_.status == "cancelled" {
                    continue;
                }
                if let Some(s) = &status
                    && summary.match_.status != match_status_str(s)
                {
                    continue;
                }
                if let Some(mt) = &match_type
                    && summary.match_.match_type != match_type_tag(mt)
                {
                    continue;
                }
                let i_liked = liked.contains(&entry.match_id);
                let known_participants = entry
                    .known_player_ids
                    .iter()
                    .filter_map(|uid| users.get(uid))
                    .map(|record| user_profile_from_record(record, true))
                    .collect();
                let mut m = feed_match_from_records(
                    &summary.match_,
                    &summary.sides,
                    &users,
                    known_participants,
                    entry.known_player_count,
                    entry.viewer_side_id.clone(),
                    entry.viewer_is_going,
                    entry.viewer_invitation_pending,
                    entry.viewer_can_join_side_ids.clone(),
                    i_liked,
                    &tournaments,
                );
                hydrate_sides_from_cache(&mut m.sides, &team_metas);
                sign_feed_match_headers(assets, &mut m);
                built.push(m);
            }
        }

        // `confirmed_score`/`pending_score`'s scorer/batter names — same
        // batched-across-the-page treatment as everything else here, not a
        // per-match live-score fetch (see
        // `hydrate_confirmed_pending_score_players`'s doc comment).
        let mut score_refs: Vec<_> = built
            .iter_mut()
            .map(|m| (m.id.as_str(), &mut m.confirmed_score, &mut m.pending_score))
            .collect();
        hydrate_confirmed_pending_score_players(dao, &mut score_refs).await?;

        let items = built.into_iter().map(FeedItem::Match).collect();

        Ok(GetFeedResponse::Feed(Json(FeedPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }
}
