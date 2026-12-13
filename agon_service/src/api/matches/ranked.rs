//! Ranked eligibility at creation and on edits, including the post-play lock.
use crate::mapping::{
    match_type_tag, ranked_added_players_reason, ranked_guest_invites_reason,
    ranked_lock_reason_for_update, rated_ranked_edit_reason, rating_ladder_for,
    switch_to_ranked_reason, unrankable_sport_reason, unratable_players,
};
use crate::models::{CreateMatchInput, UpdateMatchInput};
use agon_services_core::dao::match_ops::MatchAggregate;

fn validate_sport(sport: &str, ranked: Option<bool>) -> Result<(), String> {
    if ranked == Some(true)
        && let Some(reason) = unrankable_sport_reason(sport)
    {
        return Err(reason);
    }
    Ok(())
}

pub(super) fn creation(input: &CreateMatchInput) -> Result<(), String> {
    validate_sport(match_type_tag(&input.match_type), input.ranked)?;
    // Check external invitations even if they have no side yet.
    if input.ranked == Some(true) {
        let guests = unratable_players(input.invites.iter().flat_map(|invite| {
            invite
                .invited_externals
                .iter()
                .map(|external| (None, Some(external.name.as_str())))
        }));
        if let Some(reason) = ranked_guest_invites_reason(&guests) {
            return Err(reason);
        }
    }

    Ok(())
}

pub(super) fn edit(
    agg: &MatchAggregate,
    input: &UpdateMatchInput,
    resulting_status: &str,
    resulting_starts_at: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Option<bool>, String> {
    // Only a genuine *change* of `ranked` is judged. Re-sending the flag
    // the match already has is a no-op, so a client PATCHing its whole
    // edit form keeps working once the match has been played.
    let ranked_change = input.ranked.filter(|r| *r != agg.match_.ranked);

    validate_sport(&agg.match_.match_type, ranked_change)?;
    if ranked_change.is_some()
        && let Some(reason) = ranked_lock_reason_for_update(
            &agg.match_,
            resulting_status,
            resulting_starts_at.unwrap_or(&agg.match_.starts_at),
            input.score.is_some(),
            now,
        )
    {
        return Err(format!(
            "a match can no longer be changed between ranked and friendly: {reason}"
        ));
    }

    // A rated ranked match's inputs are closed: only its score can still
    // be corrected. See `rated_ranked_edit_reason` for why each of the
    // three is in the list, and why the score deliberately isn't.
    // Checked here, before anything below writes, because this handler's
    // writes aren't one transaction — a refusal after the first of them
    // would leave the roster half-edited.
    if let Some(reason) = rated_ranked_edit_reason(
        &agg.match_,
        input.added_players.as_ref().is_some_and(|p| !p.is_empty())
            || input
                .removed_player_ids
                .as_ref()
                .is_some_and(|p| !p.is_empty())
            || input
                .side_assignments
                .as_ref()
                .is_some_and(|p| !p.is_empty()),
        resulting_starts_at.is_some_and(|at| at != agg.match_.starts_at.as_str()),
        resulting_status != agg.match_.status.as_str(),
    ) {
        return Err(format!(
            "{reason}: a rating can't be recomputed from a changed match, \
             so only the score can be corrected"
        ));
    }

    // The stored roster is checked only when enabling ranked. Added players
    // are checked against the flag this request would leave on the match.
    let resulting_ladder = rating_ladder_for(
        &agg.match_.match_type,
        input.ranked.unwrap_or(agg.match_.ranked),
    );
    let added_players = input.added_players.as_deref().unwrap_or_default();
    // The ladder itself is no longer needed, only whether the match would
    // have one: the surviving rules say nothing about which sport it is.
    if resulting_ladder.is_some() && (ranked_change == Some(true) || !added_players.is_empty()) {
        if ranked_change == Some(true) {
            let guests = unratable_players(
                agg.players
                    .iter()
                    .filter(|p| p.occupies_slot())
                    .map(|p| (p.user_id.as_deref(), p.display_name.as_deref())),
            );
            if let Some(reason) = switch_to_ranked_reason(&guests) {
                return Err(reason);
            }
        }
        let unratable_added = unratable_players(
            added_players
                .iter()
                .map(|p| (p.user_id.as_deref(), p.display_name.as_deref())),
        );
        if let Some(reason) = ranked_added_players_reason(&unratable_added) {
            return Err(reason);
        }
    }

    Ok(ranked_change)
}
