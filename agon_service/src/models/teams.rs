use crate::team::{TeamListItem, TeamMember};
use poem_openapi::Object;

/// One page of teams (my teams / search). `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct TeamPage {
    pub(crate) items: Vec<TeamListItem>,
    pub(crate) next_cursor: Option<String>,
}

/// One page of a team's members (`GET /teams/{team_id}/members`).
/// `next_cursor` absent => end.
#[derive(Object)]
pub(crate) struct TeamMemberPage {
    pub(crate) items: Vec<TeamMember>,
    pub(crate) next_cursor: Option<String>,
}
