//! What a tournament's feed tile says beyond its matches: who has entered,
//! the viewer's side, the top of the table and the top scorer.

use std::collections::HashMap;

use agon_services_core::dao;
use agon_services_core::dao::match_ops::MatchAggregate;
use agon_services_core::dao::records::{
    ScoreRecord, TournamentEntryAudienceRecord, TournamentFormatRecord, TournamentRecord,
};
use poem::Result;

use crate::api::tournaments::tournament_standings;
use crate::hydrate::batch_team_metas;
use crate::mapping::{dao_internal, user_profile_from_record};
use crate::models::{FeedStandingsRow, FeedTopScorer, TournamentStandingsRow};

/// The table rows a tile lists, before the viewer's own.
const TOP_ROWS: usize = 3;

#[derive(Default)]
pub(crate) struct TournamentSummary {
    pub(crate) standings: Vec<FeedStandingsRow>,
    pub(crate) leaders_count: u32,
    pub(crate) top_scorer: Option<FeedTopScorer>,
}

pub(crate) async fn tournament_summary(
    dao: &dao::Dao,
    tournament: &TournamentRecord,
    matches: &[dao::records::MatchRecord],
    viewer_id: &str,
    viewer_side_team: Option<String>,
) -> Result<TournamentSummary> {
    let format = tournament.format;
    let completed = tournament.status == "completed";
    let football = tournament.match_type == "football";
    // Rosters name the scorers, and say which league side the viewer is on.
    let mut rosters = Vec::new();
    if completed && (football || format == TournamentFormatRecord::League) {
        for m in matches.iter().filter(|m| m.confirmed_score.is_some()) {
            if let Some(agg) = dao.get_match(&m.id).await.map_err(dao_internal)? {
                rosters.push(agg);
            }
        }
    }
    let top_scorer = top_scorer(dao, &rosters).await?;
    if format == TournamentFormatRecord::Knockout {
        return Ok(TournamentSummary {
            top_scorer,
            ..Default::default()
        });
    }

    let rows = tournament_standings(dao, tournament).await?;
    let viewer_entrant = if format == TournamentFormatRecord::Rotating {
        Some(viewer_id.to_string())
    } else {
        viewer_side_team.or_else(|| viewer_team(&rosters, viewer_id))
    };
    // Rows level on points and wins share a place.
    let place = |row: &TournamentStandingsRow| {
        1 + rows
            .iter()
            .filter(|o| (o.points, o.won) > (row.points, row.won))
            .count() as u32
    };
    let leaders_count = rows.iter().filter(|r| place(r) == 1).count() as u32;
    let shown: Vec<(u32, &TournamentStandingsRow)> = rows
        .iter()
        .enumerate()
        .filter(|(i, r)| *i < TOP_ROWS || Some(&r.entrant_id) == viewer_entrant.as_ref())
        .map(|(_, r)| (place(r), r))
        .collect();

    let ids: Vec<String> = shown.iter().map(|(_, r)| r.entrant_id.clone()).collect();
    // A rotating tournament's rows are players; a league's are teams.
    let names: HashMap<String, String> = if format == TournamentFormatRecord::Rotating {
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
    let differences = goal_differences(matches);

    let standings = shown
        .into_iter()
        .map(|(rank, r)| FeedStandingsRow {
            rank,
            name: r
                .display_name
                .clone()
                .or_else(|| names.get(&r.entrant_id).cloned())
                .unwrap_or_else(|| "Unknown".into()),
            is_viewer: Some(&r.entrant_id) == viewer_entrant.as_ref(),
            goal_difference: differences.get(&r.entrant_id).copied(),
            entrant_id: r.entrant_id.clone(),
            played: r.played,
            won: r.won,
            drawn: r.drawn,
            lost: r.lost,
            points: r.points,
        })
        .collect();
    Ok(TournamentSummary {
        standings,
        leaders_count,
        top_scorer,
    })
}

/// The team the viewer played for, going by the matches' rosters.
fn viewer_team(rosters: &[MatchAggregate], viewer_id: &str) -> Option<String> {
    rosters.iter().find_map(|agg| {
        let player = agg
            .players
            .iter()
            .find(|p| p.has_joined() && p.user_id.as_deref() == Some(viewer_id))?;
        let side_id = player.side_id.as_deref()?;
        agg.sides
            .iter()
            .find(|s| s.side_id == side_id)?
            .team_id
            .clone()
    })
}

/// Goals scored minus conceded per team, for the sports that keep a goal
/// tally.
fn goal_differences(matches: &[dao::records::MatchRecord]) -> HashMap<String, i32> {
    let mut differences: HashMap<String, i32> = HashMap::new();
    for m in matches {
        let tally = match m.confirmed_score.as_ref().map(|c| &c.score) {
            Some(ScoreRecord::Football(f)) => &f.score,
            Some(ScoreRecord::Netball(n)) => &n.score,
            _ => continue,
        };
        let total: i32 = tally.values().map(|g| *g as i32).sum();
        for side in m.sides.values() {
            if let Some(team_id) = &side.team_id {
                let scored = tally.get(&side.side_id).copied().unwrap_or(0) as i32;
                *differences.entry(team_id.clone()).or_default() += 2 * scored - total;
            }
        }
    }
    differences
}

/// Whoever scored the most football goals, own goals aside. A player counts
/// across matches by account, or by name for a guest.
async fn top_scorer(dao: &dao::Dao, rosters: &[MatchAggregate]) -> Result<Option<FeedTopScorer>> {
    // key -> (goals, account, roster name)
    let mut tally: HashMap<String, (u32, Option<String>, String)> = HashMap::new();
    for agg in rosters {
        let Some(ScoreRecord::Football(score)) =
            agg.match_.confirmed_score.as_ref().map(|c| &c.score)
        else {
            continue;
        };
        for id in score.scorer_ids() {
            let Some(player) = agg.players.iter().find(|p| p.player_id == id) else {
                continue;
            };
            let name = player.display_name.clone().unwrap_or_default();
            let key = player
                .user_id
                .clone()
                .unwrap_or_else(|| name.to_lowercase());
            tally
                .entry(key)
                .or_insert((0, player.user_id.clone(), name))
                .0 += 1;
        }
    }
    let Some((_, (goals, user_id, roster_name))) = tally
        .into_iter()
        .max_by(|(ak, a), (bk, b)| a.0.cmp(&b.0).then_with(|| bk.cmp(ak)))
    else {
        return Ok(None);
    };
    let name = match user_id {
        Some(id) => dao
            .batch_get_users(std::slice::from_ref(&id))
            .await
            .map_err(dao_internal)?
            .get(&id)
            .map(|u| user_profile_from_record(u, false).name)
            .unwrap_or(roster_name),
        None => roster_name,
    };
    Ok((!name.is_empty()).then_some(FeedTopScorer { name, goals }))
}

/// Who has entered an open tournament, and the viewer's team among them.
#[derive(Default)]
pub(crate) struct Entrants {
    pub(crate) names: Vec<String>,
    pub(crate) viewer_team_name: Option<String>,
    pub(crate) viewer_entry_status: Option<String>,
}

/// The most entrants an open tournament's tile reads names for.
const ENTRANT_LIMIT: u32 = 24;

pub(crate) async fn tournament_entrants(
    dao: &dao::Dao,
    tournament: &TournamentRecord,
    viewer_id: &str,
) -> Result<Entrants> {
    let entries: Vec<_> = dao
        .list_tournament_entries(&tournament.id, None, ENTRANT_LIMIT)
        .await
        .map_err(dao_internal)?
        .items
        .into_iter()
        .filter(|e| e.status == "accepted")
        .collect();
    let ids: Vec<String> = entries
        .iter()
        .filter(|e| e.display_name.is_none())
        .map(|e| e.entrant_id.clone())
        .collect();
    if tournament.entry_audience == TournamentEntryAudienceRecord::Teams {
        let teams = batch_team_metas(dao, &ids).await?;
        let mine = dao
            .list_user_teams(viewer_id, None, 100)
            .await
            .map_err(dao_internal)?;
        let viewer_team_name = mine
            .items
            .iter()
            .find(|m| ids.contains(&m.team_id))
            .and_then(|m| teams.get(&m.team_id))
            .map(|t| t.name.clone());
        let names = ids
            .iter()
            .filter_map(|id| teams.get(id).map(|t| t.name.clone()))
            .collect();
        return Ok(Entrants {
            names,
            viewer_team_name,
            viewer_entry_status: None,
        });
    }
    let users = dao.batch_get_users(&ids).await.map_err(dao_internal)?;
    let names = entries
        .iter()
        .filter(|e| e.entrant_id != viewer_id)
        .filter_map(|e| {
            e.display_name.clone().or_else(|| {
                users
                    .get(&e.entrant_id)
                    .map(|u| user_profile_from_record(u, false).name)
            })
        })
        .collect();
    let viewer_entry_status = dao
        .get_tournament_entry(&tournament.id, viewer_id)
        .await
        .map_err(dao_internal)?
        .map(|e| e.status);
    Ok(Entrants {
        names,
        viewer_team_name: None,
        viewer_entry_status,
    })
}

/// Where the viewer plays among the matches a tile shows.
#[derive(Default)]
pub(crate) struct ViewerSides {
    pub(crate) side_ids: Vec<String>,
    pub(crate) team_id: Option<String>,
    pub(crate) squad_mates: Vec<String>,
}

pub(crate) async fn viewer_sides(
    dao: &dao::Dao,
    tournament: &TournamentRecord,
    match_ids: &[&str],
    viewer_id: &str,
) -> Result<ViewerSides> {
    let mut found = ViewerSides::default();
    let teamless = tournament.entry_audience == TournamentEntryAudienceRecord::Players
        && tournament.team_formation.is_some();
    for id in match_ids {
        let Some(agg) = dao.get_match(id).await.map_err(dao_internal)? else {
            continue;
        };
        let Some(side_id) = agg
            .players
            .iter()
            .find(|p| p.user_id.as_deref() == Some(viewer_id))
            .and_then(|p| p.side_id.clone())
        else {
            continue;
        };
        if found.team_id.is_none() {
            found.team_id = agg
                .sides
                .iter()
                .find(|s| s.side_id == side_id)
                .and_then(|s| s.team_id.clone());
        }
        if teamless && found.squad_mates.is_empty() {
            found.squad_mates = squad_mates(dao, &agg, &side_id, viewer_id).await?;
        }
        found.side_ids.push(side_id);
    }
    Ok(found)
}

async fn squad_mates(
    dao: &dao::Dao,
    agg: &MatchAggregate,
    side_id: &str,
    viewer_id: &str,
) -> Result<Vec<String>> {
    let mates: Vec<_> = agg
        .players
        .iter()
        .filter(|p| p.side_id.as_deref() == Some(side_id))
        .filter(|p| p.user_id.as_deref() != Some(viewer_id))
        .collect();
    let ids: Vec<String> = mates.iter().filter_map(|p| p.user_id.clone()).collect();
    let users = dao.batch_get_users(&ids).await.map_err(dao_internal)?;
    Ok(mates
        .into_iter()
        .filter_map(|p| {
            p.user_id
                .as_ref()
                .and_then(|id| users.get(id))
                .map(|u| user_profile_from_record(u, false).name)
                .or_else(|| p.display_name.clone())
        })
        .filter_map(|name| name.split_whitespace().next().map(str::to_string))
        .collect())
}
