use poem_openapi::{Enum, Object, Union};

/// Where a team invite stands.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub(crate) enum TeamInviteStatus {
    Pending,
    Accepted,
    Declined,
    Cancelled,
}

/// A team invited to play as a match side or to enter a tournament. Sent when
/// whoever adds the team doesn't admin it; any owner or admin of the team
/// accepts or declines it, and the inviter (or another admin of the match or
/// tournament) can cancel it while it's pending.
#[derive(Object)]
pub(crate) struct TeamInvite {
    pub(crate) id: String,
    pub(crate) team_id: String,
    /// The team's name when it was invited.
    pub(crate) team_name: String,
    pub(crate) target: TeamInviteTarget,
    pub(crate) status: TeamInviteStatus,
    pub(crate) invited_by_user_id: String,
    pub(crate) invited_at: chrono::DateTime<chrono::Utc>,
    pub(crate) responded_by_user_id: Option<String>,
    pub(crate) responded_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// What a team is invited to.
#[derive(Union)]
#[oai(one_of, discriminator_name = "type")]
pub(crate) enum TeamInviteTarget {
    MatchSide(TeamInviteMatchSide),
    Tournament(TeamInviteTournament),
}

/// Play as one side of a match.
#[derive(Object)]
pub(crate) struct TeamInviteMatchSide {
    pub(crate) match_id: String,
    /// The match's name when the team was invited.
    pub(crate) match_name: String,
    pub(crate) side_id: String,
}

/// Enter a teams tournament.
#[derive(Object)]
pub(crate) struct TeamInviteTournament {
    pub(crate) tournament_id: String,
    /// The tournament's name when the team was invited.
    pub(crate) tournament_name: String,
    /// The seed the entry gets, for a manually seeded tournament.
    pub(crate) seed: Option<u32>,
}

/// One page of a team's invites.
#[derive(Object)]
pub(crate) struct TeamInvitePage {
    pub(crate) items: Vec<TeamInvite>,
    pub(crate) next_cursor: Option<String>,
}

/// `PUT /matches/{id}/sides/{side_id}/team` input.
#[derive(Object)]
pub(crate) struct SetMatchSideTeamInput {
    pub(crate) team_id: String,
}

/// `POST /tournaments/{id}/teams` input.
#[derive(Object)]
pub(crate) struct AddTournamentTeamInput {
    pub(crate) team_id: String,
    /// Required for a manually seeded tournament.
    pub(crate) seed: Option<u32>,
}

/// What adding a team to a match side or a tournament did.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
#[oai(rename_all = "snake_case")]
pub(crate) enum TeamAddOutcome {
    /// The caller admins the team, so it was added straight away.
    Added,
    /// The caller doesn't admin the team, so its admins were sent an invite.
    Invited,
}

/// What adding a team to a match side or a tournament did.
#[derive(Object)]
pub(crate) struct AddTeamResult {
    pub(crate) outcome: TeamAddOutcome,
    /// The invite sent, when `outcome` is `invited`.
    pub(crate) invite: Option<TeamInvite>,
    /// The tournament entry written, when a team was added to a tournament
    /// straight away.
    pub(crate) entry: Option<crate::models::TournamentEntry>,
}
