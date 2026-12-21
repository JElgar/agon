//! Sample API payloads.

use crate::membership::{
    AddInvitationsInput, Invitation, InvitationContext, InvitationDetail, InvitationKind,
    InvitationMatchContext, InvitationStatus, MatchPlayerRole, Member, TokenInvitation,
    UserInvitation, UserMember,
};
use crate::models::{
    Asset, AssetStatus, Comment, ConfirmedScore, Location, Match, MatchPlayer, MatchSide,
    MatchSocial, MatchStatus, MatchType, Photo, Score, ScoreResponseKind, ScoreSubmission,
    ScoreSubmissionResponse, ScoreSubmissionStatus, SimpleScore, TeamMemberPage, UploadHeader,
    UploadTarget, User, UserProfile,
};
use crate::notification::{
    CommentNotification, FollowNotification, InvitationAcceptedNotification, LikeNotification,
    MatchInvitationNotification, MatchReminderNotification, Notification, NotificationKind,
    ReplyNotification, ScoreConfirmedNotification, ScoreSubmittedNotification,
    TeamInvitationNotification, TeamMatchJoinableNotification,
};
use crate::team::{Team, TeamListItem, TeamMember, TeamRole};
use crate::{mapping, membership};
use agon_services_core::dao;
use std::collections::HashMap;

/// Builds a mock `Pending` asset with a presigned upload target.
fn mock_pending_asset(id: String, content_type: String) -> Asset {
    Asset {
        id,
        status: AssetStatus::Pending,
        upload: Some(UploadTarget {
            upload_url: String::from("https://storage.example.com/uploads/asset_123?signature=abc"),
            method: String::from("PUT"),
            headers: vec![UploadHeader {
                name: String::from("Content-Type"),
                value: content_type.clone(),
            }],
        }),
        content_type,
        url: None,
    }
}

/// Builds the mock current user (the caller's own view: profile + private email).
fn mock_user() -> User {
    User {
        email: String::from("jamesnelgar@gmail.com"),
        profile: mock_user_profile(String::from("123"), String::from("James Elgar")),
        rating_placements: Vec::new(),
        is_admin: false,
    }
}

/// Builds a mock match comment.
fn mock_comment() -> Comment {
    Comment {
        id: String::from("comment_1"),
        author: Some(mock_user_profile(
            String::from("user_2"),
            String::from("Raj Patel"),
        )),
        text: Some(String::from("Tough match — you fought hard!")),
        created_at: mock_timestamp(),
        edited_at: None,
        parent_id: None,
        reply_count: 2,
        deleted_at: None,
    }
}

/// Builds a mock user profile. Shared across the user/search/follow endpoints
/// until a real DAO is wired in.
fn mock_user_profile(id: String, name: String) -> UserProfile {
    UserProfile {
        id,
        name,
        profile_image: Some(Photo {
            image_url: String::from("https://cdn.example.com/users/avatar.jpg"),
            asset_id: None,
        }),
        stats: mapping::user_stats_from_record(&dao::records::UserStatsRecord {
            tennis: Some(agon_services_core::sports::tennis::TennisStatsRecord {
                common: dao::records::GenericSportStatsRecord {
                    matches_played: 12,
                    wins: 7,
                    draws: 0,
                    losses: 5,
                },
                ..Default::default()
            }),
            ..Default::default()
        }),
        follower_count: 42,
        following_count: 17,
        is_followed_by_me: false,
        ratings: Vec::new(),
    }
}

