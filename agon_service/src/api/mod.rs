//! HTTP route registration. Each module owns an OpenAPI implementation.
//! Group related endpoints in tuples to stay within Poem's tuple arity.

use poem_openapi::OpenApi;

mod comments;
mod devices;
mod feed;
mod follows;
mod health;
mod invitations;
mod join_links;
mod join_requests;
mod live;
mod match_roles;
pub(crate) mod matches;
mod metrics;
mod notifications;
mod open_join;
mod scores;
mod series;
mod start_tournament;
mod teams;
mod tournament_entries;
mod tournament_joining;
mod tournaments;
mod uploads;
mod users;
mod waitlist;

pub(crate) fn routes() -> impl OpenApi {
    (
        (
            health::HealthApi,
            users::UsersApi,
            uploads::UploadsApi,
            feed::FeedApi,
            matches::MatchesApi,
            series::SeriesApi,
        ),
        (
            tournaments::TournamentsApi,
            tournament_entries::TournamentEntriesApi,
            tournament_joining::TournamentJoiningApi,
            start_tournament::StartTournamentApi,
        ),
        (
            live::LiveApi,
            metrics::MetricsApi,
            scores::ScoresApi,
            comments::CommentsApi,
            teams::TeamsApi,
        ),
        (
            invitations::InvitationsApi,
            join_links::JoinLinksApi,
            match_roles::MatchRolesApi,
            open_join::OpenJoinApi,
            join_requests::JoinRequestsApi,
            waitlist::WaitlistApi,
        ),
        (
            notifications::NotificationsApi,
            devices::DevicesApi,
            follows::FollowsApi,
        ),
        crate::admin::AdminApi,
        crate::youtube::YoutubeApi,
        crate::team_stats::TeamStatsApi,
        crate::user_stats::UserStatsApi,
    )
}

// Poem can serve methods registered by different APIs for the same path,
// but its serialized schema can silently retain only the last group.
#[test]
fn generated_spec_includes_every_registered_operation() {
    fn check<T: OpenApi>(api: T) {
        let raw = poem_openapi::OpenApiService::new(api, "Agon API", "1.0").spec();
        let spec: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let mut ids = std::collections::HashSet::new();
        for path in T::meta().into_iter().flat_map(|group| group.paths) {
            for operation in path.operations {
                let verb = operation.method.as_str().to_ascii_lowercase();
                assert!(
                    spec["paths"][&path.path][&verb].is_object(),
                    "missing {} {} from schema. Keep methods sharing a path in the same OpenApi impl",
                    operation.method,
                    path.path,
                );
                let id = spec["paths"][&path.path][&verb]["operationId"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| panic!("missing operation_id on {verb} {}", path.path));
                assert!(ids.insert(id), "duplicate operation_id {id}");
            }
        }
    }
    check(routes());
}
