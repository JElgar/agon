//! What a completed tournament's feed tile says beyond its matches: the top
//! scorer and, for a league or rotating tournament, the top of the table.

use std::collections::HashMap;

use agon_services_core::dao;
use agon_services_core::dao::match_ops::MatchAggregate;
use agon_services_core::dao::records::{ScoreRecord, TournamentFormatRecord, TournamentRecord};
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
) -> Result<TournamentSummary> {
    let format = tournament.format;
    let football = tournament.match_type == "football";
    // Rosters name the scorers, and say which league side the viewer is on.
    let mut rosters = Vec::new();
    if football || format == TournamentFormatRecord::League {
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
        viewer_team(&rosters, viewer_id)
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
