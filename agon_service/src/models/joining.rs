use poem_openapi::{Enum, Object};

/// Why joining/accepting into a match roster was refused — the machine
/// -readable half of `RosterConflict`, so a client can tell "there's no room,
/// offer the waiting list" apart from "you're already in" without matching on
/// `message` text.
#[derive(Enum)]
#[oai(rename_all = "snake_case")]
pub(crate) enum RosterConflictKind {
    /// The caller is already on this match's roster (or the invitation was
    /// already accepted/declined).
    AlreadyOnRoster,
    /// The targeted side has no room. `POST /matches/:match_id/waitlist/join`
    /// queues for it instead.
    SideFull,
    /// The match's derived overall cap has no room. `POST
    /// /matches/:match_id/waitlist/join` queues for it instead.
    MatchFull,
}

/// Typed 409 body for a roster join/accept conflict — see
/// `RosterConflictKind`.
#[derive(Object)]
pub(crate) struct RosterConflict {
    pub(crate) kind: RosterConflictKind,
    pub(crate) message: String,
}

impl RosterConflict {
    pub(crate) fn already_on_roster(message: impl Into<String>) -> Self {
        Self {
            kind: RosterConflictKind::AlreadyOnRoster,
            message: message.into(),
        }
    }
}

/// A person waiting for a spot on a match/side — see
/// `dao::records::MatchWaitlistEntryRecord`. Deliberately lighter than
/// `MatchPlayer`: a waitlist entry is always a real account (only an
/// authenticated caller can join one), so there's no external-member case to
/// carry.
#[derive(Object)]
pub(crate) struct WaitlistEntry {
    pub(crate) user_id: String,
    pub(crate) name: String,
    pub(crate) avatar_url: Option<String>,
    /// The side they're waiting for; `None` = waiting for any/unassigned spot.
    pub(crate) side_id: Option<String>,
    pub(crate) waitlisted_at: chrono::DateTime<chrono::Utc>,
    /// This entry's 1-based place in the queue — for the side it's waiting
    /// for if it named one, otherwise across the whole match. Longest-waiting
    /// first. Informational only: moving someone in is always a manual admin
    /// pick, never automatic promotion by position.
    pub(crate) position: u32,
}
