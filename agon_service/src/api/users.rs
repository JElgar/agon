use crate::access::{
    AuthSchema, DeviceTouchCache, require_all, require_uid, touch_device_last_used,
};
use crate::hydrate::hydrate_user_profiles;
use crate::mapping::{
    dao_internal, rating_history_point_from_record, rating_placements_from_record,
    user_profile_from_record,
};
use crate::media::resolve_asset_urls;
use crate::models::{
    CreateUserInput, ErrorMessage, RatingHistoryPage, UpdateUserInput, User, UserProfile,
};
use crate::pagination::{opensearch_internal, page_limit};
use crate::util::{new_id, now_iso};
use agon_core::scope::Scope;
use agon_services_core::dao;
use poem::http::StatusCode;
use poem::web::Data;
use poem::{Error, Result};
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use std::collections::HashMap;
use tracing::info;

#[derive(ApiResponse)]
enum GetUserResponse {
    #[oai(status = 200)]
    User(Json<User>),

    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

#[derive(ApiResponse)]
pub(crate) enum GetUserProfileResponse {
    #[oai(status = 200)]
    User(Json<UserProfile>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateUserResponse {
    #[oai(status = 200)]
    User(Json<User>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateUserResponse {
    #[oai(status = 200)]
    User(Json<User>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
pub(crate) enum SearchUsersResponse {
    #[oai(status = 200)]
    Users(Json<Vec<UserProfile>>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

/// `GET /users/:user_id/ratings/:ladder/history`.
///
/// There is deliberately **no status for a withheld rating** — and none for
/// an unknown user either. An empty page is the answer to "no published
/// rating on this ladder" however that came about: never played it, still in
/// placements, or no such user. A response that fired only while a rating was
/// being withheld would be exactly the hint the withholding exists to
/// prevent, in the same way `User::rating_placements` is kept off other
/// people's profiles.
#[derive(ApiResponse)]
enum GetRatingHistoryResponse {
    #[oai(status = 200)]
    History(Json<RatingHistoryPage>),

    /// `ladder` doesn't name a rating ladder. Ladders are sport tags, and
    /// `other` deliberately has none (see `rating::ladder_for`).
    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

/// A player's public profile, with whether `caller_uid` follows them.
pub(crate) async fn get_user_profile(
    dao: &dao::Dao,
    caller_uid: &str,
    user_id: String,
) -> Result<GetUserProfileResponse> {
    info!("Getting user {user_id}");
    let record = match dao.get_user(&user_id).await.map_err(dao_internal)? {
        Some(r) => r,
        None => {
            return Ok(GetUserProfileResponse::NotFound(PlainText(
                "user not found".into(),
            )));
        }
    };
    let is_followed = if caller_uid == user_id {
        false
    } else {
        dao.is_following_user(caller_uid, &user_id)
            .await
            .map_err(dao_internal)?
    };
    Ok(GetUserProfileResponse::User(Json(
        user_profile_from_record(&record, is_followed),
    )))
}

/// Players whose name matches `query`, with profiles as `viewer_uid` sees them.
pub(crate) async fn search_users(
    dao: &dao::Dao,
    stats: &crate::team_stats::StatsStore,
    viewer_uid: &str,
    query: String,
) -> Result<SearchUsersResponse> {
    info!("Searching users with query: {}", query);

    // Search the OpenSearch users index by name for matching ids, then
    // hydrate full profiles from DynamoDB (the index stores only a few
    // fields). This response is a plain list (no cursor), so we return one
    // page at the default limit. Never matches on email.
    let os = crate::team_stats::store(stats);
    let (ids, _total) = agon_services_core::opensearch::search_users(
        os,
        Some(&query),
        agon_services_core::opensearch::UserSearchFields::Name,
        0,
        page_limit(None),
    )
    .await
    .map_err(opensearch_internal)?;

    let profiles = hydrate_user_profiles(dao, &ids, Some(viewer_uid)).await?;
    Ok(SearchUsersResponse::Users(Json(profiles)))
}

pub(super) struct UsersApi;

#[OpenApi]
impl UsersApi {
    #[oai(path = "/users/me", method = "get")]
    async fn get_current_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<GetUserResponse> {
        // Scoped (not just an unchecked AuthSchema, which is what this
        // handler had before): a paired device needs its own account's
        // internal user id (to then call GET /matches?participant=<id> for
        // its match picker — see docs/garmin-live-scoring.md), and this is
        // the only endpoint that hands that back for "whoever this token
        // belongs to" rather than needing the id already in hand.
        require_all(&jwt_data, &[Scope::LiveScoring])?;
        info!("Getting current user");
        // Resolve sub -> internal id. A caller who hasn't signed up yet maps to
        // nothing → 404 (the existing contract for /users/me).
        let uid = match dao
            .get_user_id_by_sub(&jwt_data.sub)
            .await
            .map_err(dao_internal)?
        {
            Some(id) => id,
            None => {
                return Ok(GetUserResponse::NotFound(Json(ErrorMessage {
                    message: "user not found".into(),
                })));
            }
        };
        touch_device_last_used(dao, device_touch, &jwt_data, &uid).await;
        let record = match dao.get_user(&uid).await.map_err(dao_internal)? {
            Some(r) => r,
            None => {
                return Ok(GetUserResponse::NotFound(Json(ErrorMessage {
                    message: "user not found".into(),
                })));
            }
        };
        // Own profile: not "followed by me".
        let profile = user_profile_from_record(&record, false);
        Ok(GetUserResponse::User(Json(User {
            rating_placements: rating_placements_from_record(&record),
            is_admin: record.is_admin,
            email: record.email,
            profile,
        })))
    }

    #[oai(path = "/users/me", method = "patch")]
    async fn update_current_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<UpdateUserInput>,
    ) -> Result<UpdateUserResponse> {
        info!("Updating current user profile");
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;

        // Resolve an attached asset id to its stored URL (must be Uploaded, owned
        // by the caller, and of `profile_image` purpose). Some(Some(url)) = set
        // image; None = leave as-is.
        let resolved_image: Option<Option<String>> = match &input.profile_image_asset_id {
            Some(asset_id) => {
                let ids = std::slice::from_ref(asset_id);
                match resolve_asset_urls(dao, &uid, "profile_image", ids).await? {
                    Ok(resolved) => Some(resolved.into_iter().next().map(|(_, url)| url)),
                    Err(msg) => {
                        return Ok(UpdateUserResponse::ValidationError(PlainText(msg)));
                    }
                }
            }
            None => None,
        };

        dao.update_user_profile(
            &uid,
            input.name.as_deref(),
            resolved_image.as_ref().map(|o| o.as_deref()),
        )
        .await
        .map_err(|e| match e {
            dao::DaoError::NotFound(_) => {
                Error::from_string("user not found", StatusCode::NOT_FOUND)
            }
            other => dao_internal(other),
        })?;

        // Return the updated profile.
        let record = dao
            .get_user(&uid)
            .await
            .map_err(dao_internal)?
            .ok_or_else(|| Error::from_string("user not found", StatusCode::NOT_FOUND))?;
        let profile = user_profile_from_record(&record, false);
        Ok(UpdateUserResponse::User(Json(User {
            rating_placements: rating_placements_from_record(&record),
            is_admin: record.is_admin,
            email: record.email,
            profile,
        })))
    }

    #[oai(path = "/users/:user_id", method = "get")]
    async fn get_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
    ) -> Result<GetUserProfileResponse> {
        let caller_uid = require_uid(dao, &jwt_data).await?;
        get_user_profile(dao, &caller_uid, user_id).await
    }

    /// A player's rating over time on one ladder, oldest first.
    ///
    /// Read from `USER#<uid>` / `RATING#<ladder>#<played_at>#<matchId>`, which
    /// the rating pipeline has written since it shipped — one item per rated
    /// match, carrying the before and after of both μ and σ. Nothing is
    /// recomputed here except the display scale, and the collection is
    /// time-ordered by its own key, so this handler is a read and a map.
    ///
    /// **Published ratings only, and that is the whole of the
    /// authorization.** A rating in placements is withheld from everybody
    /// including its owner — `UserProfile::ratings` has the argument — so the
    /// test is `published(matches_rated)` on the stored rating and nothing at
    /// all about who is asking. One condition, in one place, on the only
    /// endpoint that serves this collection: the same reason
    /// `published_ratings_from_record` does the filtering for profiles rather
    /// than leaving it to each caller.
    ///
    /// Once published the **whole** path is returned, placement matches
    /// included. The early points have a wide band narrowing as the player
    /// settles, which is the honest shape of a new rating and the most
    /// interesting thing on the chart — not something to trim off.
    ///
    /// Ascending only, with no `from` parameter: `Dao::list_rating_history`
    /// walks forwards because a chart plots left to right and the planned
    /// `RepairRatings` replay walks forwards too, and a client wanting the
    /// recent end can reverse a page it already holds. `from` exists for that
    /// replay and isn't a client concern.
    #[oai(path = "/users/:user_id/ratings/:ladder/history", method = "get")]
    async fn get_rating_history(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
        Path(ladder): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<GetRatingHistoryResponse> {
        require_uid(dao, &jwt_data).await?;
        info!("Getting {user_id} rating history on {ladder}");

        if agon_services_core::rating::ladder_for_tag(&ladder).is_none() {
            return Ok(GetRatingHistoryResponse::ValidationError(PlainText(
                format!("`{ladder}` is not a rating ladder"),
            )));
        }

        // The `ratings` projection rather than `Dao::get_user`: reading a
        // rating should depend on nothing but that attribute's shape (see
        // `Dao::get_ratings`), and nothing else on the profile is wanted here.
        let published = dao
            .get_rating(&user_id, &ladder)
            .await
            .map_err(dao_internal)?
            .is_some_and(|rating| agon_services_core::rating::published(rating.matches_rated));

        // Withheld and absent answer identically — see the response enum.
        if !published {
            return Ok(GetRatingHistoryResponse::History(Json(RatingHistoryPage {
                items: Vec::new(),
                next_cursor: None,
            })));
        }

        let page = dao
            .list_rating_history(
                &user_id,
                &ladder,
                None,
                cursor.as_deref(),
                page_limit(limit),
            )
            .await
            .map_err(dao_internal)?;
        Ok(GetRatingHistoryResponse::History(Json(RatingHistoryPage {
            items: page
                .items
                .iter()
                .map(rating_history_point_from_record)
                .collect(),
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(path = "/users", method = "post")]
    async fn create_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateUserInput>,
    ) -> Result<CreateUserResponse> {
        // A device token has no email claim (see DeviceTokenSigner::mint),
        // so this already fails validation below either way — checked
        // explicitly regardless, for the same reason every other endpoint
        // is closed by default: signup should never be something a paired
        // device's credential can even attempt.
        require_all(&jwt_data, &[])?;
        info!("Creating user");
        let input = input.0;
        // Identity comes entirely from the verified JWT: `sub` is the id, `email`
        // is the trusted email claim. We do NOT accept an email from the body —
        // that would let any authenticated caller sign up as an arbitrary email.
        let email = match jwt_data.email.clone() {
            Some(email) => email,
            None => {
                return Ok(CreateUserResponse::ValidationError(PlainText(
                    "authentication token has no email claim".into(),
                )));
            }
        };
        // The internal id is freshly minted and stable — it is NOT the JWT `sub`.
        // The `sub` is mapped to it via the AUTH# guard so the auth provider can
        // change without rewriting any user-keyed data.
        let record = dao::records::UserRecord {
            id: new_id(),
            email,
            name: input.name,
            profile_image_url: None,
            follower_count: 0,
            following_count: 0,
            unread_count: 0,
            stats: dao::records::UserStatsRecord::default(),
            // A brand-new account has played nothing, so it is rated on no
            // ladder — the same state a profile written before ratings
            // existed deserializes into. Not settable at signup: only the
            // rating pipeline writes `ratings`.
            ratings: HashMap::new(),
            created_at: now_iso(),
            is_admin: false,
        };
        match dao.create_user(&jwt_data.sub, &record).await {
            Ok(()) => {}
            Err(dao::DaoError::Conflict(_)) => {
                return Ok(CreateUserResponse::ValidationError(PlainText(
                    "a user with that email or subject already exists".into(),
                )));
            }
            Err(e) => return Err(dao_internal(e)),
        }
        let profile = user_profile_from_record(&record, false);
        Ok(CreateUserResponse::User(Json(User {
            rating_placements: rating_placements_from_record(&record),
            is_admin: record.is_admin,
            email: record.email,
            profile,
        })))
    }

    #[oai(path = "/users/search", method = "get")]
    async fn search_users(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(stats): Data<&crate::team_stats::StatsStore>,
        AuthSchema(jwt_data): AuthSchema,
        #[oai(name = "q")] Query(query): Query<String>,
    ) -> Result<SearchUsersResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        search_users(dao, stats, &uid, query).await
    }
}
