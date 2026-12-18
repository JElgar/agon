//! A history write is the durable continuation of a repair. The existing
//! DynamoDB stream delivers it even if the worker dies just after commit.
//! Each delivery repairs at most one match, across *both* sides. Changing
//! its outputs wakes each affected player's ladder, including later opponents.
//! The first broken link moves forward in (played_at, match_id) order.
//! Duplicate notifications read current state and produce no writes.
use super::*;
use agon_services_core::dao::records::RatingHistoryRecord;

pub(super) trait ReplayStore: RatingStore {
    async fn history(&self, uid: &str, ladder: &str) -> DaoResult<Vec<RatingHistoryRecord>>;
    async fn profile(&self, uid: &str, ladder: &str) -> DaoResult<Option<RatingRecord>>;
    async fn replace_profile(
        &self,
        uid: &str,
        ladder: &str,
        old: Option<&RatingRecord>,
        new: Option<&RatingRecord>,
    ) -> DaoResult<()>;
}

impl ReplayStore for Dao {
    async fn history(&self, uid: &str, ladder: &str) -> DaoResult<Vec<RatingHistoryRecord>> {
        let mut entries = Vec::new();
        let mut cursor = None;
        loop {
            let page = self
                .list_rating_history(uid, ladder, None, cursor.as_deref(), 100)
                .await?;
            entries.extend(page.items);
            cursor = page.next_cursor;
            if cursor.is_none() {
                return Ok(entries);
            }
        }
    }
    async fn profile(&self, uid: &str, ladder: &str) -> DaoResult<Option<RatingRecord>> {
        self.get_rating(uid, ladder).await
    }
    async fn replace_profile(
        &self,
        uid: &str,
        ladder: &str,
        old: Option<&RatingRecord>,
        new: Option<&RatingRecord>,
    ) -> DaoResult<()> {
        match (old, new) {
            (_, Some(rating)) => self.put_rating(uid, ladder, rating, old).await,
            (Some(previous), None) => self.clear_rating(uid, ladder, previous).await,
            _ => Ok(()),
        }
    }
}

fn after(entry: &RatingHistoryRecord) -> PlayerRating {
    PlayerRating {
        mu: entry.movement.mu_after,
        sigma: entry.movement.sigma_after,
    }
}

pub(super) fn valid_append(newest_first: &[RatingHistoryRecord], id: &str) -> bool {
    let Some(last) = newest_first.first() else {
        return false;
    };
    let expected = newest_first.get(1).map(after).unwrap_or_default();
    last.match_id == id
        && last.movement.mu_before == expected.mu
        && last.movement.sigma_before == expected.sigma
}

fn latest(entries: &[RatingHistoryRecord]) -> Option<RatingRecord> {
    let last = entries.last()?;
    Some(RatingRecord {
        mu: last.movement.mu_after,
        sigma: last.movement.sigma_after,
        matches_rated: entries.len() as u64,
        last_rated_at: last.played_at.clone(),
    })
}

pub(super) async fn history_changed(
    store: &impl ReplayStore,
    uid: &str,
    ladder: &str,
    now: &str,
) -> WorkerResult<()> {
    let current = store.profile(uid, ladder).await?;
    let entries = store.history(uid, ladder).await?;
    let mut expected = PlayerRating::default();
    for entry in &entries {
        if entry.movement.mu_before != expected.mu || entry.movement.sigma_before != expected.sigma
        {
            // A new history write continues the chain. If we lose a race
            // the caller leaves this message on SQS for redelivery.
            return repair_match(store, &entry.match_id, now).await;
        }
        expected = after(entry);
    }
    // A withdrawal of the final match has no successor to update.
    let corrected = latest(&entries);
    if corrected != current {
        store
            .replace_profile(uid, ladder, current.as_ref(), corrected.as_ref())
            .await?;
    }
    Ok(())
}

pub(super) async fn repair_match(
    store: &impl ReplayStore,
    id: &str,
    now: &str,
) -> WorkerResult<()> {
    let Some(agg) = store.get_match(id).await? else {
        return Ok(());
    };
    // The meta handler owns missing/withdrawn rows. Never resurrect them
    // from an older history event.
    let Ok(game) = rateable(&agg.match_, &agg.players) else {
        return Ok(());
    };
    let ladder = game.ladder.as_str();
    let stored = store.list_rating_contributions(id).await?;
    let mut base = RatingTable::new();
    let mut snapshots = HashMap::new();
    for uid in game.user_ids() {
        let current = store.profile(&uid, ladder).await?;
        let mut history = store.history(&uid, ladder).await?;
        // Remove the old position first, especially for a reschedule.
        history.retain(|e| e.match_id != id);
        let index = history.partition_point(|e| {
            (e.played_at.as_str(), e.match_id.as_str()) < (game.played_at.as_str(), id)
        });
        let before = history[..index].last().map(after).unwrap_or_default();
        base.insert(uid.clone(), before);
        // Keep only the final movement and count for the profile write.
        // The next history event will repair any stale successors.
        let successor = (index < history.len()).then(|| latest(&history).unwrap());
        snapshots.insert(uid, (current, successor, history.len() as u64 + 1));
    }
    let updates = rate_match(&game.participants, game.winner_side_id.as_deref(), &base)
        .map_err(|e| WorkerError::Invariant(format!("cannot replay {id}: {e}")))?;
    for update in updates {
        let uid = &update.competitor_id;
        let Some(previous) = stored.iter().find(|c| c.user_id == *uid) else {
            continue;
        };
        let next = contribution_for(&update, &game, now);
        if previous.has_same_effect_as(&next) {
            continue;
        }
        let (current, successor, count) =
            snapshots.remove(uid).expect("one update per participant");
        let mut rating = successor.unwrap_or_else(|| RatingRecord {
            mu: update.after.mu,
            sigma: update.after.sigma,
            last_rated_at: game.played_at.clone(),
            matches_rated: count,
        });
        rating.matches_rated = count;
        store
            .apply_rating_contribution(id, &next, Some(previous), &rating, current.as_ref())
            .await?;
    }
    Ok(())
}
