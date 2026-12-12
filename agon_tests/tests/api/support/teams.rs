use openapi::apis::configuration::Configuration;
use openapi::apis::default_api::*;
use openapi::models;

/// Every member of a team, across all pages of `GET /teams/:id/members` — a
/// squad in these tests never comes close to one page, but walking pages
/// rather than assuming one keeps this honest as the paginated endpoint it is.
pub(crate) async fn all_team_members(
    config: &Configuration,
    team_id: &str,
) -> Vec<models::TeamMember> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = teams_team_id_members_get(config, team_id, cursor.as_deref(), None)
            .await
            .expect("list team members");
        items.extend(page.items);
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => return items,
        }
    }
}

/// The (linked user id, stable membership id) of each team member that is a
/// linked Agon user. External (unlinked) members have no user id, so they're
/// omitted.
fn member_user_and_membership_ids(members: &[models::TeamMember]) -> Vec<(String, String)> {
    members
        .iter()
        .filter_map(|m| match &*m.member {
            models::Member::User(u) => Some((u.user_id.clone(), u.id.clone())),
            models::Member::External(_) => None,
        })
        .collect()
}

/// The linked user ids of a team's members.
pub(crate) fn member_ids(members: &[models::TeamMember]) -> Vec<String> {
    member_user_and_membership_ids(members)
        .into_iter()
        .map(|(user_id, _)| user_id)
        .collect()
}

/// The stable membership id for a member with the given linked user id.
pub(crate) fn membership_id_for(members: &[models::TeamMember], user_id: &str) -> Option<String> {
    member_user_and_membership_ids(members)
        .into_iter()
        .find(|(uid, _)| uid == user_id)
        .map(|(_, membership_id)| membership_id)
}
