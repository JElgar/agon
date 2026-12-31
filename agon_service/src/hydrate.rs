//! Resolve profile, roster, score and tournament data for API responses.

use crate::mapping::{
    ROSTER_IDENTITY_MAX_PLAYERS, comment_from_record, dao_internal, feed_roster_preview,
    has_roster_identity, rating_ladder, roster_preview_player, score_player_ids, set_score_players,
    user_profile_from_record,
};
use crate::membership::Member;
use crate::models::{
    Comment, ConfirmedScore, Match, MatchPlayer, MatchSide, MatchStatus, PendingScore, Photo,
    RosterPreviewPlayer, Score, TournamentMatchSummary, UserProfile,
};
use crate::team::TeamMember;
use agon_services_core::dao;
use poem::Result;
use std::collections::HashMap;

/// Fetch current names and avatars only for players referenced by the score.
/// Scores without player references need no reads.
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

/// Batch confirmed and pending score lookups across the page to avoid a query per match.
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

/// Preserve input order and skip missing profiles. Without a viewer, follow flags are false.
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

pub(crate) async fn hydrate_match(dao: &dao::Dao, m: Match) -> Result<Match> {
    Ok(hydrate_matches(dao, vec![m]).await?.remove(0))
}

/// Batch account and team lookups across all matches so names and images stay current.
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
        flag_sides_identified_by_players(&mut m.sides, &m.status);
    }
    Ok(matches)
}

/// External players already carry their display names.
fn player_user_ids(m: &Match) -> Vec<String> {
    m.players
        .iter()
        .filter_map(|p| match &p.member {
            Member::User(u) => Some(u.user_id.clone()),
            Member::External(_) => None,
        })
        .collect()
}

/// Resolve current names and avatars for linked accounts across a roster page.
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

/// Fetch each team once. Missing teams are omitted.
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

/// Derive counts and previews from the roster. Keep custom names separate
/// so clients can fall back to the team name or roster preview.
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

/// Feed and search results already carry cached counts and roster previews.
pub(crate) fn hydrate_sides_from_cache(
    sides: &mut [MatchSide],
    status: &MatchStatus,
    team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
) {
    for side in sides.iter_mut() {
        hydrate_side_team(side, team_metas);
    }
    flag_sides_identified_by_players(sides, status);
}

/// Fill in tournament fixtures' sides: their teams (squads included) and the
/// players on them, both from what `records` already caches.
pub(crate) async fn hydrate_tournament_summaries<'a>(
    dao: &dao::Dao,
    records: &[dao::records::MatchRecord],
    summaries: impl Iterator<Item = &'a mut TournamentMatchSummary>,
    team_metas: &std::collections::HashMap<String, dao::records::TeamRecord>,
) -> Result<()> {
    let summaries: Vec<&mut TournamentMatchSummary> = summaries.collect();
    let records: std::collections::HashMap<&str, &dao::records::MatchRecord> =
        records.iter().map(|r| (r.id.as_str(), r)).collect();
    let user_ids: std::collections::BTreeSet<String> = summaries
        .iter()
        .filter_map(|m| records.get(m.id.as_str()))
        .flat_map(|r| r.sides.values())
        .flat_map(|s| s.roster_preview.iter().filter_map(|p| p.user_id.clone()))
        .collect();
    let users = dao
        .batch_get_users(&user_ids.into_iter().collect::<Vec<_>>())
        .await
        .map_err(dao_internal)?;
    for summary in summaries {
        let record = records.get(summary.id.as_str());
        for side in &mut summary.sides {
            side.roster_preview = record
                .and_then(|r| r.sides.get(&side.id))
                .and_then(|s| feed_roster_preview(s, &users));
        }
        hydrate_sides_from_cache(&mut summary.sides, &summary.status, team_metas);
    }
    Ok(())
}

/// Set `MatchSide::identified_by_players`. Before a match starts only a cap
/// says a side will stay small, as more people may still join; after that,
/// who actually played does.
fn flag_sides_identified_by_players(sides: &mut [MatchSide], status: &MatchStatus) {
    let started = matches!(status, MatchStatus::InProgress | MatchStatus::Completed);
    let all_small = sides
        .iter()
        .all(|s| (1..=ROSTER_IDENTITY_MAX_PLAYERS).contains(&s.player_count));
    for side in sides {
        side.identified_by_players = side.team_id.is_none()
            && match side.max_players {
                Some(_) => has_roster_identity(side.max_players),
                None => started && all_small,
            };
    }
}

/// A deleted team can leave its ID on the side. Treat missing metadata and blank names as absent.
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

pub(crate) async fn try_user_profile(dao: &dao::Dao, user_id: &str) -> Result<Option<UserProfile>> {
    match dao.get_user(user_id).await.map_err(dao_internal)? {
        Some(record) => Ok(Some(user_profile_from_record(&record, false))),
        None => Ok(None),
    }
}

/// Each non-deleted comment requires a separate author lookup.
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

/// Player IDs are scoped to a match in the shared batch.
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

/// Check publication on the ladder that received the contribution.
/// Editing the match sport can change its current ladder.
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

/// Batch tournament lookups across the page. Skip the read when no match has a tournament.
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
