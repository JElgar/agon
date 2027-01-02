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

    /// Takes `event`, the last in the log, back off `score`, leaving what
    /// folding the log without it would give. `previous` is the event before
    /// it, if there is one.
    ///
    /// Returns `false` when that can't be worked out from these alone. `score`
    /// is then left as it was, and the caller folds the remaining log instead.
    /// A sport that doesn't reverse events always returns `false`.
    fn revert_event(
        _score: &mut Self::Score,
        _event: &Self::LiveEvent,
        _previous: Option<&Self::LiveEvent>,
        _format: Option<&Self::Format>,
        _side_ids: &[String],
    ) -> bool {
        false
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

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A small seeded random number generator, so a failing match can be
    /// played again.
    pub struct Rng(u64);

    impl Rng {
        pub fn new(seed: u64) -> Self {
            // Never zero, which the generator can't leave.
            Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
        }

        /// A number below `n`.
        pub fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }

        pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[self.below(items.len() as u64) as usize]
        }
    }

    /// Plays `events` and, after each one, checks that reverting it gives
    /// exactly the score from before it. Returns how many were reverted and
    /// how many were left to a full fold.
    pub fn check_reverts<S: Sport>(
        events: &[TimedEvent<S::LiveEvent>],
        format: Option<&S::Format>,
        side_ids: &[String],
    ) -> (usize, usize)
    where
        S::Score: Clone + PartialEq + std::fmt::Debug,
    {
        let (mut reverted, mut refused) = (0, 0);
        let mut score = S::new_score(side_ids);
        for (i, (occurred_at, event)) in events.iter().enumerate() {
            let before = score.clone();
            S::apply_event(&mut score, *occurred_at, event, format);
            let previous = i.checked_sub(1).map(|p| &events[p].1);
            let mut undone = score.clone();
            if S::revert_event(&mut undone, event, previous, format, side_ids) {
                assert_eq!(undone, before, "reverting event {i}");
                reverted += 1;
            } else {
                assert_eq!(undone, score, "refusing event {i} changed the score");
                refused += 1;
            }
        }
        (reverted, refused)
    }
}
