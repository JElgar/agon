use crate::access::{AuthSchema, require_uid};
use crate::hydrate::hydrate_user_profiles;
use crate::mapping::dao_internal;
use crate::match_rules::tournament_team_refusal;
use crate::models::UserPage;
use crate::pagination::page_limit;
use crate::util::now_iso;
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

/// Result of a follow/unfollow action.
#[derive(ApiResponse)]
enum FollowResponse {
    /// The follow edge now exists (follow) or no longer exists (unfollow).
    #[oai(status = 204)]
    Ok,

    /// The request is not allowed, e.g. following yourself.
    #[oai(status = 400)]
    BadRequest(PlainText<String>),

    /// The user or team being followed was not found.
    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListFollowsResponse {
    #[oai(status = 200)]
    Users(Json<UserPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct FollowsApi;

#[OpenApi]
impl FollowsApi {
    #[oai(
        path = "/users/:user_id/follow",
        method = "post",
        operation_id = "follow_user"
    )]
    async fn follow_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        if uid == user_id {
            return Ok(FollowResponse::BadRequest(PlainText(
                "you can't follow yourself".into(),
            )));
        }
        info!("User {uid} following user {user_id}");
        match dao.follow_user(&uid, &user_id, &now_iso()).await {
            Ok(()) => Ok(FollowResponse::Ok),
            Err(dao::DaoError::Conflict(msg)) => Ok(FollowResponse::NotFound(PlainText(msg))),
            Err(e) => Err(dao_internal(e)),
        }
    }

    #[oai(
        path = "/users/:user_id/follow",
        method = "delete",
        operation_id = "unfollow_user"
    )]
    async fn unfollow_user(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("User {uid} unfollowing user {user_id}");
        dao.unfollow_user(&uid, &user_id)
            .await
            .map_err(dao_internal)?;
        Ok(FollowResponse::Ok)
    }

    #[oai(
        path = "/users/:user_id/followers",
        method = "get",
        operation_id = "list_user_followers"
    )]
    async fn list_user_followers(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListFollowsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Listing followers of user {user_id}");
        let page = dao
            .list_user_followers(&user_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|e| e.follower_id).collect();
        let items = hydrate_user_profiles(dao, &ids, Some(&uid)).await?;
        Ok(ListFollowsResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(
        path = "/users/:user_id/following",
        method = "get",
        operation_id = "list_user_following"
    )]
    async fn list_user_following(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(user_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListFollowsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Listing users that user {user_id} follows");
        let page = dao
            .list_user_following(&user_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|e| e.followee_id).collect();
        let items = hydrate_user_profiles(dao, &ids, Some(&uid)).await?;
        Ok(ListFollowsResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(
        path = "/teams/:team_id/follow",
        method = "post",
        operation_id = "follow_team"
    )]
    async fn follow_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        if let Some(msg) = tournament_team_refusal(dao, &team_id).await? {
            return Ok(FollowResponse::NotFound(PlainText(msg)));
        }
        info!("User {uid} following team {team_id}");
        dao.follow_team(&uid, &team_id, &now_iso())
            .await
            .map_err(dao_internal)?;
        Ok(FollowResponse::Ok)
    }

    #[oai(
        path = "/teams/:team_id/follow",
        method = "delete",
        operation_id = "unfollow_team"
    )]
    async fn unfollow_team(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
    ) -> Result<FollowResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("User {uid} unfollowing team {team_id}");
        dao.unfollow_team(&uid, &team_id)
            .await
            .map_err(dao_internal)?;
        Ok(FollowResponse::Ok)
    }

    #[oai(
        path = "/teams/:team_id/followers",
        method = "get",
        operation_id = "list_team_followers"
    )]
    async fn list_team_followers(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(team_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListFollowsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Listing followers of team {team_id}");
        let page = dao
            .list_team_followers(&team_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|e| e.follower_id).collect();
        let items = hydrate_user_profiles(dao, &ids, Some(&uid)).await?;
        Ok(ListFollowsResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }
}