/// Builds a mock match for the given id. Shared by the feed and get-match
/// endpoints until a real DAO lookup is wired in.
fn mock_match(id: String) -> Match {
    Match {
        id,
        name: String::from("Sunday League 5-a-side"),
        description: String::from("Match at the local astro pitch"),
        match_type: MatchType::Football,
        status: MatchStatus::Completed,
        starts_at: mock_timestamp(),
        location: Some(Location {
            text: String::from("Hackney Marshes, London"),
            latitude: Some(51.5074),
            longitude: Some(-0.1278),
            place_id: None,
            address: None,
        }),
        header_photos: vec![Photo {
            image_url: String::from("https://cdn.example.com/matches/match_123/header.jpg"),
            asset_id: Some(String::from("asset_123")),
        }],
        sides: vec![
            MatchSide {
                id: String::from("side_red"),
                team_id: Some(String::from("team_red")),
                invited_team_id: None,
                name: Some(String::from("Red Team")),
                colour: None,
                team_logo: None,
                team_name: None,
                roster_preview: None,
                player_count: 2,
                max_players: None,
                team_join_enabled: false,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                side_admin_user_ids: Vec::new(),
            },
            MatchSide {
                id: String::from("side_blue"),
                team_id: Some(String::from("team_blue")),
                invited_team_id: None,
                name: Some(String::from("Blue Team")),
                colour: None,
                team_logo: None,
                team_name: None,
                roster_preview: None,
                player_count: 1,
                max_players: None,
                team_join_enabled: false,
                open_join_enabled: false,
                open_join: None,
                max_open_spots: None,
                open_joined_count: 0,
                side_admin_user_ids: Vec::new(),
            },
        ],
        players: vec![
            MatchPlayer {
                member: Member::User(UserMember {
                    id: String::from("player_red_1"),
                    user_id: String::from("user_1"),
                    invitation: None,
                    name: String::from("Alex Kim"),
                    avatar_url: None,
                }),
                side_id: Some(String::from("side_red")),
                is_member_of_team: Some(true),
                role: MatchPlayerRole::Owner,
            },
            MatchPlayer {
                member: Member::User(UserMember {
                    id: String::from("player_red_2"),
                    user_id: String::from("user_2"),
                    invitation: None,
                    name: String::from("Jordan Lee"),
                    avatar_url: None,
                }),
                side_id: Some(String::from("side_red")),
                is_member_of_team: Some(true),
                role: MatchPlayerRole::Player,
            },
            MatchPlayer {
                member: Member::User(UserMember {
                    id: String::from("player_blue_1"),
                    user_id: String::from("user_3"),
                    invitation: None,
                    name: String::from("Sam Rivera"),
                    avatar_url: None,
                }),
                side_id: Some(String::from("side_blue")),
                is_member_of_team: Some(true),
                role: MatchPlayerRole::Player,
            },
        ],
        confirmed_score: Some(ConfirmedScore {
            score: Score::Simple(SimpleScore {
                entries: HashMap::from([
                    (String::from("side_red"), 3),
                    (String::from("side_blue"), 1),
                ]),
            }),
            winner_side_id: Some(String::from("side_red")),
        }),
        pending_score: None,
        social: MatchSocial {
            like_count: 3,
            comment_count: 2,
            i_liked: false,
        },
        format: None,
        allow_unassigned: true,
        viewer_role: Some(MatchPlayerRole::Owner),
        viewer_team_join_side_ids: None,
        open_join: None,
        series_id: None,
        tournament: None,
        ranked: true,
        rating_ladder: Some(String::from("football")),
        viewer_rating_delta: None,
    }
}

/// A fixed timestamp for mock data (Date::now is unavailable in this context
/// and mocks don't need a real clock).
fn mock_timestamp() -> chrono::DateTime<chrono::Utc> {
    "2026-06-01T10:00:00Z"
        .parse::<chrono::DateTime<chrono::Utc>>()
        .unwrap()
}

// Recurring-series occurrence-date arithmetic (`occurrence_date`,
// `occurrence_starts_at`, `count_occurrences_through`) lives in
// `agon_services_core::series` — shared with `agon_worker`'s `materialize_series`
// workflow so the two can never compute "the next occurrence" differently.

// Device-pairing codes are generated by the device itself now (Monkey C,
// on the watch — see docs/garmin-live-scoring.md), not minted here; the
// server never sees one until it's confirmed. A 6-character, 32-symbol
// alphabet dropping visually ambiguous characters (`0`/`O`, `1`/`I`/`L`)
// is still the scheme to match on that side.

/// A mock confirmed score submission with one confirm response.
fn mock_score_submission() -> ScoreSubmission {
    ScoreSubmission {
        id: String::from("submission_1"),
        score: Score::Simple(SimpleScore {
            entries: HashMap::from([
                (String::from("side_red"), 3),
                (String::from("side_blue"), 1),
            ]),
        }),
        winner_side_id: Some(String::from("side_red")),
        status: ScoreSubmissionStatus::Confirmed,
        submitted_by_player_id: String::from("player_red_1"),
        submitted_at: mock_timestamp(),
        responses: vec![ScoreSubmissionResponse {
            side_id: String::from("side_blue"),
            responded_by_player_id: String::from("player_blue_1"),
            response: ScoreResponseKind::Confirm,
            responded_at: mock_timestamp(),
        }],
    }
}

