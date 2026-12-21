use crate::support::assertions::assert_not_found;
use crate::support::auth::new_user;
use crate::support::matches::match_between;
use crate::support::teams::{all_team_members, member_ids, membership_id_for};
use agon_client::ApiCall;
use agon_client::models;

#[tokio::test]
async fn create_and_get_team() {
    let (config, _user) = new_user().await;

    let team = config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Surrey".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");
    assert_eq!(team.name, "Surrey");

    let fetched = config
        .api()
        .get_team(&team.id)
        .result()
        .await
        .expect("get team");
    assert_eq!(fetched.id, team.id);
    assert_eq!(fetched.name, "Surrey");
    // The owner implicitly follows their own team, and the count is seeded
    // with the meta item rather than bumped by an update beside it — the two
    // operations on one item that DynamoDB refuses, and that broke every
    // `POST /teams` (#250). `follow_and_unfollow_team` relies on this
    // starting at 1.
    assert_eq!(fetched.follower_count, 1);
    // The creator is a member — members are listed separately (paginated),
    // not embedded on the team itself.
    let members = config
        .api()
        .list_team_members(&team.id, None, None)
        .result()
        .await
        .expect("list members");
    assert!(!members.items.is_empty());
}

#[tokio::test]
async fn team_appears_in_my_teams() {
    let (config, _user) = new_user().await;

    let team = config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "My Team".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    let page = config
        .api()
        .list_my_teams(None, None)
        .result()
        .await
        .expect("my teams");
    assert!(page.items.iter().any(|t| t.id == team.id));
}

