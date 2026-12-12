//! Resolve profile, roster, score and tournament data for API responses.

use crate::mapping::{
    comment_from_record, dao_internal, rating_ladder, roster_preview_player, score_player_ids,
    set_score_players, user_profile_from_record,
};
use crate::membership::Member;
use crate::models::{
    Comment, ConfirmedScore, Match, MatchPlayer, MatchSide, PendingScore, Photo,
    RosterPreviewPlayer, Score, UserProfile,
};
use crate::team::TeamMember;
use agon_services_core::dao;
use poem::Result;
use std::collections::HashMap;

/// Resolve live name/avatar for every player id referenced anywhere in a
/// cricket or football score (`CricketScore.players`/
/// `FootballScore.players`) — striker/non-striker/bowler, batting/
/// bowling cards, goal scorers/assists, cards, substitutions, and so on
/// (see [`score_player_ids`]). One targeted `BatchGetItem` for exactly
/// those ids (`Dao::batch_get_match_players`) — not the full roster
/// `Query` `Match.players` needs — plus `batch_get_users` for whichever
/// are linked accounts, same "live name/avatar over stored" rule
/// `feed_roster_preview` uses. No-op for `Score::Simple`/`Score::Sets`
/// (neither references players by id) or once a score references no
/// players at all.
pub(crate) async fn hydrate_score_players(
    dao: &dao::Dao,
    match_id: &str,
    score: &mut Score,
) -> Result<()> {
    let player_ids = score_player_ids(score);
    if player_ids.is_empty() {
        return Ok(());
    }

    let match_players = dao
        .batch_get_match_players(match_id, &player_ids)
        .await
        .map_err(dao_internal)?;
    let user_ids: Vec<String> = match_players
        .values()
        .filter_map(|p| p.user_id.clone())
        .collect();
    let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

    let resolved: HashMap<String, RosterPreviewPlayer> = match_players
        .iter()
        .map(|(id, p)| {
            (
                id.clone(),
                roster_preview_player(p.user_id.as_deref(), p.display_name.as_deref(), &users),
            )
        })
        .collect();
    set_score_players(score, resolved);
    Ok(())
}

/// Resolve `players` on every match's `confirmed_score`/`pending_score`
/// across a whole feed/search page in one shot — the completed/disputed-
/// result counterpart to [`hydrate_score_players`] (which handles
/// a single match's *live* score, `GET /matches/:id/score`). Doing this
/// per match here would reintroduce the exact per-page-size cost this
/// whole endpoint was rewritten to avoid (see `batch_get_match_summaries`'s
/// doc comment), so instead every match's referenced player ids
/// (`score_player_ids`, paired with that match's own id) go into one
/// cross-match `BatchGetItem` (`Dao::batch_get_players_across_matches`)
/// regardless of how many distinct matches are on the page.
pub(crate) async fn hydrate_confirmed_pending_score_players(
    dao: &dao::Dao,
    matches: &mut [(&str, &mut Option<ConfirmedScore>, &mut Option<PendingScore>)],
) -> Result<()> {
    let mut keys: Vec<(String, String)> = Vec::new();
    for (match_id, confirmed, pending) in matches.iter() {
        if let Some(cs) = confirmed {
            keys.extend(
                score_player_ids(&cs.score)
                    .into_iter()
                    .map(|pid| (match_id.to_string(), pid)),
            );
        }
        if let Some(ps) = pending {
            keys.extend(
                score_player_ids(&ps.score)
                    .into_iter()
                    .map(|pid| (match_id.to_string(), pid)),
            );
        }
    }
    if keys.is_empty() {
        return Ok(());
    }

    let match_players = dao
        .batch_get_players_across_matches(&keys)
        .await
        .map_err(dao_internal)?;
    let user_ids: Vec<String> = match_players
        .values()
        .filter_map(|p| p.user_id.clone())
        .collect();
    let users = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

    for (match_id, confirmed, pending) in matches.iter_mut() {
        if let Some(cs) = confirmed {
            resolve_score_players_for_match(&mut cs.score, match_id, &match_players, &users);
        }
        if let Some(ps) = pending {
            resolve_score_players_for_match(&mut ps.score, match_id, &match_players, &users);
        }
    }
    Ok(())
}

