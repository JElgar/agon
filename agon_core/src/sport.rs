//! The contract every sport's scoring implements: how live events fold into
//! a score and who won. Plain serde types with no backend dependency, so the
//! same code runs in the API, in the browser (wasm) and in mobile builds.

use chrono::{DateTime, TimeDelta, Utc};

/// One event with the device-clock time it was recorded, which is the
/// authoritative time for the event.
pub type TimedEvent<E> = (DateTime<Utc>, E);

/// How two scorers' records of one moment compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    /// Both recorded the same thing.
    Same,
    /// They saw it differently, such as a point given to different sides.
    Differs,
}

/// How far apart two scorers can record one moment of quick play, where the
/// next point or goal can come within seconds.
pub const QUICK_PLAY: TimeDelta = TimeDelta::seconds(10);

/// How two scorers' records of a point compare, by the side each gave it to.
pub(crate) fn point_overlap(a_side_id: &str, b_side_id: &str, apart: TimeDelta) -> Option<Overlap> {
    (apart <= QUICK_PLAY).then_some(if a_side_id == b_side_id {
        Overlap::Same
    } else {
        Overlap::Differs
    })
}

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

    /// Whether two scorers' events are records of one moment, given that
    /// neither scorer had seen the other's. `apart` is the time between them.
    /// `None` for two separate events.
    fn overlap(a: &Self::LiveEvent, b: &Self::LiveEvent, apart: TimeDelta) -> Option<Overlap>;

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