/// Builds one pending invitation per invitee in an AddInvitationsInput: a
/// user-invitation per user id, a token-invitation per external name. All are
/// attributed to `invited_by_user_id` (the caller who sent them).
fn mock_invitations_for_input(
    input: &AddInvitationsInput,
    invited_by_user_id: &str,
) -> Vec<Invitation> {
    let reserve_spot = input.reserve_spot.unwrap_or(false);
    let mut invitations = Vec::new();
    for (i, user_id) in input.invited_user_ids.iter().enumerate() {
        invitations.push(Invitation {
            id: format!("inv_user_{i}"),
            status: InvitationStatus::Pending,
            invited_by_user_id: invited_by_user_id.to_string(),
            invited_at: mock_timestamp(),
            responded_at: None,
            kind: InvitationKind::User(UserInvitation {
                invited_user_id: user_id.clone(),
            }),
            reserve_spot,
        });
    }
    for (i, _name) in input.invited_external_names.iter().enumerate() {
        invitations.push(Invitation {
            id: format!("inv_external_{i}"),
            status: InvitationStatus::Pending,
            invited_by_user_id: invited_by_user_id.to_string(),
            invited_at: mock_timestamp(),
            responded_at: None,
            kind: InvitationKind::Token(TokenInvitation {
                invite_token: format!("token_{i}"),
            }),
            reserve_spot,
        });
    }
    invitations
}

/// A mock pending user-invitation with the given id.
fn mock_user_invitation(id: String) -> Invitation {
    Invitation {
        id,
        status: InvitationStatus::Pending,
        invited_by_user_id: String::from("user_1"),
        invited_at: mock_timestamp(),
        responded_at: None,
        kind: InvitationKind::User(UserInvitation {
            invited_user_id: String::from("user_2"),
        }),
        reserve_spot: false,
    }
}

/// A mock standalone invitation with its context, for the inbox / fetch-by-id.
fn mock_invitation_detail() -> InvitationDetail {
    InvitationDetail {
        invitation: mock_user_invitation(String::from("inv_user_0")),
        context: InvitationContext::Match(InvitationMatchContext {
            match_id: String::from("match_123"),
            match_name: String::from("Sunday League 5-a-side"),
            ranked: true,
            rating_ladder: Some(String::from("football")),
        }),
    }
}

