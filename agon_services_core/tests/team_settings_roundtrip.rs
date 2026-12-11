//! Team settings against DynamoDB Local: a team's `sports` and
//! `members_join_default` round-trip through create and update, and a sport
//! the team plays is appended to its list once (`Dao::add_team_sport`).
//!
//! Skipped unless `AWS_ENDPOINT_URL` is set (see `common::local_env`), so it
//! never touches a real table:
//!
//! ```text
//! docker compose up -d dynamodb-local dynamodb-local-init
//! AWS_ENDPOINT_URL=http://localhost:8002 AWS_REGION=eu-west-1 AWS_ACCESS_KEY_ID=local \
//!   AWS_SECRET_ACCESS_KEY=localsecret cargo test -p agon_services_core --test team_settings_roundtrip
//! ```

mod common;

use agon_services_core::dao::DaoError;
use agon_services_core::dao::records::{TeamMemberRecord, TeamRecord};
use common::{TestEnv, local_env};

const T0: &str = "2026-11-20T10:00:00.000Z";

fn team(id: &str) -> TeamRecord {
    TeamRecord {
        id: id.into(),
        name: "Reds".into(),
        logo_url: None,
        invite_token: None,
        follower_count: 0,
        created_at: T0.into(),
        colour: None,
        tournament_id: None,
        sports: vec!["cricket".into(), "football".into()],
        members_join_default: true,
    }
}

fn owner(team_id: &str, user_id: &str) -> TeamMemberRecord {
    TeamMemberRecord {
        team_id: team_id.into(),
        membership_id: format!("{team_id}-owner"),
        user_id: Some(user_id.into()),
        display_name: None,
        role: "owner".into(),
        invitation: None,
        created_at: T0.into(),
    }
}

#[tokio::test]
async fn team_settings_round_trip() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        eprintln!("AWS_ENDPOINT_URL unset; skipping");
        return;
    };
    let run = rand::random::<u32>();
    let team_id = format!("tset_{run}");
    dao.create_team(&team(&team_id), &owner(&team_id, &format!("u_{run}")))
        .await
        .unwrap();

    let meta = dao.get_team_meta(&team_id).await.unwrap().unwrap();
    assert_eq!(meta.sports, vec!["cricket", "football"]);
    assert!(meta.members_join_default);

    // Untouched by an update that names neither.
    dao.update_team(&team_id, Some("Crimson"), None, None, None)
        .await
        .unwrap();
    let meta = dao.get_team_meta(&team_id).await.unwrap().unwrap();
    assert_eq!(meta.name, "Crimson");
    assert_eq!(meta.sports, vec!["cricket", "football"]);
    assert!(meta.members_join_default);

    // Replaced (order kept) and turned off.
    let sports = vec!["football".to_string(), "netball".to_string()];
    dao.update_team(&team_id, None, None, Some(&sports), Some(false))
        .await
        .unwrap();
    let meta = dao.get_team_meta(&team_id).await.unwrap().unwrap();
    assert_eq!(meta.sports, sports);
    assert!(!meta.members_join_default);

    // Cleared: read back as an empty list, the same as a team that never set
    // one (an older team, with neither attribute stored).
    dao.update_team(&team_id, None, None, Some(&[]), None)
        .await
        .unwrap();
    let meta = dao.get_team_meta(&team_id).await.unwrap().unwrap();
    assert!(meta.sports.is_empty());

    let legacy_id = format!("tset_legacy_{run}");
    let legacy = TeamRecord {
        sports: Vec::new(),
        members_join_default: false,
        ..team(&legacy_id)
    };
    dao.create_team(&legacy, &owner(&legacy_id, &format!("u_{run}")))
        .await
        .unwrap();
    let meta = dao.get_team_meta(&legacy_id).await.unwrap().unwrap();
    assert!(meta.sports.is_empty());
    assert!(!meta.members_join_default);

    assert!(matches!(
        dao.update_team(&format!("nope_{run}"), None, None, None, Some(true))
            .await,
        Err(DaoError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_played_sport_is_added_once() {
    let Some(TestEnv { dao, .. }) = local_env().await else {
        eprintln!("AWS_ENDPOINT_URL unset; skipping");
        return;
    };
    let run = rand::random::<u32>();

    // A team with sports already set: a new one goes on the end.
    let set = format!("tsport_set_{run}");
    dao.create_team(&team(&set), &owner(&set, &format!("u1_{run}")))
        .await
        .unwrap();
    assert!(dao.add_team_sport(&set, "netball").await.unwrap());
    assert!(
        !dao.add_team_sport(&set, "netball").await.unwrap(),
        "a sport already on the list isn't added again"
    );
    assert!(!dao.add_team_sport(&set, "cricket").await.unwrap());
    let meta = dao.get_team_meta(&set).await.unwrap().unwrap();
    assert_eq!(meta.sports, vec!["cricket", "football", "netball"]);

    // A team with no sports attribute at all (from before this existed).
    let bare = format!("tsport_bare_{run}");
    let mut t = team(&bare);
    t.sports = Vec::new();
    dao.create_team(&t, &owner(&bare, &format!("u2_{run}")))
        .await
        .unwrap();
    assert!(dao.add_team_sport(&bare, "football").await.unwrap());
    let meta = dao.get_team_meta(&bare).await.unwrap().unwrap();
    assert_eq!(meta.sports, vec!["football"]);

    // A team that doesn't exist (a deleted team still on an old match side).
    assert!(
        !dao.add_team_sport(&format!("tsport_gone_{run}"), "football")
            .await
            .unwrap()
    );
    assert!(
        dao.get_team_meta(&format!("tsport_gone_{run}"))
            .await
            .unwrap()
            .is_none()
    );
}
