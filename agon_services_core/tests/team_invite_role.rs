mod common;

use agon_services_core::dao::records::{
    EmbeddedInvitationRecord, InvitationContextRecord, InvitationKindRecord, InvitationRecord,
    TeamMemberRecord, TeamRecord,
};
use common::{TestEnv, local_env};

#[tokio::test]
async fn accepting_a_token_assigns_the_role_once() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        return;
    };
    let run = rand::random::<u64>();
    let now = "2026-12-01T00:00:00Z";
    let team = TeamRecord {
        id: format!("team-{run}"),
        name: "United".into(),
        created_at: now.into(),
        logo_url: None,
        invite_token: None,
        follower_count: 0,
        colour: None,
        tournament_id: None,
    };
    let owner = TeamMemberRecord {
        team_id: team.id.clone(),
        membership_id: "owner".into(),
        user_id: Some(format!("owner-{run}")),
        display_name: None,
        role: Some("owner".into()),
        invitation: None,
        created_at: now.into(),
    };
    dao.create_team(&team, &owner).await.unwrap();

    let token = format!("token-{run}");
    let invite = InvitationRecord {
        id: format!("invite-{run}"),
        status: "pending".into(),
        invited_by_user_id: owner.user_id.unwrap(),
        invited_user_id: None,
        invite_token: Some(token.clone()),
        kind: InvitationKindRecord::Token {
            invite_token: token,
        },
        context: InvitationContextRecord::Team {
            team_id: team.id.clone(),
            team_name: team.name.clone(),
            proposed_role: "admin".into(),
        },
        invited_at: now.into(),
        responded_at: None,
        reserve_spot: false,
    };
    let slot = TeamMemberRecord {
        team_id: team.id.clone(),
        membership_id: "guest".into(),
        user_id: None,
        display_name: Some("Guest".into()),
        role: None,
        created_at: now.into(),
        invitation: Some(EmbeddedInvitationRecord {
            id: invite.id.clone(),
            status: invite.status.clone(),
            kind: invite.kind.clone(),
            invited_by_user_id: invite.invited_by_user_id.clone(),
            invited_at: now.into(),
            responded_at: None,
            reserve_spot: false,
        }),
    };
    dao.put_team_member(&team.id, &slot).await.unwrap();
    dao.create_invitation(&invite).await.unwrap();
    let guest = || async {
        dao.get_team(&team.id)
            .await
            .unwrap()
            .unwrap()
            .members
            .into_iter()
            .find(|m| m.membership_id == "guest")
            .unwrap()
    };
    assert_eq!(guest().await.role, None);
    let uid = format!("user-{run}");
    dao.accept_invitation_tx(&invite.id, &uid, now, now)
        .await
        .unwrap();
    let accepted = guest().await;
    assert!(accepted.is_accepted());
    assert_eq!(accepted.user_id.as_deref(), Some(uid.as_str()));
    assert_eq!(accepted.role.as_deref(), Some("admin"));

    dao.update_team_member_role(&team.id, "guest", "member")
        .await
        .unwrap();
    dao.link_accepted_invitation(&invite.id, &uid, now)
        .await
        .unwrap();
    assert_eq!(guest().await.role.as_deref(), Some("member"));
}
