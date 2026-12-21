use crate::access::{AuthSchema, require_uid};
use crate::assets::Assets;
use crate::mapping::dao_internal;
use crate::media::{asset_from_record, upload_purpose_str};
use crate::models::{Asset, CreateAssetInput};
use crate::util::{new_id, now_iso};
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::Path;
use poem_openapi::payload::{Json, PlainText};
use poem_openapi::{ApiResponse, OpenApi};
use tracing::info;

#[derive(ApiResponse)]
enum CreateAssetResponse {
    #[oai(status = 200)]
    Asset(Json<Asset>),

    /// The content type isn't allowed for the requested purpose.
    #[oai(status = 400)]
    ValidationError(PlainText<String>),
}

#[derive(ApiResponse)]
enum GetAssetResponse {
    #[oai(status = 200)]
    Asset(Json<Asset>),

    #[oai(status = 404)]
    NotFound(PlainText<String>),
}

/// Maximum size of an uploaded asset, in bytes (10 MB). Enforced at asset
/// creation and baked into the presigned PUT so S3 rejects a mismatch too.
const MAX_UPLOAD_BYTES: i64 = 10 * 1024 * 1024;

/// Content types `POST /assets` accepts: what the worker can decode (and what
/// the UI's file pickers offer).
const UPLOAD_IMAGE_TYPES: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];

pub(super) struct UploadsApi;

#[OpenApi]
impl UploadsApi {
    #[oai(path = "/assets", method = "post", operation_id = "create_asset")]
    async fn create_asset(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(jwt_data): AuthSchema,
        input: Json<CreateAssetInput>,
    ) -> Result<CreateAssetResponse> {
        info!("Creating asset for content type {}", input.content_type);
        let input = input.0;
        let uid = require_uid(dao, &jwt_data).await?;

        // Validate the content type against the purpose (images only for now):
        // the formats the worker can decode and re-encode into served variants
        // (`agon_worker/src/image_variants.rs`). Anything else would only be
        // marked `failed` after the upload.
        if !UPLOAD_IMAGE_TYPES.contains(&input.content_type.as_str()) {
            return Ok(CreateAssetResponse::ValidationError(PlainText(
                "content_type not allowed for this purpose".into(),
            )));
        }

        // Enforce a size limit up front: the declared length must be positive and
        // within the max. It's baked into the presigned PUT below, so S3 also
        // rejects an upload whose actual size differs from what was declared.
        if input.content_length <= 0 || input.content_length > MAX_UPLOAD_BYTES {
            return Ok(CreateAssetResponse::ValidationError(PlainText(format!(
                "content_length must be between 1 and {MAX_UPLOAD_BYTES} bytes"
            ))));
        }

        let id = new_id();
        // Provider-agnostic object key, under the private `originals/` prefix
        // CloudFront won't serve: the original still carries its metadata (EXIF
        // location etc.). The worker renders resized, metadata-free variants
        // under `{purpose}/{id}/` from it, then flips the asset to Uploaded
        // with the largest variant's URL.
        let storage_key = format!("originals/{}/{}", upload_purpose_str(&input.purpose), id);
        let record = dao::records::AssetRecord {
            id: id.clone(),
            owner_user_id: uid,
            purpose: upload_purpose_str(&input.purpose).to_string(),
            content_type: input.content_type,
            content_length: input.content_length,
            status: String::from("pending"),
            storage_key,
            url: None,
            created_at: now_iso(),
        };
        dao.create_asset(&record).await.map_err(dao_internal)?;
        Ok(CreateAssetResponse::Asset(Json(
            asset_from_record(assets, &record).await,
        )))
    }

    #[oai(path = "/assets/:asset_id", method = "get", operation_id = "get_asset")]
    async fn get_asset(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(assets): Data<&Assets>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(asset_id): Path<String>,
    ) -> Result<GetAssetResponse> {
        info!("Getting asset {asset_id}");
        match dao.get_asset(&asset_id).await.map_err(dao_internal)? {
            // Pending assets get a fresh presigned upload target on each read
            // (the previous one may have expired) — that is the retry mechanism.
            Some(record) => Ok(GetAssetResponse::Asset(Json(
                asset_from_record(assets, &record).await,
            ))),
            None => Ok(GetAssetResponse::NotFound(PlainText(
                "asset not found".into(),
            ))),
        }
    }
}
