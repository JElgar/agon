use crate::access::{AuthSchema, require_uid};
use crate::api::tournaments::tournament_standings;
use crate::assets::Assets;
use crate::hydrate::hydrate_side_team;
use crate::hydrate::{
    batch_team_metas, hydrate_confirmed_pending_score_players, hydrate_sides_from_cache,
    tournaments_for_matches,
};
use crate::mapping::{
    dao_internal, feed_match_from_records, match_status_str, match_type_tag,
    tournament_from_record, tournament_match_summary_from_record, user_profile_from_record,
};
use crate::media::sign_feed_match_headers;
use crate::models::{
    FeedItem, FeedMatch, FeedPage, FeedStandingsRow, FeedTournament, MatchStatus, MatchType,
    TournamentStandingsRow,
};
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
    #[oai(path = "/feed", method = "get")]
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
        // The page's entries in feed order, so tournament tiles and matches
        // interleave as stored.
        let mut order: Vec<FeedEntryRef> = Vec::with_capacity(page.items.len());
        let mut tournament_entries: Vec<String> = Vec::new();
        for entry in &page.items {
            // Apply the optional date range on the entry's start time (cheap;
            // avoids hydrating matches outside the window).
            if !within_range(&entry.starts_at, from, to) {
                continue;
            }
            if entry.ref_type == dao::feed::REF_TOURNAMENT {
                tournament_entries.push(entry.ref_id.clone());
                order.push(FeedEntryRef::Tournament(entry.ref_id.clone()));
                continue;
            }
            if entry.ref_type != dao::feed::REF_MATCH {
                continue;
            }
            order.push(FeedEntryRef::Match(entry.ref_id.clone()));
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

        // Tournaments whose tile this viewer has: the matches that fold into
        // it get no tile of their own. Without the tile (a tournament not
        // written since tiles existed) they keep theirs. A `status` filter asks for the matches themselves.
        let mut tiled = std::collections::HashSet::new();
        if status.is_none() {
            for t in tournaments.values().filter(|t| t.status != "cancelled") {
                if dao
                    .has_tournament_feed_item(&uid, &t.id, t.feed_starts_at())
                    .await
                    .map_err(dao_internal)?
                {
                    tiled.insert(t.id.clone());
                }
            }
        }

        let mut built: Vec<FeedMatch> = Vec::with_capacity(eligible.len());
        for entry in &eligible {
            if let Some(summary) = summaries.get(&entry.match_id) {
                // A cancelled match never belongs in the feed, regardless of
                // the `status` filter above — there's nothing to show once
                // the match has been called off.
                if summary.match_.status == "cancelled" {
                    continue;
                }
                if summary
                    .match_
                    .tournament_id
                    .as_ref()
                    .is_some_and(|id| tiled.contains(id))
                    && let Some(t) = summary
                        .match_
                        .tournament_id
                        .as_ref()
                        .and_then(|id| tournaments.get(id))
                    && t.folds_match_into_feed(&summary.match_.starts_at)
                {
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

        let mut tiles =
            build_tournament_tiles(dao, &tournament_entries, status, match_type).await?;
        let mut built: std::collections::HashMap<String, FeedMatch> =
            built.into_iter().map(|m| (m.id.clone(), m)).collect();
        let items = order
            .into_iter()
            .filter_map(|r| match r {
                FeedEntryRef::Match(id) => built.remove(&id).map(FeedItem::Match),
                FeedEntryRef::Tournament(id) => tiles.remove(&id).map(FeedItem::Tournament),
            })
            .collect();

        Ok(GetFeedResponse::Feed(Json(FeedPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }
}

/// One feed entry's place in the page, in stored order.
enum FeedEntryRef {
    Match(String),
    Tournament(String),
}

/// Build the tournament tiles for a page of feed entries. A tournament that
/// no longer exists or was cancelled has no tile. The `status` and
/// `match_type` filters apply to the tournament itself: `scheduled` matches
/// an open tournament, `in_progress` a running one, `completed` a finished one.
async fn build_tournament_tiles(
    dao: &dao::Dao,
    ids: &[String],
    status: Option<MatchStatus>,
    match_type: Option<MatchType>,
) -> Result<std::collections::HashMap<String, FeedTournament>> {
    let mut tiles = std::collections::HashMap::new();
    if ids.is_empty() {
        return Ok(tiles);
    }
    let tournaments = dao.batch_get_tournaments(ids).await.map_err(dao_internal)?;
    for (id, tournament) in tournaments {
        if tournament.status == "cancelled" {
            continue;
        }
        if let Some(mt) = &match_type
            && tournament.match_type != match_type_tag(mt)
        {
            continue;
        }
        if let Some(s) = &status {
            let tile_status = match tournament.status.as_str() {
                "open" => "scheduled",
                other => other,
            };
            if tile_status != match_status_str(s) {
                continue;
            }
        }
        let page = dao
            .list_tournament_matches(&id, None, TILE_MATCH_LIMIT)
            .await
            .map_err(dao_internal)?;
        let team_ids: Vec<String> = page
            .items
            .iter()
            .flat_map(|m| m.sides.values().filter_map(|s| s.team_id.clone()))
            .collect();
        let team_metas = batch_team_metas(dao, &team_ids).await?;
        let mut tile = tournament_tile(&tournament, &page.items);
        for m in tile.matches.iter_mut().chain(tile.upcoming.iter_mut()) {
            for side in &mut m.sides {
                hydrate_side_team(side, &team_metas);
            }
        }
        if tournament.status == "completed"
            && tournament.format != dao::records::TournamentFormatRecord::Knockout
        {
            let rows = tournament_standings(dao, &tournament).await?;
            tile.standings_count = rows.len() as u32;
            tile.standings = feed_standings(dao, &tournament, rows).await?;
        }
        tiles.insert(id, tile);
    }
    Ok(tiles)
}

/// How many of a tournament's matches one tile reads.
const TILE_MATCH_LIMIT: u32 = 200;

/// The most fixtures listed under "later" on a tile.
const TILE_UPCOMING_LIMIT: usize = 3;

/// The top of a table, with each row's team or player named.
async fn feed_standings(
    dao: &dao::Dao,
    tournament: &dao::records::TournamentRecord,
    mut rows: Vec<TournamentStandingsRow>,
) -> Result<Vec<FeedStandingsRow>> {
    rows.truncate(TILE_STANDINGS_LIMIT);
    let ids: Vec<String> = rows.iter().map(|r| r.entrant_id.clone()).collect();
    // A rotating tournament's rows are players; a league's are teams.
    let names: std::collections::HashMap<String, String> =
        if tournament.format == dao::records::TournamentFormatRecord::Rotating {
            dao.batch_get_users(&ids)
                .await
                .map_err(dao_internal)?
                .into_iter()
                .map(|(id, u)| (id, user_profile_from_record(&u, false).name))
                .collect()
        } else {
            batch_team_metas(dao, &ids)
                .await?
                .into_iter()
                .map(|(id, t)| (id, t.name))
                .collect()
        };
    Ok(rows
        .into_iter()
        .map(|r| FeedStandingsRow {
            name: r
                .display_name
                .or_else(|| names.get(&r.entrant_id).cloned())
                .unwrap_or_else(|| "Unknown".into()),
            entrant_id: r.entrant_id,
            played: r.played,
            won: r.won,
            drawn: r.drawn,
            lost: r.lost,
            points: r.points,
        })
        .collect())
}

/// The most table rows listed on a tile.
const TILE_STANDINGS_LIMIT: usize = 4;

/// Pick what a tournament's tile shows from its matches: the round being
/// played, and for a knockout the round after it. A completed knockout shows
/// every match.
fn tournament_tile(
    tournament: &dao::records::TournamentRecord,
    matches: &[dao::records::MatchRecord],
) -> FeedTournament {
    use dao::records::TournamentFormatRecord;
    let round_of = |m: &dao::records::MatchRecord| m.tournament_round.map_or(0, |r| r.round);
    let mut rounds: Vec<u32> = matches.iter().map(round_of).collect();
    rounds.sort_unstable();
    rounds.dedup();
    let unfinished =
        |m: &&dao::records::MatchRecord| m.status != "completed" && m.status != "cancelled";
    let current = match tournament.format {
        TournamentFormatRecord::Rotating => rounds.last().copied(),
        _ => matches
            .iter()
            .filter(unfinished)
            .map(round_of)
            .min()
            .or_else(|| rounds.last().copied()),
    };
    let in_round = |round: u32| {
        let mut ms: Vec<&dao::records::MatchRecord> =
            matches.iter().filter(|m| round_of(m) == round).collect();
        ms.sort_by(|a, b| {
            a.starts_at.cmp(&b.starts_at).then_with(|| {
                let slot = |m: &dao::records::MatchRecord| m.tournament_round.map_or(0, |r| r.slot);
                slot(a).cmp(&slot(b)).then_with(|| a.id.cmp(&b.id))
            })
        });
        ms.into_iter()
            .map(tournament_match_summary_from_record)
            .collect::<Vec<_>>()
    };
    let current_matches = if tournament.status == "completed"
        && tournament.format == TournamentFormatRecord::Knockout
    {
        rounds.iter().flat_map(|r| in_round(*r)).collect()
    } else {
        current.map(in_round).unwrap_or_default()
    };
    let upcoming = match (tournament.format, current) {
        (TournamentFormatRecord::Knockout, Some(round)) => rounds
            .iter()
            .find(|r| **r > round)
            .map(|r| {
                let mut next = in_round(*r);
                next.truncate(TILE_UPCOMING_LIMIT);
                next
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    FeedTournament {
        id: tournament.id.clone(),
        tournament: tournament_from_record(tournament),
        matches: current_matches,
        upcoming,
        current_round: current,
        round_count: rounds.len() as u32,
        total_matches: matches.len() as u32,
        completed_matches: matches.iter().filter(|m| m.status == "completed").count() as u32,
        standings: Vec::new(),
        standings_count: 0,
    }
}