/// Hydrate a list of user ids into `UserProfile`s via two batched
/// exact-key reads across the whole page: the profile items, and — for a
/// signed-in viewer — which of them the viewer follows. Missing users are
/// skipped. `is_followed_by_me` is left false when there's no viewer (a
/// follow-list view rarely needs it per-row); compute it if a screen
/// requires it.
pub(crate) async fn hydrate_user_profiles(
    dao: &dao::Dao,
    ids: &[String],
    viewer_uid: Option<&str>,
) -> Result<Vec<UserProfile>> {
    let records = dao.batch_get_users(ids).await.map_err(dao_internal)?;
    let followed = match viewer_uid {
        Some(viewer) => dao
            .batch_is_following_users(viewer, ids)
            .await
            .map_err(dao_internal)?,
        None => std::collections::HashSet::new(),
    };

    // Preserve the caller's ordering; skip ids with no profile (matches the
    // old per-id `get_user` returning `None`).
    let mut profiles = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(record) = records.get(id) {
            profiles.push(user_profile_from_record(record, followed.contains(id)));
        }
    }
    Ok(profiles)
}

/// Hydrate a single match — see `hydrate_matches`, which does the actual
/// work; this just wraps/unwraps the one-match case.
pub(crate) async fn hydrate_match(dao: &dao::Dao, m: Match) -> Result<Match> {
    Ok(hydrate_matches(dao, vec![m]).await?.remove(0))
}

/// Hydrate every match in `matches` for one response: fill in each `User`
/// player's `name`/`avatar_url` from their account, and each side's
/// roster preview and team name/logo (see `hydrate_sides`). Resolved
/// per-request rather than stored, so none of it can go stale. Player and
/// team lookups are each batched exactly once across every match passed
/// in, however many that is — a feed/list page hands over the whole page
/// at once rather than calling this per match.
async fn hydrate_matches(dao: &dao::Dao, mut matches: Vec<Match>) -> Result<Vec<Match>> {
    let user_ids: Vec<String> = matches.iter().flat_map(player_user_ids).collect();
    let user_records = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;

    let team_ids: Vec<String> = matches
        .iter()
        .flat_map(|m| m.sides.iter().filter_map(|s| s.team_id.clone()))
        .collect();
    let team_metas = batch_team_metas(dao, &team_ids).await?;

    for m in &mut matches {
        apply_player_profiles(m, &user_records);
        hydrate_sides(m, &team_metas);
    }
    Ok(matches)
}

/// Every `User` match player's account id (external players carry their
/// name inline already, so aren't included).
fn player_user_ids(m: &Match) -> Vec<String> {
    m.players
        .iter()
        .filter_map(|p| match &p.member {
            Member::User(u) => Some(u.user_id.clone()),
            Member::External(_) => None,
        })
        .collect()
}

/// Fill in each `User` team member's `name`/`avatar_url` from their
/// account — the team-side counterpart of `hydrate_matches`/
/// `apply_player_profiles`. `team_member_from_record` (a pure DAO->API
/// mapping, no DB access) can't do this itself, so `list_team_members`
/// routes its page through here first.
pub(crate) async fn hydrate_team_members(
    dao: &dao::Dao,
    mut members: Vec<TeamMember>,
) -> Result<Vec<TeamMember>> {
    let user_ids: Vec<String> = members
        .iter()
        .filter_map(|m| match &m.member {
            Member::User(u) => Some(u.user_id.clone()),
            Member::External(_) => None,
        })
        .collect();
    let records = dao.batch_get_users(&user_ids).await.map_err(dao_internal)?;
    for member in &mut members {
        if let Member::User(u) = &mut member.member
            && let Some(record) = records.get(&u.user_id)
        {
            u.name = record.name.clone();
            u.avatar_url = record.profile_image_url.clone();
        }
    }
    Ok(members)
}

