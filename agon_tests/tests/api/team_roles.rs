use crate::support::assertions::{
    assert_bad_request, assert_forbidden, assert_not_found, assert_status_with_content,
};
use crate::support::auth::new_user;
use crate::support::teams::{all_team_members, member_ids, membership_id_for};
use agon_client::ApiCall;
use agon_client::models;

#[tokio::test]
async fn patch_team_updates_name() {
    let (config, _user) = new_user().await;
    let team = config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Before".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    let updated = config
        .api()
        .update_team(
            &team.id,
            &models::UpdateTeamInput {
                name: Some("After".to_string()),
                logo_asset_id: None,
            },
        )
        .result()
        .await
        .expect("patch team");
    assert_eq!(updated.name, "After");
}

/// The full permission matrix in one pass: a plain member (and a total
/// stranger) is rejected from every management action; an admin — promoted
/// via `PATCH /teams/:id/members/:id`'s role endpoint — can do everything a
/// member can't (rename, add members, invite, remove a member, promote
/// someone else), except delete the team, which stays owner-only.
#[tokio::test]
async fn team_admin_can_manage_but_member_cannot() {
    let (owner_config, _owner) = new_user().await;
    let (admin_config, admin) = new_user().await;
    let (member_config, member) = new_user().await;
    let (stranger_config, _stranger) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Roles FC".to_string(),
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
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![admin.profile.id.clone(), member.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add members");
    let members = all_team_members(&owner_config, &team.id).await;
    let admin_membership_id =
        membership_id_for(&members, &admin.profile.id).expect("admin membership");
    let member_membership_id =
        membership_id_for(&members, &member.profile.id).expect("member membership");

    // The owner promotes the future admin — still just a member so far, so
    // this also covers "owner can change roles".
    owner_config
        .api()
        .update_team_member_role(
            &team.id,
            &admin_membership_id,
            &models::UpdateTeamMemberRoleInput {
                role: models::AssignableTeamRole::Admin,
            },
        )
        .result()
        .await
        .expect("promote to admin");

    let rename_input = || models::UpdateTeamInput {
        name: Some("Hijacked".to_string()),
        logo_asset_id: None,
    };
    let no_invitees = || models::AddInvitationsInput {
        reserve_spot: None,
        invited_user_ids: vec![],
        invited_external_names: vec![],
        side_id: None,
        role: None,
    };

    // A plain member can't manage the team...
    assert_forbidden(
        member_config
            .api()
            .update_team(&team.id, &rename_input())
            .result()
            .await,
    );
    assert_forbidden(
        member_config
            .api()
            .add_team_members(&team.id, &models::AddTeamMembersInput { user_ids: vec![] })
            .result()
            .await,
    );
    assert_forbidden(
        member_config
            .api()
            .add_team_invitations(&team.id, &no_invitees())
            .result()
            .await,
    );
    assert_forbidden(
        member_config
            .api()
            .remove_team_member(&team.id, &member_membership_id)
            .result()
            .await,
    );
    assert_forbidden(
        member_config
            .api()
            .update_team_member_role(
                &team.id,
                &member_membership_id,
                &models::UpdateTeamMemberRoleInput {
                    role: models::AssignableTeamRole::Admin,
                },
            )
            .result()
            .await,
    );
    // ...and neither can a total stranger, not even on the team at all.
    assert_forbidden(
        stranger_config
            .api()
            .update_team(&team.id, &rename_input())
            .result()
            .await,
    );

    // The admin, though, can do everything the owner can except delete.
    let renamed = admin_config
        .api()
        .update_team(
            &team.id,
            &models::UpdateTeamInput {
                name: Some("Renamed by admin".to_string()),
                logo_asset_id: None,
            },
        )
        .result()
        .await
        .expect("admin can rename");
    assert_eq!(renamed.name, "Renamed by admin");

    let (_extra_config, extra) = new_user().await;
    admin_config
        .api()
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![extra.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("admin can add members");

    let invited = admin_config
        .api()
        .add_team_invitations(
            &team.id,
            &models::AddInvitationsInput {
                reserve_spot: None,
                invited_user_ids: vec![],
                invited_external_names: vec!["Guest".to_string()],
                side_id: None,
                role: None,
            },
        )
        .result()
        .await
        .expect("admin can invite");
    assert_eq!(invited.len(), 1);

    let members_now = all_team_members(&admin_config, &team.id).await;
    let extra_membership_id =
        membership_id_for(&members_now, &extra.profile.id).expect("extra's membership");
    admin_config
        .api()
        .update_team_member_role(
            &team.id,
            &extra_membership_id,
            &models::UpdateTeamMemberRoleInput {
                role: models::AssignableTeamRole::Admin,
            },
        )
        .result()
        .await
        .expect("admin can promote someone else");

    admin_config
        .api()
        .remove_team_member(&team.id, &member_membership_id)
        .result()
        .await
        .expect("admin can remove a member");

    // But only the owner may delete the team itself.
    assert_forbidden(admin_config.api().delete_team(&team.id).result().await);
}

/// The team's owner can't be removed, nor have their role changed, by
/// anyone — not an admin, and not even themselves. Deleting the whole team
/// is the only way the owner relationship ever ends (see
/// `only_owner_can_delete_team`); there's no ownership-transfer flow.
#[tokio::test]
async fn team_owner_cannot_be_removed_or_have_their_role_changed() {
    let (owner_config, owner) = new_user().await;
    let (admin_config, admin) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Protected FC".to_string(),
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
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![admin.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add admin candidate");
    let members = all_team_members(&owner_config, &team.id).await;
    let admin_membership_id = membership_id_for(&members, &admin.profile.id).expect("admin id");
    let owner_membership_id = membership_id_for(&members, &owner.profile.id).expect("owner id");
    owner_config
        .api()
        .update_team_member_role(
            &team.id,
            &admin_membership_id,
            &models::UpdateTeamMemberRoleInput {
                role: models::AssignableTeamRole::Admin,
            },
        )
        .result()
        .await
        .expect("promote");

    // Neither the owner themselves nor an admin can remove the owner.
    assert_forbidden(
        owner_config
            .api()
            .remove_team_member(&team.id, &owner_membership_id)
            .result()
            .await,
    );
    assert_forbidden(
        admin_config
            .api()
            .remove_team_member(&team.id, &owner_membership_id)
            .result()
            .await,
    );

    // Nor change the owner's role, from either side.
    let demote = || models::UpdateTeamMemberRoleInput {
        role: models::AssignableTeamRole::Member,
    };
    assert_forbidden(
        owner_config
            .api()
            .update_team_member_role(&team.id, &owner_membership_id, &demote())
            .result()
            .await,
    );
    assert_forbidden(
        admin_config
            .api()
            .update_team_member_role(&team.id, &owner_membership_id, &demote())
            .result()
            .await,
    );

    // The owner is still there, still the owner.
    let members_after = all_team_members(&owner_config, &team.id).await;
    let owner_role = members_after
        .iter()
        .find_map(|m| match &m.member {
            models::Member::UserMember(u) if u.id == owner_membership_id => Some(m.role),
            _ => None,
        })
        .expect("owner still on the roster");
    assert_eq!(owner_role, models::TeamRole::Owner);
}

/// Delete-team is owner-only, and actually removes the team — a 404 on a
/// subsequent `GET` (both the team itself and its member list), not just a
/// 204 that leaves stale data behind.
#[tokio::test]
async fn only_owner_can_delete_team() {
    let (owner_config, _owner) = new_user().await;
    let (admin_config, admin) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Deletable FC".to_string(),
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
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![admin.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add admin candidate");
    let members = all_team_members(&owner_config, &team.id).await;
    let admin_membership_id = membership_id_for(&members, &admin.profile.id).expect("admin id");
    owner_config
        .api()
        .update_team_member_role(
            &team.id,
            &admin_membership_id,
            &models::UpdateTeamMemberRoleInput {
                role: models::AssignableTeamRole::Admin,
            },
        )
        .result()
        .await
        .expect("promote");

    // An admin — who can do everything else — still can't delete the team.
    assert_forbidden(admin_config.api().delete_team(&team.id).result().await);

    // The owner can, and it's actually gone afterward.
    owner_config
        .api()
        .delete_team(&team.id)
        .result()
        .await
        .expect("owner deletes team");
    assert_not_found(owner_config.api().get_team(&team.id).result().await);
    assert_not_found(
        owner_config
            .api()
            .list_team_members(&team.id, None, None)
            .result()
            .await,
    );
}

/// A plain member and an admin can both leave a team on their own; the
/// owner can't — until they transfer ownership away (to an accepted member),
/// at which point they're just an admin and leaving works the same way.
#[tokio::test]
async fn member_and_admin_can_leave_but_owner_must_transfer_first() {
    let (owner_config, owner) = new_user().await;
    let (member_config, member) = new_user().await;
    let (admin_config, admin) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Leavable FC".to_string(),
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
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![member.profile.id.clone(), admin.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add members");
    let members = all_team_members(&owner_config, &team.id).await;
    let admin_membership_id = membership_id_for(&members, &admin.profile.id).expect("admin id");
    let owner_membership_id = membership_id_for(&members, &owner.profile.id).expect("owner id");
    owner_config
        .api()
        .update_team_member_role(
            &team.id,
            &admin_membership_id,
            &models::UpdateTeamMemberRoleInput {
                role: models::AssignableTeamRole::Admin,
            },
        )
        .result()
        .await
        .expect("promote");

    // The plain member leaves on their own — no owner/admin action needed.
    member_config
        .api()
        .leave_team(&team.id)
        .result()
        .await
        .expect("member leaves");
    let after_member_leaves = all_team_members(&owner_config, &team.id).await;
    assert!(!member_ids(&after_member_leaves).contains(&member.profile.id));

    // The owner can't — the server rejects it with a specific reason, and
    // they're still on the roster afterward.
    assert_status_with_content(
        owner_config.api().leave_team(&team.id).result().await,
        reqwest::StatusCode::BAD_REQUEST,
        "transfer ownership",
    );
    let still_owner = all_team_members(&owner_config, &team.id).await;
    assert!(member_ids(&still_owner).contains(&owner.profile.id));

    // Transfer ownership to the admin — roles swap...
    owner_config
        .api()
        .transfer_team_ownership(
            &team.id,
            &models::TransferTeamOwnershipInput {
                member_id: admin_membership_id.clone(),
            },
        )
        .result()
        .await
        .expect("transfer ownership");
    let after_transfer = all_team_members(&owner_config, &team.id).await;
    let new_owner_role = after_transfer
        .iter()
        .find_map(|m| match &m.member {
            models::Member::UserMember(u) if u.id == admin_membership_id => Some(m.role),
            _ => None,
        })
        .expect("former admin still on roster");
    assert_eq!(new_owner_role, models::TeamRole::Owner);
    let former_owner_role = after_transfer
        .iter()
        .find_map(|m| match &m.member {
            models::Member::UserMember(u) if u.id == owner_membership_id => Some(m.role),
            _ => None,
        })
        .expect("former owner still on roster");
    assert_eq!(former_owner_role, models::TeamRole::Admin);

    // ...and now the former owner (just an admin) can leave like anyone else.
    owner_config
        .api()
        .leave_team(&team.id)
        .result()
        .await
        .expect("former owner leaves");
    let final_members = all_team_members(&admin_config, &team.id).await;
    assert!(!member_ids(&final_members).contains(&owner.profile.id));
    assert!(member_ids(&final_members).contains(&admin.profile.id));
}

/// Only the owner may transfer ownership, and only to someone who's actually
/// an accepted member — not themselves (a no-op that would just be
/// confusing to allow), and not a still-pending invitee.
#[tokio::test]
async fn transfer_ownership_rejects_non_owner_self_and_pending_targets() {
    let (owner_config, owner) = new_user().await;
    let (admin_config, admin) = new_user().await;
    let (invitee_config, invitee) = new_user().await;
    let _ = invitee_config; // only need their id, never signs in for this test

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Transferable FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![invitee.profile.id.clone()],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team with a pending invite");
    owner_config
        .api()
        .add_team_members(
            &team.id,
            &models::AddTeamMembersInput {
                user_ids: vec![admin.profile.id.clone()],
            },
        )
        .result()
        .await
        .expect("add admin candidate");
    let members = all_team_members(&owner_config, &team.id).await;
    let admin_membership_id = membership_id_for(&members, &admin.profile.id).expect("admin id");
    let owner_membership_id = membership_id_for(&members, &owner.profile.id).expect("owner id");
    let invitee_membership_id =
        membership_id_for(&members, &invitee.profile.id).expect("invitee still pending");
    owner_config
        .api()
        .update_team_member_role(
            &team.id,
            &admin_membership_id,
            &models::UpdateTeamMemberRoleInput {
                role: models::AssignableTeamRole::Admin,
            },
        )
        .result()
        .await
        .expect("promote");

    // A non-owner (even an admin, who can do almost everything else) can't
    // transfer ownership.
    assert_forbidden(
        admin_config
            .api()
            .transfer_team_ownership(
                &team.id,
                &models::TransferTeamOwnershipInput {
                    member_id: admin_membership_id.clone(),
                },
            )
            .result()
            .await,
    );

    // The owner can't "transfer" to themselves.
    assert_bad_request(
        owner_config
            .api()
            .transfer_team_ownership(
                &team.id,
                &models::TransferTeamOwnershipInput {
                    member_id: owner_membership_id.clone(),
                },
            )
            .result()
            .await,
    );

    // Nor to the still-pending invitee — they haven't actually joined yet.
    assert_bad_request(
        owner_config
            .api()
            .transfer_team_ownership(
                &team.id,
                &models::TransferTeamOwnershipInput {
                    member_id: invitee_membership_id,
                },
            )
            .result()
            .await,
    );

    // Ownership never moved through any of that.
    let members_after = all_team_members(&owner_config, &team.id).await;
    let owner_role = members_after
        .iter()
        .find_map(|m| match &m.member {
            models::Member::UserMember(u) if u.id == owner_membership_id => Some(m.role),
            _ => None,
        })
        .expect("owner still on roster");
    assert_eq!(owner_role, models::TeamRole::Owner);
}

/// Leaving a team you're not a member of (or that doesn't exist) is a 404,
/// not a silent success.
#[tokio::test]
async fn leaving_a_team_youre_not_a_member_of_returns_not_found() {
    let (owner_config, _owner) = new_user().await;
    let (stranger_config, _stranger) = new_user().await;

    let team = owner_config
        .api()
        .create_team(&models::CreateTeamInput {
            name: "Not Yours FC".to_string(),
            logo_asset_id: None,
            invited_user_ids: vec![],
            invited_external_names: vec![],
            invited_role: None,
        })
        .result()
        .await
        .expect("create team");

    assert_not_found(stranger_config.api().leave_team(&team.id).result().await);
    assert_not_found(
        stranger_config
            .api()
            .leave_team("no-such-team")
            .result()
            .await,
    );
}
