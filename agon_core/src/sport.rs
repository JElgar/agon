//! The contract every sport's scoring implements: how live events fold into
//! a score and who won. Plain serde types with no backend dependency, so the
//! same code runs in the API, in the browser (wasm) and in mobile builds.

use chrono::{DateTime, Utc};

/// One event with the device-clock time it was recorded, which is the
/// authoritative time for the event.
pub type TimedEvent<E> = (DateTime<Utc>, E);

pub trait Sport {
    /// The sport's score.
    type Score;
    /// The sport's match format.
    type Format;
    /// One live-scoring event.
    type LiveEvent;

    /// The score before any live event has been recorded, for a match between
    /// `side_ids`.
    fn new_score(side_ids: &[String]) -> Self::Score;

    /// Folds one live event into `score`. `occurred_at` is the recording
    /// device's clock.
    fn apply_event(
        score: &mut Self::Score,
        occurred_at: DateTime<Utc>,
        event: &Self::LiveEvent,
        format: Option<&Self::Format>,
    );

    /// Folds a whole ordered event log into a score. Appending a single
    /// event uses [`Sport::apply_event`] directly, so both paths share one
    /// fold.
    fn from_events(
        events: &[TimedEvent<Self::LiveEvent>],
        format: Option<&Self::Format>,
        side_ids: &[String],
    ) -> Self::Score {
        let mut score = Self::new_score(side_ids);
        for (occurred_at, event) in events {
            Self::apply_event(&mut score, *occurred_at, event, format);
        }
        score
    }

    /// The winning side, when the score decides one. `side_ids` is the
    /// match's own sides, since a side with nothing scored may be absent
    /// from the score.
    fn winner(score: &Self::Score, side_ids: &[String]) -> Option<String>;
}

/// The side with the higher score, for a two-sided match; `None` for a tie
/// or any other number of sides.
pub fn two_side_winner(side_ids: &[String], score_for: impl Fn(&str) -> i64) -> Option<String> {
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
