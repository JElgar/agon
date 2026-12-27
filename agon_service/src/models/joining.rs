use poem_openapi::Object;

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
