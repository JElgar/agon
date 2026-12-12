//! Join targets, capacity, eligibility and waitlist positions.

use crate::mapping;
use crate::mapping::{dao_internal, matches_played_for_sport, rating_ladder};
use crate::models::{RosterConflictKind, WaitlistEntry};
use crate::permissions::caller_team_membership;
use agon_services_core::dao;
use poem::Result;

/// Side ids the caller may join directly by virtue of an accepted (any
/// role) membership on that side's team — every side with
/// `team_join_enabled` whose `team_id` the caller belongs to. Empty if none
/// (including "no side on this match offers team self-join at all"). Does
/// *not* check whether the caller is already a participant — callers that
/// care (`join_match`) check that themselves first. Used by `join_match`'s
/// no-token path, and to compute `Match.viewer_team_join_side_ids`.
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

/// Which side(s) (if any) a joiner may pick, and whether landing unassigned
/// is allowed — the shared question a join-link's `scope` and team
/// self-join (`caller_team_join_sides`) both resolve to before
/// `resolve_join_target` picks the final side and `Dao::join_match_tx`
/// enforces capacity. `allowed_side_ids: None` = any of the match's sides;
/// `Some([])` = none (the unassigned-only case); `Some([...])` with 2+
/// entries — e.g. team self-join on an intra-squad match where both sides
/// are the same team — lets the joiner pick between just those, or
/// unassigned too if `allow_unassigned`.
pub(crate) struct JoinScope {
    pub(crate) allowed_side_ids: Option<Vec<String>>,
    pub(crate) allow_unassigned: bool,
}

/// A join link's own scope, capped by the match's own `allow_unassigned` —
/// see `JoinLinkScopeRecord`'s doc comment: a link can only ever be *more*
/// restrictive than the match, never less.
pub(crate) fn join_scope_from_link(
    link: &dao::records::JoinLinkRecord,
    match_allow_unassigned: bool,
) -> JoinScope {
    JoinScope {
        allowed_side_ids: link.scope.side_ids.clone(),
        allow_unassigned: link.scope.allow_unassigned && match_allow_unassigned,
    }
}

/// Resolve the final target side (`Ok(Some(side_id))`) or unassigned
/// (`Ok(None)`) for a join, validating the caller's `requested` side (if
/// any) against `scope` and the match's actual sides. `Err` carries a
/// user-facing validation message.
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

/// Whether `agg` has room for one more occupying player targeting
/// `target_side_id`, and if not, which cap it hit and the message to report.
/// Checks the match's own derived overall cap first, then the target side's —
/// the order `join_match`'s capacity check has always used, so a match
/// already at its derived cap reports `MatchFull` even for a side that
/// happens to have room of its own. `None` means there's room.
///
/// Shared by `join_match`'s pre-check, its atomic race-guard fallback, and
/// `respond_to_invitation`/`respond_to_invitation_by_token`'s pre-accept
/// check — one rule for what "full" means everywhere a roster spot is taken.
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

/// The open-join analogue of `full_reason`: everything `full_reason` checks,
/// plus the open-specific caps (`max_open_spots`, only meaningful under
/// `OpenJoinScopeRecord::MatchWide` — `None` under `PerSide`, which has no
/// match-wide cap — and the target side's own `max_open_spots`) that only
/// apply to an arrival via the open-join path. Checked in the same order as
/// `take_open_slot_update` guards them, so the two never disagree about
/// what's full.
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

/// `OpenJoinScopeRecord::MatchWide`'s cap, or `None` under `PerSide` (which
/// has no match-wide cap to enforce — see `open_full_reason`).
pub(crate) fn open_join_max_open_spots(scope: &dao::records::OpenJoinScopeRecord) -> Option<u32> {
    match scope {
        dao::records::OpenJoinScopeRecord::MatchWide(policy) => policy.max_open_spots,
        dao::records::OpenJoinScopeRecord::PerSide => None,
    }
}

/// The eligibility rules and approval requirement that apply to a given
/// open-join target (`target_side_id: None` means unassigned, only ever
/// reachable under `MatchWide`) — the match-wide policy under `MatchWide`,
/// or that specific side's own policy under `PerSide`. `None` if the match
/// has no open-join scope, or (under `PerSide`) the target side has none set.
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

/// Which side(s) (if any) an individual may join directly through a match's
/// open-join scope, and whether landing unassigned is an option:
/// - `MatchWide`: a side with `open_join_enabled` set, or unassigned if the
///   match allows it — `None` if the policy's audience is `Teams`-only.
/// - `PerSide`: every side carrying its own policy whose audience isn't
///   `Teams`-only. Never offers unassigned — there's no single policy to
///   apply to a landing with no side (see `OpenJoinScopeRecord::PerSide`'s
///   doc comment).
///
/// `None` if the match has no open-join scope, or there are no candidate
/// sides and no unassigned option either way. Mirrors `JoinScope`/
/// `caller_team_join_sides`, but doesn't check eligibility rules — the
/// caller (`join_match`, `create_join_request`) does that separately via
/// `open_join_effective_policy`/`caller_meets_eligibility_rules`, once the
/// actual target side is known, since under `PerSide` each candidate side
/// may carry different rules.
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

/// Checks `rules` against `uid` for an open-join candidate, returning
/// `Some(message)` for the first rule they fail (a user-facing validation
/// message) or `None` if they meet every rule. Evaluated fresh on each
/// attempt — eligibility is never stored or baked into a query (see
/// `open_join.rs`'s module doc comment).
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

/// A waitlist entry's 1-based place in the queue: how many entries waiting
/// for the same target (`side_id`, or the whole match if unassigned) have an
/// equal-or-earlier `waitlisted_at`. `all` must already be `Dao::list_waitlist`'s
/// own oldest-first order. Informational only — moving someone in is always
/// a manual admin pick, never automatic promotion by position.
pub(crate) fn waitlist_position(
    entry: &dao::records::MatchWaitlistEntryRecord,
    all: &[dao::records::MatchWaitlistEntryRecord],
) -> u32 {
    all.iter()
        .filter(|e| e.side_id == entry.side_id)
        .take_while(|e| e.waitlisted_at <= entry.waitlisted_at)
        .count() as u32
}

/// Build the API `WaitlistEntry` for one entry, hydrating name/avatar from
/// an already fetched `users` batch (see `roster_preview_player` for the same
/// pattern on the roster side — a waitlist entry has no external-member case
/// to branch on, so this is simpler).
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
