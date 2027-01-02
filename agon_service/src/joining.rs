//! Join targets, capacity, eligibility and waitlist positions.

use crate::mapping;
use crate::mapping::{dao_internal, matches_played_for_sport, rating_ladder};
use crate::models::{RosterConflictKind, WaitlistEntry};
use crate::permissions::caller_team_membership;
use agon_services_core::dao;
use poem::Result;

/// Sides open to the caller through accepted team membership.
/// Existing participation is checked separately.
pub(crate) async fn caller_team_join_sides(
    dao: &dao::Dao,
    agg: &dao::match_ops::MatchAggregate,
    uid: &str,
) -> Result<Vec<String>> {
    let mut eligible = Vec::new();
    for side in &agg.sides {
        if !side.team_join_enabled {
            continue;
        }
        let Some(team_id) = &side.team_id else {
            continue;
        };
        let Some(team) = dao.get_team(team_id).await.map_err(dao_internal)? else {
            continue;
        };
        if caller_team_membership(&team, uid).is_some() {
            eligible.push(side.side_id.clone());
        }
    }
    Ok(eligible)
}

/// `allowed_side_ids` permits any side when `None` and no sides when empty.
/// `allow_unassigned` independently controls joining without a side.
pub(crate) struct JoinScope {
    pub(crate) allowed_side_ids: Option<Vec<String>>,
    pub(crate) allow_unassigned: bool,
}

/// A link can restrict unassigned joins but cannot override a match prohibition.
pub(crate) fn join_scope_from_link(
    link: &dao::records::JoinLinkRecord,
    match_allow_unassigned: bool,
) -> JoinScope {
    let scope = link.match_scope();
    JoinScope {
        allowed_side_ids: scope.side_ids,
        allow_unassigned: scope.allow_unassigned && match_allow_unassigned,
    }
}

/// Validate the requested side against the scope and match. `Ok(None)` means unassigned.
pub(crate) fn resolve_join_target(
    scope: &JoinScope,
    requested: Option<&str>,
    sides: &[dao::records::MatchSideRecord],
) -> std::result::Result<Option<String>, String> {
    match requested {
        Some(side_id) => {
            if !sides.iter().any(|s| s.side_id == side_id) {
                return Err("side is not part of this match".into());
            }
            match &scope.allowed_side_ids {
                Some(allowed) if !allowed.iter().any(|s| s == side_id) => {
                    Err("that side isn't joinable this way".into())
                }
                _ => Ok(Some(side_id.to_string())),
            }
        }
        None => match &scope.allowed_side_ids {
            // Exactly one side allowed and no explicit pick — assign it
            // directly (a single-side join link's whole point).
            Some(allowed) if allowed.len() == 1 => Ok(Some(allowed[0].clone())),
            // 2+ allowed sides and no pick made: unassigned is a valid
            // fallback if this scope offers it (e.g. team self-join on an
            // intra-squad match, both sides the same team) — otherwise the
            // caller must choose between them.
            Some(allowed) if !allowed.is_empty() => {
                if scope.allow_unassigned {
                    Ok(None)
                } else {
                    Err(format!("choose a side to join: {}", allowed.join(", ")))
                }
            }
            _ if scope.allow_unassigned => Ok(None),
            _ => Err("choose a side to join".into()),
        },
    }
}

/// Report the match cap before the side cap. `None` means there is room.
pub(crate) fn full_reason(
    agg: &dao::match_ops::MatchAggregate,
    target_side_id: Option<&str>,
) -> Option<(RosterConflictKind, &'static str)> {
    if let Some(max) = agg.effective_max_players()
        && agg.match_.total_player_count >= max as u64
    {
        return Some((RosterConflictKind::MatchFull, "this match is full"));
    }
    let target_side = target_side_id.and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid));
    if let Some(side) = target_side
        && let Some(max) = side.max_players
        && side.player_count >= max
    {
        return Some((RosterConflictKind::SideFull, "that side is full"));
    }
    None
}

/// Check roster and open-join limits in the same order as `take_open_slot_update`.
pub(crate) fn open_full_reason(
    agg: &dao::match_ops::MatchAggregate,
    target_side_id: Option<&str>,
    max_open_spots: Option<u32>,
) -> Option<(RosterConflictKind, &'static str)> {
    if let Some(reason) = full_reason(agg, target_side_id) {
        return Some(reason);
    }
    if let Some(max) = max_open_spots
        && agg.match_.open_joined_count >= max
    {
        return Some((RosterConflictKind::MatchFull, "this match is full"));
    }
    let target_side = target_side_id.and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid));
    if let Some(side) = target_side
        && let Some(max) = side.max_open_spots
        && side.open_joined_count >= max
    {
        return Some((RosterConflictKind::SideFull, "that side is full"));
    }
    None
}

/// Per-side policies have no match-wide open slot limit.
pub(crate) fn open_join_max_open_spots(scope: &dao::records::OpenJoinScopeRecord) -> Option<u32> {
    match scope {
        dao::records::OpenJoinScopeRecord::MatchWide(policy) => policy.max_open_spots,
        dao::records::OpenJoinScopeRecord::PerSide => None,
    }
}

/// Use the match-wide policy or the target side’s policy, if present.
/// Only match-wide policies allow unassigned joins.
pub(crate) struct OpenJoinEffectivePolicy<'a> {
    pub(crate) rules: &'a [dao::records::EligibilityRuleRecord],
    pub(crate) requires_approval: bool,
}