/// Builds a mock notification of each kind.
fn mock_notifications() -> Vec<Notification> {
    let actor = |id: &str, name: &str| mock_user_profile(String::from(id), String::from(name));
    vec![
        Notification {
            id: String::from("notif_1"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::MatchInvitation(MatchInvitationNotification {
                inviter: actor("user_2", "Raj Patel"),
                invitation_id: String::from("inv_abc"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
                status: InvitationStatus::Pending,
            }),
        },
        Notification {
            id: String::from("notif_team_inv"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::TeamInvitation(TeamInvitationNotification {
                inviter: actor("user_5", "Tom Brennan"),
                invitation_id: String::from("inv_team_xyz"),
                team_id: String::from("team_kent"),
                team_name: String::from("Kent"),
                status: InvitationStatus::Pending,
            }),
        },
        Notification {
            id: String::from("notif_accepted"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::InvitationAccepted(InvitationAcceptedNotification {
                accepted_by: actor("user_3", "Alex Morgan"),
                invitation_id: String::from("inv_abc"),
                context: InvitationContext::Match(InvitationMatchContext {
                    match_id: String::from("match_123"),
                    match_name: String::from("Tennis vs Raj"),
                    ranked: false,
                    rating_ladder: None,
                }),
            }),
        },
        Notification {
            id: String::from("notif_2"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::Follow(FollowNotification {
                follower: actor("user_1", "Sofia Lindqvist"),
            }),
        },
        Notification {
            id: String::from("notif_3"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::Like(LikeNotification {
                liked_by: actor("user_3", "Alex Morgan"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
            }),
        },
        Notification {
            id: String::from("notif_4"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::Comment(CommentNotification {
                commenter: actor("user_4", "Priya Shah"),
                match_id: String::from("match_123"),
                comment_id: String::from("comment_9"),
                preview: String::from("Good game, rematch soon?"),
            }),
        },
        Notification {
            id: String::from("notif_reply"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::Reply(ReplyNotification {
                replier: actor("user_2", "Raj Patel"),
                match_id: String::from("match_123"),
                comment_id: String::from("comment_10"),
                parent_comment_id: String::from("comment_9"),
                preview: String::from("Definitely, next week?"),
            }),
        },
        Notification {
            id: String::from("notif_score_submitted"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::ScoreSubmitted(ScoreSubmittedNotification {
                submitted_by: actor("user_2", "Raj Patel"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
                submission_id: String::from("sub_abc"),
                needs_confirmation: true,
            }),
        },
        Notification {
            id: String::from("notif_score_confirmed"),
            is_read: true,
            created_at: mock_timestamp(),
            kind: NotificationKind::ScoreConfirmed(ScoreConfirmedNotification {
                confirmed_by: actor("user_3", "Alex Morgan"),
                match_id: String::from("match_123"),
                match_name: String::from("Tennis vs Raj"),
                submission_id: String::from("sub_abc"),
            }),
        },
        Notification {
            id: String::from("notif_team_match_joinable"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::TeamMatchJoinable(TeamMatchJoinableNotification {
                organizer: actor("user_2", "Raj Patel"),
                team_id: String::from("team_kent"),
                team_name: String::from("Kent"),
                match_id: String::from("match_456"),
                match_name: String::from("Kent vs Surrey"),
            }),
        },
        Notification {
            id: String::from("notif_match_reminder"),
            is_read: false,
            created_at: mock_timestamp(),
            kind: NotificationKind::MatchReminder(MatchReminderNotification {
                organizer: actor("user_2", "Raj Patel"),
                match_id: String::from("match_456"),
                match_name: String::from("Kent vs Surrey"),
                starts_at: mock_timestamp(),
            }),
        },
    ]
}

/// Builds a mock lightweight team list item.
fn mock_team_list_item(id: String, name: String) -> TeamListItem {
    TeamListItem {
        id,
        name,
        logo: None,
        follower_count: 128,
        is_followed_by_me: false,
    }
}

/// Builds a mock team. Shared by the team endpoints until a real DAO is wired in.
fn mock_team(id: String, name: String) -> Team {
    Team {
        id,
        name,
        logo: None,
        invite_token: Some(String::from("team_invite_abc123")),
        follower_count: 128,
        is_followed_by_me: false,
        colour: None,
        tournament_id: None,
    }
}

/// Builds a mock page of team members. Shared by the team endpoints until a
/// real DAO is wired in.
fn mock_team_member_page() -> TeamMemberPage {
    let invited_at = mock_timestamp();

    TeamMemberPage {
        items: vec![
            // An accepted Agon user (the team admin).
            TeamMember {
                member: Member::User(UserMember {
                    id: String::from("membership_1"),
                    user_id: String::from("user_1"),
                    invitation: Some(Invitation {
                        id: String::from("team_inv_1"),
                        status: InvitationStatus::Accepted,
                        invited_by_user_id: String::from("user_1"),
                        invited_at,
                        responded_at: Some(invited_at),
                        kind: InvitationKind::User(UserInvitation {
                            invited_user_id: String::from("user_1"),
                        }),
                        reserve_spot: false,
                    }),
                    name: String::from("Alex Kim"),
                    avatar_url: None,
                }),
                role: TeamRole::Admin,
            },
            // An external invitee who has not yet accepted / linked an account.
            TeamMember {
                member: Member::External(membership::ExternalMember {
                    id: String::from("membership_2"),
                    display_name: String::from("Dave (ringer)"),
                    invitation: Some(Invitation {
                        id: String::from("team_inv_2"),
                        status: InvitationStatus::Pending,
                        invited_by_user_id: String::from("user_1"),
                        invited_at,
                        responded_at: None,
                        kind: InvitationKind::Token(TokenInvitation {
                            invite_token: String::from("team_invite_abc123"),
                        }),
                        reserve_spot: false,
                    }),
                }),
                role: TeamRole::Member,
            },
        ],
        next_cursor: None,
    }
}