/// Fill in each `User` match player's `name`/`avatar_url` from `records`
/// (keyed by user id, as returned by `batch_get_users`). Pure/sync.
fn apply_player_profiles(
    m: &mut Match,
    records: &std::collections::HashMap<String, dao::records::UserRecord>,
) {
    for player in &mut m.players {
        if let Member::User(u) = &mut player.member
            && let Some(record) = records.get(&u.user_id)
        {
            u.name = record.name.clone();
            u.avatar_url = record.profile_image_url.clone();
        }
    }
}

/// Batch-fetch team meta (name + logo) for the given ids (deduped,
/// missing ids simply absent from the result), keyed by team id — the
/// side-name *and* side-logo fallback chains both read off this one
/// batch.
pub(crate) async fn batch_team_metas(
    dao: &dao::Dao,
    team_ids: &[String],
) -> Result<std::collections::HashMap<String, dao::records::TeamRecord>> {
    if team_ids.is_empty() {
        return Ok(Default::default());
    }
    dao.batch_get_team_metas(team_ids)
        .await
        .map_err(dao_internal)
}

/// Fill in one match's per-side facts that aren't stored on the side
/// itself: `player_count` and `roster_preview` from the live roster, and
/// `team_name`/`team_logo` from `team_metas` (already resolved by the
/// caller). Pure/sync — no DAO calls — so it's cheap to run per match
/// after a shared batch team-meta lookup (see `hydrate_matches`).
///
/// `name` is left as the creator's custom name (blank becomes `None`):
/// clients work out the display name from it, `team_name` and
/// `roster_preview` (see `MatchSide::name`).
fn hydrate_sides(
    m: &mut Match,
    team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
) {
    for side in m.sides.iter_mut() {
        let on_side: Vec<&MatchPlayer> = m
            .players
            .iter()
            .filter(|p| p.side_id.as_deref() == Some(side.id.as_str()))
            .collect();
        side.player_count = on_side.len() as u32;
        // Same "small enough to show players directly" call the feed
        // makes from its denormalized cache (`ROSTER_PREVIEW_CAP`) — here
        // computed live, since the full roster is already in memory.
        side.roster_preview = (on_side.len()
            <= agon_services_core::dao::match_ops::ROSTER_PREVIEW_CAP
            && !on_side.is_empty())
        .then(|| {
            on_side
                .iter()
                .map(|p| match &p.member {
                    Member::User(u) => RosterPreviewPlayer {
                        user_id: Some(u.user_id.clone()),
                        name: u.name.clone(),
                        avatar_url: u.avatar_url.clone(),
                    },
                    Member::External(e) => RosterPreviewPlayer {
                        user_id: None,
                        name: e.display_name.clone(),
                        avatar_url: None,
                    },
                })
                .collect()
        });
        hydrate_side_team(side, team_metas);
    }
}

/// [`hydrate_sides`]'s team half, for a `FeedMatch` or
/// `SearchMatch` — which never have the full player list, but already
/// carry `player_count`/`roster_preview` from the denormalized cache.
pub(crate) fn hydrate_sides_from_cache(
    sides: &mut [MatchSide],
    team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
) {
    for side in sides.iter_mut() {
        hydrate_side_team(side, team_metas);
    }
}

/// `team_name`/`team_logo` for a side whose `team_id` points at a team
/// that still exists (`None` for an ad-hoc side or a deleted team — the
/// side's `team_id` snapshot outlives a `DELETE /teams/{team_id}`), and
/// a blank custom `name` normalized to `None`.
pub(crate) fn hydrate_side_team(
    side: &mut MatchSide,
    team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
) {
    let team = side.team_id.as_ref().and_then(|id| team_metas.get(id));
    side.team_name = team.map(|t| t.name.clone());
    side.team_logo = team.and_then(|t| t.logo_url.as_ref()).map(|url| Photo {
        image_url: url.clone(),
        asset_id: None,
    });
    // A side's own colour wins; otherwise use the team's (squad teams set
    // one, so a renamed or recoloured squad shows up on every match).
    if side.colour.is_none() {
        side.colour = team.and_then(|t| t.colour.clone());
    }
    side.name = side
        .name
        .take()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
}

