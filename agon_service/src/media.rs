//! Resolve upload records and sign media URLs for API responses.

use crate::assets::Assets;
use crate::mapping::dao_internal;
use crate::models::{Asset, AssetStatus, FeedMatch, Match, SearchMatch, UploadPurpose};
use agon_services_core::dao;
use poem::Result;
use tracing::error;

/// The stored string tag for an upload purpose.
pub(crate) fn upload_purpose_str(p: &UploadPurpose) -> &'static str {
    match p {
        UploadPurpose::ProfileImage => "profile_image",
        UploadPurpose::TeamLogo => "team_logo",
        UploadPurpose::MatchHeader => "match_header",
    }
}

/// Map the API `AssetStatus` string tag stored on a record.
fn asset_status_from_str(s: &str) -> AssetStatus {
    match s {
        "uploaded" => AssetStatus::Uploaded,
        "failed" => AssetStatus::Failed,
        _ => AssetStatus::Pending,
    }
}

/// Build the API `Asset` from a stored record. Pending assets get a freshly
/// generated S3 presigned PUT (short-lived, so regenerated on each read — that is
/// the upload-retry mechanism); uploaded assets carry their serving `url` and no
/// target.
///
/// The stored `url` on an uploaded asset is the canonical CloudFront URL. For
/// public purposes (profile/team) it is returned as-is; a match-header asset's
/// url is signed here so the `Asset` view is directly usable. (Match headers are
/// also signed when attached to a `Match`; signing both keeps `GET /assets/:id`
/// consistent.)
pub(crate) async fn asset_from_record(
    assets: &Assets,
    record: &dao::records::AssetRecord,
) -> Asset {
    let status = asset_status_from_str(&record.status);
    let upload = match status {
        AssetStatus::Pending => {
            match assets
                .presign_put(
                    &record.storage_key,
                    &record.content_type,
                    record.content_length,
                )
                .await
            {
                Ok(target) => Some(target),
                Err(e) => {
                    // Don't fail the whole response: return the pending asset with
                    // no upload target. The client can re-read to retry once the
                    // transient issue clears.
                    error!(error = %e, asset = %record.id, "failed to presign upload; returning asset without target");
                    None
                }
            }
        }
        _ => None,
    };
    let url = record.url.as_ref().map(|url| {
        if record.purpose == "match_header" {
            assets.sign_get(url)
        } else {
            url.clone()
        }
    });
    Asset {
        id: record.id.clone(),
        status,
        content_type: record.content_type.clone(),
        upload,
        url,
    }
}

/// Resolve a list of asset ids to their own id plus stored (canonical) URL, in
/// order, enforcing that each is `Uploaded`, owned by `uid`, and of the
/// expected `purpose`. Returns `Err` with a client-facing message on the first
/// asset that fails a check, so the caller can surface a 400. An empty input
/// yields an empty list.
pub(crate) async fn resolve_asset_urls(
    dao: &dao::Dao,
    uid: &str,
    purpose: &str,
    asset_ids: &[String],
) -> Result<std::result::Result<Vec<(String, String)>, String>> {
    let mut resolved = Vec::with_capacity(asset_ids.len());
    for asset_id in asset_ids {
        let asset = dao.get_asset(asset_id).await.map_err(dao_internal)?;
        match asset {
            Some(a) if a.status == "uploaded" && a.owner_user_id == uid && a.purpose == purpose => {
                match a.url {
                    Some(url) => resolved.push((asset_id.clone(), url)),
                    // Uploaded but no URL recorded — treat as not-yet-usable.
                    None => {
                        return Ok(Err(format!(
                            "asset {asset_id} has no url yet; try again shortly"
                        )));
                    }
                }
            }
            _ => {
                return Ok(Err(format!(
                    "asset {asset_id} not found, not uploaded, wrong type, or not owned by you"
                )));
            }
        }
    }
    Ok(Ok(resolved))
}

/// Sign a `Match`'s header-photo URLs for private serving. The mapping layer
/// stores each photo's canonical (unsigned) CloudFront URL; match headers are a
/// signed CloudFront behaviour, so we mint a short-lived signed URL at read time
/// (and, in future, only after a per-match visibility check). A no-op in dev,
/// where signing isn't configured. Call this on every `Match` returned to a
/// client.
pub(crate) fn sign_match_headers(assets: &Assets, m: &mut Match) {
    for photo in &mut m.header_photos {
        photo.image_url = assets.sign_get(&photo.image_url);
    }
}

pub(crate) fn sign_feed_match_headers(assets: &Assets, m: &mut FeedMatch) {
    for photo in &mut m.header_photos {
        photo.image_url = assets.sign_get(&photo.image_url);
    }
}

pub(crate) fn sign_search_match_headers(assets: &Assets, m: &mut SearchMatch) {
    for photo in &mut m.header_photos {
        photo.image_url = assets.sign_get(&photo.image_url);
    }
}