#[tokio::test]
async fn add_and_remove_team_member() {
    let (config, _owner) = new_user().await;
    let (_other_config, member) = new_user().await;

    let team = config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Roster Test".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    config
        .api()
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![member.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add member");
    let with_member = all_team_members(&config, &team.id).await;
    assert!(member_ids(&with_member).contains(&member.profile.id));

    // Find the membership id for the added user to remove them.
    let member_id = membership_id_for(&with_member, &member.profile.id).expect("membership id");
    config
        .api()
        .remove_team_member(&team.id, &member_id)
        .result()
        .await
        .expect("remove member");
    let after_remove = all_team_members(&config, &team.id).await;
    assert!(!member_ids(&after_remove).contains(&member.profile.id));
}

/// A `User`-kind team member's `name` (and `avatar_url`, when set) is
/// hydrated from their account — `team_member_from_record` is a pure DAO->API
/// mapping with no DB access, so this only holds if the handler routes its
/// result through `hydrate_team_members` first. Covers both the member added
/// at creation (the admin) and one added afterward, so a regression in either
/// path shows up here.
#[tokio::test]
async fn team_members_have_hydrated_names() {
    let (config, owner) = new_user().await;
    let (_member_config, member) = new_user().await;

    let team = config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Hydration FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");
    config
        .api()
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![member.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add member");
    let members = all_team_members(&config, &team.id).await;

    for (user_id, expected_name) in [
        (&owner.profile.id, &owner.profile.name),
        (&member.profile.id, &member.profile.name),
    ] {
        let found = members
            .iter()
            .find_map(|m| match &m.member {
                models::Member::UserMember(u) if &u.user_id == user_id => Some(u),
                _ => None,
            })
            .unwrap_or_else(|| panic!("membership row for {user_id}"));
        assert_eq!(
            &found.name, expected_name,
            "member's name should be hydrated from their account, not left blank"
        );
    }
}

/// `GET /teams/:id/members` actually paginates (not just accepts the params)
/// — the whole point of splitting members out of the embedded `Team.members`
/// this endpoint replaced — and 404s for a team that doesn't exist, same as
/// every other team-scoped endpoint.
#[tokio::test]
async fn list_team_members_paginates() {
    let (config, owner) = new_user().await;
    let (_a_config, member_a) = new_user().await;
    let (_b_config, member_b) = new_user().await;

    let team = config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Paginated FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");
    config
        .api()
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![member_a.profile.id.clone(), member_b.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add members");
    // Creator + 2 added = 3 members total.

    let first_page = config
        .api()
        .list_team_members(&team.id, None, Some(2))
        .result()
        .await
        .expect("first page");
    assert_eq!(first_page.items.len(), 2);
    let cursor = first_page
        .next_cursor
        .expect("a 3rd member remains, so there should be a next page");

    let second_page = config
        .api()
        .list_team_members(&team.id, Some(&cursor), Some(2))
        .result()
        .await
        .expect("second page");
    assert_eq!(second_page.items.len(), 1, "the remaining member");
    assert!(
        second_page.next_cursor.is_none(),
        "no more pages after the 3rd member"
    );

    // Together, both pages cover every member exactly once.
    let all_ids: Vec<String> = member_ids(&first_page.items)
        .into_iter()
        .chain(member_ids(&second_page.items))
        .collect();
    for expected in [owner.profile.id, member_a.profile.id, member_b.profile.id] {
        assert!(
            all_ids.contains(&expected),
            "{expected} should appear exactly once across both pages"
        );
    }

    let missing = config
        .api()
        .list_team_members("no-such-team", None, None)
        .result()
        .await;
    assert_not_found(missing);
}

/// Removing a member that's already gone (or never existed) returns 404 on a
/// real team, rather than silently succeeding with the roster unchanged —
/// membership removal is delete-by-id, not a toggle.
#[tokio::test]
async fn removing_an_already_removed_team_member_returns_not_found() {
    let (config, _owner) = new_user().await;
    let (_other_config, member) = new_user().await;

    let team = config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Roster Test".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    config
        .api()
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![member.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add member");
    let with_member = all_team_members(&config, &team.id).await;
    let member_id = membership_id_for(&with_member, &member.profile.id).expect("membership id");

    config
        .api()
        .remove_team_member(&team.id, &member_id)
        .result()
        .await
        .expect("first remove");

    let response = config
        .api()
        .remove_team_member(&team.id, &member_id)
        .result()
        .await;
    assert_not_found(response);
}

/// Creating a team with `invited_user_ids` bundles in a real invite: the
/// invitee gets a pending roster slot (shows up on the team immediately) *and*
/// a standalone invitation they can find in their inbox and accept — at which
/// point the roster slot flips to accepted. This is the path that used to be
/// a no-op (`add_team_invitations`' deferred TODO): a team invitation created
/// no roster entry, so acceptance had nothing to link and would 404.
#[tokio::test]
async fn team_created_with_initial_invite_can_be_accepted() {
    let (owner_config, owner) = new_user().await;
    let (invitee_config, invitee) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Founders FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![invitee.profile.id.clone()],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team with initial invite");

    // The invitee already has a roster slot, pending — members are listed
    // separately (paginated), not embedded on the team itself.
    let initial_members = all_team_members(&owner_config, &team.id).await;
    assert!(
        member_ids(&initial_members).contains(&invitee.profile.id),
        "invitee should appear on the team roster immediately, pending acceptance"
    );
    // The creator is the only accepted (non-invited) member so far.
    assert!(member_ids(&initial_members).contains(&owner.profile.id));

    // ...and a standalone invitation in their inbox.
    let inbox = invitee_config
        .api()
        .list_my_invitations(None, None, None)
        .result()
        .await
        .expect("inbox");
    let detail = inbox
        .items
        .iter()
        .find(|i| {
            matches!(&i.context,
            models::InvitationContext::TeamContext(ctx) if ctx.team_id == team.id)
        })
        .expect("team invitation in inbox");

    // Accepting it succeeds (this used to 404 — no roster entry to link).
    let responded = invitee_config
        .api()
        .respond_to_invitation(
            &detail.invitation.id,
            &models::RespondToInvitationInput {
                response: models::InvitationResponse::Accepted,
                side_id: None,
            },
        )
        .result()
        .await
        .expect("accept team invitation");
    assert!(matches!(
        responded.status,
        models::InvitationStatus::Accepted
    ));

    // The team now shows the invitee as a full (accepted) member.
    let updated_members = all_team_members(&owner_config, &team.id).await;
    let membership_id =
        membership_id_for(&updated_members, &invitee.profile.id).expect("invitee still on roster");
    let member = updated_members
        .iter()
        .find(|m| match &m.member {
            models::Member::UserMember(u) => u.id == membership_id,
            models::Member::ExternalMember(_) => false,
        })
        .expect("invitee's membership row");
    match &member.member {
        models::Member::UserMember(u) => {
            let invitation = u
                .invitation
                .as_ref()
                .expect("membership carries invitation");
            assert!(matches!(
                invitation.status,
                models::InvitationStatus::Accepted
            ));
        }
        models::Member::ExternalMember(_) => panic!("expected a linked user member"),
    }
}

/// `CreateTeamInput.invited_role` sets the role every bundled invitee lands
/// with — checked before acceptance, since `build_invited_team_member`
/// stamps it onto the pending roster slot immediately, not just onto the
/// membership once accepted. Covers both a user invitee and an external
/// (token) one, since only one of those is ever linked to a real account.
#[tokio::test]
async fn initial_invitees_land_with_the_requested_role() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Admins FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![invitee.profile.id.clone()],
            invited_external_names: vec!["Guest Coach".to_string()],
            invited_role: Some(models::AssignableTeamRole::Admin),
        })
        .result()
        .await
        .expect("create team with admin invites");

    let members = all_team_members(&owner_config, &team.id).await;
    let invitee_role = members
        .iter()
        .find_map(|m| match &m.member {
            models::Member::UserMember(u) if u.user_id == invitee.profile.id => Some(m.role),
            _ => None,
        })
        .expect("user invitee on roster");
    assert_eq!(invitee_role, models::TeamRole::Admin);
    let external_role = members
        .iter()
        .find_map(|m| match &m.member {
            models::Member::ExternalMember(e) if e.display_name == "Guest Coach" => Some(m.role),
            _ => None,
        })
        .expect("external invitee on roster");
    assert_eq!(external_role, models::TeamRole::Admin);
}

/// Same as above but via the standalone `POST /teams/:id/invitations`
/// endpoint — `AddInvitationsInput.role`, the shared invite input's
/// team-only field (mirroring `side_id`'s match-only one).
#[tokio::test]
async fn invitations_endpoint_honors_requested_role() {
    let (owner_config, _owner) = new_user().await;
    let (_invitee_config, invitee) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Later Admins FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    owner_config
        .api()
        .add_team_invitations(
            &team.id,
            &models::AddInvitationsInput {
                reserve_spot: None,
                invited_user_ids: vec![invitee.profile.id.clone()],
                invited_external_names: vec![],
                side_id: None,
                role: Some(models::AssignableTeamRole::Admin),
            },
        )
        .result()
        .await
        .expect("invite as admin");

    let members = all_team_members(&owner_config, &team.id).await;
    let role = members
        .iter()
        .find_map(|m| match &m.member {
            models::Member::UserMember(u) if u.user_id == invitee.profile.id => Some(m.role),
            _ => None,
        })
        .expect("invitee on roster");
    assert_eq!(role, models::TeamRole::Admin);
}

/// A total stranger — not a member, not invited, nothing — can still view a
/// team and its roster: `GET /teams/:id` and `GET /teams/:id/members` carry
/// no permission check (see `get_team`/`list_team_members`), unlike every
/// management endpoint (`team_admin_can_manage_but_member_cannot` covers
/// those being rejected). Teams are open to view for now, same as a user's
/// own profile.
#[tokio::test]
async fn stranger_can_view_team_and_members_read_only() {
    let (owner_config, owner) = new_user().await;
    let (stranger_config, _stranger) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Open View FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    let seen = stranger_config
        .api()
        .get_team(&team.id)
        .result()
        .await
        .expect("stranger can view the team");
    assert_eq!(seen.name, "Open View FC");

    let members = stranger_config
        .api()
        .list_team_members(&team.id, None, None)
        .result()
        .await
        .expect("stranger can view the roster");
    assert!(member_ids(&members.items).contains(&owner.profile.id));
}

/// When a team is deleted, matches it played keep their `team_id` snapshot
/// (not scrubbed — same "reference outlives the record" shape as
/// `deleted_user_profile` for a deleted account) but the side's resolved
/// `name` falls back to "Deleted team" instead of the team's (now gone) real
/// name, with no logo. Uses a side with no players so the sole-player-name
/// fallback doesn't win over the team's name and mask what we're testing.
#[tokio::test]
async fn deleted_teams_matches_show_deleted_team() {
    let (owner_config, _owner) = new_user().await;
    let (_opponent_config, opponent) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Doomed FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    // Side "a" carries the team id and no players, so the team's name (not a
    // sole player's) is what resolves. Side "b" is a normal opponent side.
    let mut input = match_between("Doomed Match", &[], &[&opponent.profile.id]);
    input.sides[0].team_id = Some(team.id.clone());
    input.sides[0].name = None;
    input.sides[0].colour = None;
    let created = owner_config
        .api()
        .create_match(&input)
        .result()
        .await
        .expect("create match");

    let before = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match before team is deleted");
    let side_before = before
        .sides
        .iter()
        .find(|s| s.team_id.as_deref() == Some(team.id.as_str()))
        .expect("team side");
    assert_eq!(
        side_before.team_name.as_deref(),
        Some(team.name.as_str()),
        "resolves to the team's real name while it still exists"
    );

    owner_config
        .api()
        .delete_team(&team.id)
        .result()
        .await
        .expect("delete team");

    let after = owner_config
        .api()
        .get_match(&created.id)
        .result()
        .await
        .expect("get match after team is deleted");
    let side_after = after
        .sides
        .iter()
        .find(|s| s.id == side_before.id)
        .expect("side is still there");
    // `team_name`/`name` are None once the team is gone — "Deleted team" is a
    // display fallback clients compute themselves, not something the server
    // writes into either field (see MatchSide::name's doc comment).
    assert!(side_after.team_name.is_none());
    assert!(side_after.name.is_none());
    assert_eq!(
        side_after.team_id.as_deref(),
        Some(team.id.as_str()),
        "the team_id snapshot is preserved, not scrubbed"
    );
    assert!(side_after.team_logo.is_none());
}