pub(crate) fn open_join_effective_policy<'a>(
    agg: &'a dao::match_ops::MatchAggregate,
    target_side_id: Option<&str>,
) -> Option<OpenJoinEffectivePolicy<'a>> {
    match agg.match_.open_join.as_ref()? {
        dao::records::OpenJoinScopeRecord::MatchWide(policy) => Some(OpenJoinEffectivePolicy {
            rules: &policy.rules,
            requires_approval: policy.requires_approval,
        }),
        dao::records::OpenJoinScopeRecord::PerSide => {
            let side =
                target_side_id.and_then(|sid| agg.sides.iter().find(|s| s.side_id == sid))?;
            let policy = side.open_join.as_ref()?;
            Some(OpenJoinEffectivePolicy {
                rules: &policy.rules,
                requires_approval: policy.requires_approval,
            })
        }
    }
}

/// Candidate targets for individual joins, excluding team-only policies.
/// Only match-wide policies allow unassigned joins. Check eligibility after
/// choosing a target because each side can have different rules.
pub(crate) fn open_join_individual_scope(
    agg: &dao::match_ops::MatchAggregate,
) -> Option<JoinScope> {
    match agg.match_.open_join.as_ref()? {
        dao::records::OpenJoinScopeRecord::MatchWide(policy) => {
            if matches!(policy.audience, dao::records::OpenJoinAudienceRecord::Teams) {
                return None;
            }
            let open_side_ids: Vec<String> = agg
                .sides
                .iter()
                .filter(|s| s.open_join_enabled)
                .map(|s| s.side_id.clone())
                .collect();
            if open_side_ids.is_empty() && !agg.match_.allow_unassigned {
                return None;
            }
            Some(JoinScope {
                allowed_side_ids: if open_side_ids.is_empty() {
                    Some(Vec::new())
                } else {
                    Some(open_side_ids)
                },
                allow_unassigned: agg.match_.allow_unassigned,
            })
        }
        dao::records::OpenJoinScopeRecord::PerSide => {
            let open_side_ids: Vec<String> = agg
                .sides
                .iter()
                .filter(|s| {
                    s.open_join.as_ref().is_some_and(|p| {
                        !matches!(p.audience, dao::records::OpenJoinAudienceRecord::Teams)
                    })
                })
                .map(|s| s.side_id.clone())
                .collect();
            if open_side_ids.is_empty() {
                return None;
            }
            Some(JoinScope {
                allowed_side_ids: Some(open_side_ids),
                allow_unassigned: false,
            })
        }
    }
}

/// Reevaluate eligibility on every attempt and return the first failure.
pub(crate) async fn caller_meets_eligibility_rules(
    dao: &dao::Dao,
    rules: &[dao::records::EligibilityRuleRecord],
    agg: &dao::match_ops::MatchAggregate,
    uid: &str,
) -> Result<Option<String>> {
    for rule in rules {
        match rule {
            dao::records::EligibilityRuleRecord::MinRating { min } => {
                let Some(ladder) = rating_ladder(&agg.match_) else {
                    continue;
                };
                let rating = dao
                    .get_rating(uid, &ladder)
                    .await
                    .map_err(dao_internal)?
                    .map(|r| agon_services_core::rating::display_rating(r.mu).round() as i64)
                    .unwrap_or(agon_services_core::rating::RATING_ORIGIN as i64);
                if rating < *min as i64 {
                    return Ok(Some(format!(
                        "this match needs a rating of at least {min} to join directly"
                    )));
                }
            }
            dao::records::EligibilityRuleRecord::MinMatchesPlayed { min } => {
                let Some(user) = dao.get_user(uid).await.map_err(dao_internal)? else {
                    return Ok(Some("you're not eligible to join this match".into()));
                };
                let played = matches_played_for_sport(&user.stats, &agg.match_.match_type);
                if played < *min as u64 {
                    return Ok(Some(format!(
                        "this match needs at least {min} matches played in this sport to join directly"
                    )));
                }
            }
        }
    }
    Ok(None)
}

/// One-based position among entries for the same target, including equal timestamps.
/// Pass the oldest-first waitlist. Admins choose whom to admit regardless of position.
pub(crate) fn waitlist_position(
    entry: &dao::records::MatchWaitlistEntryRecord,
    all: &[dao::records::MatchWaitlistEntryRecord],
) -> u32 {
    all.iter()
        .filter(|e| e.side_id == entry.side_id)
        .take_while(|e| e.waitlisted_at <= entry.waitlisted_at)
        .count() as u32
}

/// Use the prefetched users to populate the waitlist entry.
pub(crate) fn waitlist_entry_response(
    entry: &dao::records::MatchWaitlistEntryRecord,
    position: u32,
    users: &std::collections::HashMap<String, dao::records::UserRecord>,
) -> WaitlistEntry {
    let record = users.get(&entry.user_id);
    WaitlistEntry {
        user_id: entry.user_id.clone(),
        name: record.map(|u| u.name.clone()).unwrap_or_default(),
        avatar_url: record.and_then(|u| u.profile_image_url.clone()),
        side_id: entry.side_id.clone(),
        waitlisted_at: mapping::parse_ts(&entry.waitlisted_at),
        position,
    }
}
