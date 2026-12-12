use crate::models::GenericPlayerStats;
use poem_openapi::{Enum, Object, Union};
use std::collections::HashMap;

/// Builds `Score`, `MatchType` and `UserStats` from the sport registry
/// (`agon_services_core::for_each_sport!`). Each modeled sport's types are documented
/// in its own `crate::sports::<sport>` module.
macro_rules! define_score_and_match_type {
    (
        modeled: [$( $variant:ident { tag: $tag:literal, key: $key:ident } ),+ $(,)?],
        generic: [$( $gvariant:ident { tag: $gtag:literal, key: $gkey:ident, label: $glabel:literal } ),* $(,)?] $(,)?
    ) => {
        /// Match score. Tagged union so each sport's scoring shape is modelled
        /// explicitly; clients switch on `type` to pick a renderer. New sports
        /// are added to the sport registry (see `agon_services_core::sports`) without
        /// breaking existing clients.
        ///
        /// One type serves three roles for football/cricket: the confirmable result
        /// embedded on `Match.confirmed_score`/`pending_score`, the persisted
        /// live-scoring record, and `GET /matches/:id/score`'s live-poll response —
        /// live or finished, confirmed or not, it's the same shape either way. Every
        /// field beyond the settled headline (goal tally; per-innings totals) is
        /// `Option`: `None` for a bare manually-entered result with no richer detail
        /// behind it, `Some(...)` (possibly containing empty collections) once
        /// there's live or backfilled detail to carry.
        #[derive(Union)]
        #[oai(one_of, discriminator_name = "type")]
        pub(crate) enum Score {
            /// Single number per side: basketball, rugby, and any other sport with no
            /// richer native shape.
            Simple(SimpleScore),
            /// Set-based: tennis, volleyball, badminton.
            Sets(SetsScore),
            $( $variant(<agon_services_core::sports::$key::$variant as crate::sports::Sport>::Score), )+
        }

        /// The sport a match was played in. Determines the expected `Score` shape
        /// (e.g. racket sports use `Score::Sets`, football uses `Score::Football`,
        /// and cricket uses `Score::Cricket`).
        #[derive(Enum)]
        #[oai(rename_all = "snake_case")]
        pub enum MatchType {
            $( $gvariant, )*
            $( $variant, )+
            /// Fallback for sports not yet modelled explicitly.
            Other,
        }

        /// A user's lifetime stats, one field per sport — `None` for a sport
        /// they've never played a confirmed match in. Each modeled sport
        /// carries its own typed detail; generic sports use the common shape.
        #[derive(Object)]
        pub struct UserStats {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::PlayerStats>, )+
            $( pub $gkey: Option<GenericPlayerStats>, )*
            pub other: Option<GenericPlayerStats>,
        }

        /// A sport's own counters summed over a set of matches, for a team
        /// or a player: one field per modeled sport, only the sport asked
        /// about set. Every field is absent for a sport without its own
        /// counters (tennis, badminton, squash, table tennis).
        #[derive(Object, Debug, Clone, PartialEq, Eq, Default)]
        pub struct SportMatchStats {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::MatchStats>, )+
        }

        /// A player's single-match personal bests in one sport: one field per
        /// modeled sport, only the sport asked about set. Every field is absent
        /// for a sport without personal bests.
        #[derive(Object, Default)]
        pub struct SportBests {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::Bests>, )+
        }

        /// A team's scoreline summed over a set of matches, in its sport's
        /// own terms: one field per modeled sport, only the sport asked
        /// about set. Every field is absent for a sport without its own
        /// scoreline yet (tennis, badminton, squash, table tennis).
        #[derive(Object, Debug, Clone, PartialEq, Eq, Default)]
        pub struct SportSideResult {
            $( pub(crate) $key: Option<<agon_services_core::sports::$key::$variant as crate::sports::Sport>::SideResult>, )+
        }
    };
}
agon_services_core::for_each_sport!(define_score_and_match_type);

#[derive(Object)]
pub(crate) struct SimpleScore {
    /// Points per side, keyed by side id — exactly one entry per side, so a
    /// map rather than a `Vec<{side_id, ...}>` list.
    pub(crate) entries: HashMap<String, u32>,
}

#[derive(Object)]
pub(crate) struct SetsScore {
    /// Games won per set per side, keyed by side id. Each side's list is
    /// index-aligned with every other side's — the same index is the same
    /// set (e.g. `["side_a": [6, 4, 7], "side_b": [4, 6, 5]]`).
    pub(crate) entries: HashMap<String, Vec<u32>>,
}

/// The settled result of a match.
#[derive(Object)]
pub struct ConfirmedScore {
    pub(crate) score: Score,
    /// Explicit winner so clients never reverse-engineer the result from sets.
    pub(crate) winner_side_id: Option<String>,
}

/// A score awaiting confirmation. Carries the submission id (so a participant
/// can confirm/dispute exactly this submission) and the per-side confirmation
/// progress so far.
#[derive(Object)]
pub(crate) struct PendingScore {
    pub(crate) submission_id: String,
    pub(crate) score: Score,
    pub(crate) winner_side_id: Option<String>,
    /// Which sides have confirmed so far. A submission becomes the
    /// `confirmed_score` once every side has confirmed.
    pub(crate) confirmations: Vec<ScoreConfirmation>,
}

/// One side's confirmation of a submitted score.
#[derive(Object)]
pub(crate) struct ScoreConfirmation {
    pub(crate) side_id: String,
    /// The player (member id) who confirmed on the side's behalf.
    pub(crate) confirmed_by_player_id: String,
    pub(crate) confirmed_at: chrono::DateTime<chrono::Utc>,
}

/// Status of a single score submission in the history.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum ScoreSubmissionStatus {
    /// Awaiting confirmations.
    Pending,
    /// Every side confirmed — this is (or was) the agreed score.
    Confirmed,
    /// A side disputed it; superseded by a later submission.
    Disputed,
    /// Replaced by a newer submission before being resolved.
    Superseded,
}

/// A historical score submission and the responses it received. Surfaced via the
/// score-history endpoint, not on `Match` (which shows only the resolved
/// confirmed/pending scores).
#[derive(Object)]
pub(crate) struct ScoreSubmission {
    pub(crate) id: String,
    pub(crate) score: Score,
    pub(crate) winner_side_id: Option<String>,
    pub(crate) status: ScoreSubmissionStatus,
    /// Member id of the player who submitted this score.
    pub(crate) submitted_by_player_id: String,
    pub(crate) submitted_at: chrono::DateTime<chrono::Utc>,
    /// Confirm/dispute responses this submission received, in order.
    pub(crate) responses: Vec<ScoreSubmissionResponse>,
}

#[derive(Object)]
pub(crate) struct ScoreSubmissionResponse {
    pub(crate) side_id: String,
    pub(crate) responded_by_player_id: String,
    pub(crate) response: ScoreResponseKind,
    pub(crate) responded_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Enum, Debug)]
#[oai(rename_all = "snake_case")]
pub(crate) enum ScoreResponseKind {
    Confirm,
    Dispute,
}

/// Confirm or dispute a specific score submission. Targeting a submission id
/// (rather than "the current score") prevents responding to a score that has
/// since been replaced.
#[derive(Object)]
pub(crate) struct RespondToScoreInput {
    pub(crate) response: ScoreResponseKind,
}
