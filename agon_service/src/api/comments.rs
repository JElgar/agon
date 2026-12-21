use crate::access::{AuthSchema, require_uid};
use crate::hydrate::{hydrate_comments, hydrate_user_profiles, try_user_profile};
use crate::mapping::{comment_from_record, dao_internal};
use crate::models::{Comment, CommentPage, CreateCommentInput, UpdateCommentInput, UserPage};
use crate::pagination::page_limit;
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

/// Result of liking/unliking a match.
#[derive(ApiResponse)]
enum LikeResponse {
    /// The like now exists (like) or no longer exists (unlike).
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListLikesResponse {
    #[oai(status = 200)]
    Users(Json<UserPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum ListCommentsResponse {
    #[oai(status = 200)]
    Comments(Json<CommentPage>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum CreateCommentResponse {
    #[oai(status = 200)]
    Comment(Json<Comment>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

#[derive(ApiResponse)]
enum UpdateCommentResponse {
    #[oai(status = 200)]
    Comment(Json<Comment>),

    #[oai(status = 400)]
    ValidationError(PlainText<String>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not the comment's author.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

#[derive(ApiResponse)]
enum DeleteCommentResponse {
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),

    /// The caller is not the comment's author.
    #[oai(status = 403)]
    Forbidden(PlainText<String>),
}

pub(super) struct CommentsApi;

#[OpenApi]
impl CommentsApi {
    #[oai(
        path = "/matches/:match_id/likes",
        method = "post",
        operation_id = "like_match"
    )]
    async fn like_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<LikeResponse> {
        info!("Liking match {match_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        // Idempotent create of the caller -> match like edge (bumps like_count).
        dao.like_match(&match_id, &uid, &now_iso())
            .await
            .map_err(dao_internal)?;
        Ok(LikeResponse::Ok)
    }

    #[oai(
        path = "/matches/:match_id/likes",
        method = "delete",
        operation_id = "unlike_match"
    )]
    async fn unlike_match(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<LikeResponse> {
        info!("Unliking match {match_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        // Idempotent removal of the caller -> match like edge.
        dao.unlike_match(&match_id, &uid)
            .await
            .map_err(dao_internal)?;
        Ok(LikeResponse::Ok)
    }

    #[oai(
        path = "/matches/:match_id/likes",
        method = "get",
        operation_id = "list_match_likes"
    )]
    async fn list_match_likes(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListLikesResponse> {
        info!("Listing likes for match {match_id}");
        let page = dao
            .list_match_likes(&match_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let ids: Vec<String> = page.items.into_iter().map(|l| l.user_id).collect();
        let items = hydrate_user_profiles(dao, &ids, None).await?;
        Ok(ListLikesResponse::Users(Json(UserPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(
        path = "/matches/:match_id/comments",
        method = "get",
        operation_id = "list_match_comments"
    )]
    async fn list_match_comments(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListCommentsResponse> {
        info!("Listing comments for match {match_id}");
        let page = dao
            .list_comments(&match_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let items = hydrate_comments(dao, page.items).await?;
        Ok(ListCommentsResponse::Comments(Json(CommentPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(
        path = "/matches/:match_id/comments",
        method = "post",
        operation_id = "create_match_comment"
    )]
    async fn create_match_comment(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<CreateCommentInput>,
    ) -> Result<CreateCommentResponse> {
        info!("Creating comment on match {match_id}");
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;
        if input.text.trim().is_empty() {
            return Ok(CreateCommentResponse::ValidationError(PlainText(
                "comment text must not be empty".into(),
            )));
        }

        let record = dao::records::CommentRecord {
            comment_id: new_id(),
            match_id: match_id.clone(),
            parent_id: input.parent_id.clone(),
            author_user_id: Some(uid.clone()),
            text: Some(input.text),
            created_at: now_iso(),
            edited_at: None,
            deleted_at: None,
            reply_count: 0,
        };

        // A reply targets a top-level comment: validate the parent exists and is
        // itself top-level (no replying to a reply). A top-level comment lives at
        // `COMMENT#<id>`; a reply at `REPLY#<id>`. If the parent id resolves to a
        // reply, it's a (rejected) second-level reply; if it resolves to neither,
        // the parent doesn't exist.
        if let Some(parent_id) = &input.parent_id {
            if dao
                .get_comment(&match_id, parent_id)
                .await
                .map_err(dao_internal)?
                .is_none()
            {
                // Not a top-level comment. Is it a reply (→ 400) or absent (→ 404)?
                if dao
                    .get_reply(&match_id, parent_id)
                    .await
                    .map_err(dao_internal)?
                    .is_some()
                {
                    return Ok(CreateCommentResponse::ValidationError(PlainText(
                        "cannot reply to a reply".into(),
                    )));
                }
                return Ok(CreateCommentResponse::NotFound(PlainText(
                    "parent comment not found".into(),
                )));
            }
            dao.create_reply(&record).await.map_err(dao_internal)?;
        } else {
            dao.create_comment(&record).await.map_err(dao_internal)?;
        }

        // Author is the caller.
        let author = try_user_profile(dao, &uid).await?;
        Ok(CreateCommentResponse::Comment(Json(comment_from_record(
            &record, author,
        ))))
    }

    #[oai(
        path = "/matches/:match_id/comments/:comment_id/replies",
        method = "get",
        operation_id = "list_comment_replies"
    )]
    async fn list_comment_replies(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(comment_id): Path<String>,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListCommentsResponse> {
        info!("Listing replies to comment {comment_id} on match {match_id}");
        let page = dao
            .list_replies(&comment_id, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;
        let items = hydrate_comments(dao, page.items).await?;
        Ok(ListCommentsResponse::Comments(Json(CommentPage {
            items,
            next_cursor: page.next_cursor,
        })))
    }

    #[oai(
        path = "/matches/:match_id/comments/:comment_id",
        method = "patch",
        operation_id = "update_match_comment"
    )]
    async fn update_match_comment(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(comment_id): Path<String>,
        input: Json<UpdateCommentInput>,
    ) -> Result<UpdateCommentResponse> {
        info!("Updating comment {comment_id} on match {match_id}");
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;
        if input.text.trim().is_empty() {
            return Ok(UpdateCommentResponse::ValidationError(PlainText(
                "comment text must not be empty".into(),
            )));
        }

        let existing = match dao
            .get_comment(&match_id, &comment_id)
            .await
            .map_err(dao_internal)?
        {
            Some(c) => c,
            None => {
                return Ok(UpdateCommentResponse::NotFound(PlainText(
                    "comment not found".into(),
                )));
            }
        };
        if existing.author_user_id.as_deref() != Some(uid.as_str()) {
            return Ok(UpdateCommentResponse::Forbidden(PlainText(
                "only the author can edit this comment".into(),
            )));
        }

        let edited_at = now_iso();
        dao.edit_comment(&match_id, &comment_id, &input.text, &edited_at)
            .await
            .map_err(dao_internal)?;

        let mut updated = existing;
        updated.text = Some(input.text);
        updated.edited_at = Some(edited_at);
        let author = try_user_profile(dao, &uid).await?;
        Ok(UpdateCommentResponse::Comment(Json(comment_from_record(
            &updated, author,
        ))))
    }

    #[oai(
        path = "/matches/:match_id/comments/:comment_id",
        method = "delete",
        operation_id = "delete_match_comment"
    )]
    async fn delete_match_comment(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(comment_id): Path<String>,
    ) -> Result<DeleteCommentResponse> {
        info!("Deleting comment {comment_id} on match {match_id}");
        let uid = require_uid(dao, &jwt_data).await?;
        let existing = match dao
            .get_comment(&match_id, &comment_id)
            .await
            .map_err(dao_internal)?
        {
            Some(c) => c,
            None => {
                return Ok(DeleteCommentResponse::NotFound(PlainText(
                    "comment not found".into(),
                )));
            }
        };
        if existing.author_user_id.as_deref() != Some(uid.as_str()) {
            return Ok(DeleteCommentResponse::Forbidden(PlainText(
                "only the author can delete this comment".into(),
            )));
        }

        // Tombstone if it has replies (keep the thread); hard-delete otherwise.
        if existing.reply_count > 0 {
            dao.tombstone_comment(&match_id, &comment_id, &now_iso())
                .await
                .map_err(dao_internal)?;
        } else {
            match dao.delete_comment_hard(&match_id, &comment_id).await {
                Ok(()) => {}
                // Deleted by a concurrent request between the check above and
                // here.
                Err(dao::DaoError::NotFound(_)) => {
                    return Ok(DeleteCommentResponse::NotFound(PlainText(
                        "comment not found".into(),
                    )));
                }
                Err(e) => return Err(dao_internal(e)),
            }
        }
        Ok(DeleteCommentResponse::Ok)
    }
}
