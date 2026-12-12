//! Match validation, scoring and tournament restrictions.

use crate::mapping::{dao_internal, winner_from_score};
use crate::models::{MatchStatus, Score, UpdateMatchInput};
use agon_services_core::dao;
use poem::Result;

/// How far into the past a match/tournament's start time is allowed to be
/// when it isn't being created with a result (i.e. it's still "Scheduled",
/// not "Completed") — covers someone logging a game shortly after it
/// actually started instead of waiting for the no-score/has-score split to
/// force it into the future. Older than this and it's rejected outright.
pub(crate) const MAX_SCHEDULED_START_IN_PAST: chrono::Duration = chrono::Duration::hours(24);

/// For head-to-head matches a tie is a complete outcome. Never fall back
/// to an earlier live result or a conflicting winner sent by the client.
pub(crate) fn submitted_winner(
    score: &Score,
    ids: &[String],
    reported: Option<String>,
) -> Option<String> {
    let [a, b] = ids else {
        return reported.filter(|id| ids.contains(id));
    };
    match score {
        Score::Simple(s) => two_side_winner(ids, |id| i64::from(*s.entries.get(id).unwrap_or(&0))),
        Score::Sets(s) => {
            let left = s.entries.get(a)?;
            let right = s.entries.get(b)?;
            let margin = left
                .iter()
                .zip(right)
                .fold(0_i64, |sum, (x, y)| sum + x.cmp(y) as i64);
            match margin.cmp(&0) {
                std::cmp::Ordering::Greater => Some(a.clone()),
                std::cmp::Ordering::Less => Some(b.clone()),
                std::cmp::Ordering::Equal => None,
            }
        }
        _ => winner_from_score(score, ids),
    }
}

#[test]
fn tied_sets_clear_an_explicit_winner() {
    use crate::models::SetsScore;
    use std::collections::HashMap;
    let sides = ["a".to_string(), "b".to_string()];
    let score = Score::Sets(SetsScore {
        entries: HashMap::from([("a".into(), vec![6, 4]), ("b".into(), vec![0, 6])]),
    });
    assert_eq!(submitted_winner(&score, &sides, Some("a".into())), None);
}

/// Compares two sides by a score function and returns the higher-scoring
/// side's id — `None` if tied, or if there aren't exactly two sides (every
/// match today is exactly two, but this stays honest rather than guessing
/// for a hypothetical multi-side match). Shared by each sport's own
/// `winner` (`crate::sports::{football,cricket,netball}`) — not sport-
/// specific itself, so it stays here rather than moving into any one of them.
pub(crate) fn two_side_winner(
    side_ids: &[String],
    score_for: impl Fn(&str) -> i64,
) -> Option<String> {
    let [a_id, b_id] = side_ids else { return None };
    let a = score_for(a_id);
    let b = score_for(b_id);
    if a == b {
        None
    } else if a > b {
        Some(a_id.clone())
    } else {
        Some(b_id.clone())
    }
}

/// Whether an `UpdateMatchInput` touches only the fields a `SideAdmin` (who
/// holds no match-wide authority) may use `update_match` for: submitting a
/// score, and nothing else — not the roster, format, metadata, or any of
/// the match-admin-only settings below. `status` is allowed only as
/// `Completed`, the one transition finishing a score can legitimately drive
/// (e.g. `LiveScoringPage`'s "Finish match"), never a `SideAdmin` cancelling
/// or otherwise moving the match.
pub(crate) fn update_match_input_is_scoring_only(input: &UpdateMatchInput) -> bool {
    input.name.is_none()
        && input.description.is_none()
        && input.starts_at.is_none()
        && input.location.is_none()
        && matches!(input.status, None | Some(MatchStatus::Completed))
        && input.added_players.is_none()
        && input.side_assignments.is_none()
        && input.removed_player_ids.is_none()
        && input.side_names.is_none()
        && input.side_colours.is_none()
        && input.header_photo_asset_ids.is_none()
        && input.format.is_none()
        && input.allow_unassigned.is_none()
        && input.side_join_settings.is_none()
        && input.ranked.is_none()
}

/// `Some(reason)` when any of `team_ids` is a tournament's squad team. Used
/// by match and series creation outside a tournament: a squad's team only
/// plays in the tournament that made it.
pub(crate) async fn tournament_team_side_refusal(
    dao: &dao::Dao,
    team_ids: impl Iterator<Item = String>,
) -> Result<Option<String>> {
    let ids: Vec<String> = team_ids.collect();
    if ids.is_empty() {
        return Ok(None);
    }
    let metas = dao.batch_get_team_metas(&ids).await.map_err(dao_internal)?;
    Ok(metas.values().find(|t| t.is_tournament_team()).map(|t| {
        format!(
            "team `{}` is a tournament squad and can only play in its tournament",
            t.name
        )
    }))
}

/// `Some(reason)` when `team_id` is a teamless tournament's squad team
/// (`TeamRecord::tournament_id`). Those exist only inside their tournament,
/// so the team endpoints (edit, delete, members, invitations, leave,
/// transfer, follow) refuse them; the organiser renames a squad on the
/// tournament instead. `None` for an ordinary team or a missing one (each
/// endpoint reports a missing team itself).
pub(crate) async fn tournament_team_refusal(
    dao: &dao::Dao,
    team_id: &str,
) -> Result<Option<String>> {
    Ok(dao
        .get_team_meta(team_id)
        .await
        .map_err(dao_internal)?
        .filter(|t| t.is_tournament_team())
        .map(|_| {
            "this is a tournament squad's team; manage it from its tournament instead".to_string()
        }))
}
