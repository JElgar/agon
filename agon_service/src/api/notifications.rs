use crate::access::{AuthSchema, require_uid};
use crate::mapping::{
    dao_internal, deleted_user_profile, invitation_context_match_id, notification_actor_id,
    notification_from_record, user_profile_from_record,
};
use crate::notification::{NotificationPage, UnreadCount};
use crate::pagination::page_limit;
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

#[derive(ApiResponse)]
enum ListNotificationsResponse {
    #[oai(status = 200)]
    Notifications(Json<NotificationPage>),
}

#[derive(ApiResponse)]
enum UnreadCountResponse {
    #[oai(status = 200)]
    Count(Json<UnreadCount>),
}

#[derive(ApiResponse)]
enum MarkNotificationReadResponse {
    #[oai(status = 204)]
    Ok,

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

pub(super) struct NotificationsApi;

#[OpenApi]
impl NotificationsApi {
    #[oai(
        path = "/notifications",
        method = "get",
        operation_id = "list_notifications"
    )]
    async fn list_notifications(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        /// Opaque cursor from the previous page's `next_cursor`.
        Query(cursor): Query<Option<String>>,
        /// Maximum number of items to return (defaults to 20, capped at 50).
        Query(limit): Query<Option<u32>>,
    ) -> Result<ListNotificationsResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Listing notifications for {uid}");
        let page = dao
            .list_notifications(&uid, cursor.as_deref(), page_limit(limit))
            .await
            .map_err(dao_internal)?;

        // Hydrate every actor profile (every current kind has one) with a
        // single batched lookup across the page, rather than one `get_user`
        // per notification.
        let actor_ids: Vec<String> = page
            .items
            .iter()
            .map(|rec| notification_actor_id(&rec.kind).to_string())
            .collect();
        let actor_records = dao
            .batch_get_users(&actor_ids)
            .await
            .map_err(dao_internal)?;

        // Likewise one batched read for the matches behind accepted-invitation
        // notifications: their context says whether the match is ranked, read
        // from the match as it is now (see `invitation_context_from_record`).
        // No request at all on a page without any.
        let match_ids: Vec<String> = page
            .items
            .iter()
            .filter_map(|rec| match &rec.kind {
                dao::records::NotificationKindRecord::InvitationAccepted { context, .. } => {
                    invitation_context_match_id(context)
                }
                _ => None,
            })
            .map(str::to_owned)
            .collect();
        let matches = dao
            .batch_get_match_metas(&match_ids)
            .await
            .map_err(dao_internal)?;

        let mut items = Vec::with_capacity(page.items.len());
        for rec in page.items {
            // A notification outlives its actor by design (see
            // `Notification`'s doc comment): the actor's account may since
            // have been deleted, so an id here with no matching profile is an
            // expected case to render, not an error to fail the page over.
            let actor_id = notification_actor_id(&rec.kind);
            let actor = match actor_records.get(actor_id) {
                Some(record) => user_profile_from_record(record, false),
                None => deleted_user_profile(actor_id),
            };
            items.push(notification_from_record(&rec, actor, &matches));
        }

        Ok(ListNotificationsResponse::Notifications(Json(
            NotificationPage {
                items,
                next_cursor: page.next_cursor,
            },
        )))
    }

    #[oai(
        path = "/notifications/unread-count",
        method = "get",
        operation_id = "notifications_unread_count"
    )]
    async fn notifications_unread_count(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<UnreadCountResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Getting unread notification count for {uid}");
        let count = dao
            .unread_notification_count(&uid)
            .await
            .map_err(dao_internal)?;
        Ok(UnreadCountResponse::Count(Json(UnreadCount {
            unread_count: count as u32,
        })))
    }

    #[oai(
        path = "/notifications/read",
        method = "post",
        operation_id = "mark_all_notifications_read"
    )]
    async fn mark_all_notifications_read(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
    ) -> Result<MarkNotificationReadResponse> {
        let uid = require_uid(dao, &jwt_data).await?;
        info!("Marking all notifications read for {uid}");
        dao.mark_all_notifications_read(&uid)
            .await
            .map_err(dao_internal)?;
        Ok(MarkNotificationReadResponse::Ok)
    }

    #[oai(
        path = "/notifications/:notification_id/read",
        method = "post",
        operation_id = "mark_notification_read"
    )]
    async fn mark_notification_read(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(jwt_data): AuthSchema,
        Path(notification_id): Path<String>,
    ) -> Result<MarkNotificationReadResponse> {
        info!("Marking notification {notification_id} read");
        let uid = require_uid(dao, &jwt_data).await?;
        dao.mark_notification_read(&uid, &notification_id)
            .await
            .map_err(dao_internal)?;
        Ok(MarkNotificationReadResponse::Ok)
    }
}