/// Fetch a single user's public profile, or `None` if absent. Used to embed
/// an author/actor inline. (N+1 in list contexts — batch later.)
pub(crate) async fn try_user_profile(dao: &dao::Dao, user_id: &str) -> Result<Option<UserProfile>> {
    match dao.get_user(user_id).await.map_err(dao_internal)? {
        Some(record) => Ok(Some(user_profile_from_record(&record, false))),
        None => Ok(None),
    }
}

/// Map comment records to API `Comment`s, hydrating each author profile
/// (tombstoned comments have no author). N+1; batch later.
pub(crate) async fn hydrate_comments(
    dao: &dao::Dao,
    records: Vec<dao::records::CommentRecord>,
) -> Result<Vec<Comment>> {
    let mut out = Vec::with_capacity(records.len());
    for rec in records {
        let author = match &rec.author_user_id {
            Some(uid) => try_user_profile(dao, uid).await?,
            None => None,
        };
        out.push(comment_from_record(&rec, author));
    }
    Ok(out)
}

/// Look up `score`'s own referenced player ids (`score_player_ids`) in a
/// cross-match batch result (keyed by `(match_id, player_id)`) and set
/// `score`'s resolved-players map from whichever of them belong to
/// `match_id`. Shared by [`hydrate_confirmed_pending_score_players`]'s
/// `confirmed_score`/`pending_score` handling.
fn resolve_score_players_for_match(
    score: &mut Score,
    match_id: &str,
    match_players: &HashMap<(String, String), dao::records::MatchPlayerRecord>,
    users: &HashMap<String, dao::records::UserRecord>,
) {
    let ids = score_player_ids(score);
    if ids.is_empty() {
        return;
    }
    let resolved: HashMap<String, RosterPreviewPlayer> = ids
        .into_iter()
        .filter_map(|pid| {
            let p = match_players.get(&(match_id.to_string(), pid.clone()))?;
            Some((
                pid,
                roster_preview_player(p.user_id.as_deref(), p.display_name.as_deref(), users),
            ))
        })
        .collect();
    set_score_players(score, resolved);
}

/// What this match did to the caller's own rating, or `None` when there is
/// nothing they may be shown — see [`Match::viewer_rating_delta`] for the
/// four reasons that collapse into that one answer.
///
/// Two point reads, and only on a ranked match: the caller's
/// `RATINGCONTRIB#` item on this match (one `GetItem` on the match's own
/// partition — the movement is stored there precisely so it can be found
/// without walking the player's history), then their current rating to see
/// whether it is published yet.
///
/// The published check is gated on the ladder the contribution *counted
/// under* rather than the match's ladder today. They are normally the same,
/// and when a match's sport has been edited they are not: the contribution
/// records which ladder it was applied to so that it can be backed out of
/// the right one, and the same is true of deciding whether it may be shown.
pub(crate) async fn viewer_rating_delta(
    dao: &dao::Dao,
    rec: &dao::records::MatchRecord,
    uid: &str,
) -> Result<Option<i32>> {
    if rating_ladder(rec).is_none() {
        return Ok(None);
    }
    let Some(contribution) = dao
        .get_rating_contribution(&rec.id, uid)
        .await
        .map_err(dao_internal)?
    else {
        return Ok(None);
    };
    let published = dao
        .get_rating(uid, &contribution.ladder)
        .await
        .map_err(dao_internal)?
        .is_some_and(|rating| agon_services_core::rating::published(rating.matches_rated));
    Ok(published.then_some(contribution.movement.display_delta))
}

/// Batch-fetch the tournaments a page of matches were generated by, keyed by
/// tournament id — feeds `match_from_records`/`feed_match_from_records`/
/// `search_match_from_records`'s `tournaments` param. Matches with no
/// `tournament_id` contribute nothing, so an all-non-tournament page costs no
/// extra round trip.
pub(crate) async fn tournaments_for_matches(
    dao: &dao::Dao,
    records: impl IntoIterator<Item = &dao::records::MatchRecord>,
) -> Result<HashMap<String, dao::records::TournamentRecord>> {
    let ids: Vec<String> = records
        .into_iter()
        .filter_map(|r| r.tournament_id.clone())
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    dao.batch_get_tournaments(&ids).await.map_err(dao_internal)
}
