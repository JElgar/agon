//! Resolve upload records and sign media URLs for API responses.

use crate::assets::Assets;
use crate::mapping::dao_internal;
use crate::models::{Asset, AssetStatus, FeedMatch, Match, SearchMatch, UploadPurpose};
use agon_services_core::dao;
use poem::Result;
use tracing::error;

pub(crate) fn upload_purpose_str(p: &UploadPurpose) -> &'static str {
    match p {
        UploadPurpose::ProfileImage => "profile_image",
        UploadPurpose::TeamLogo => "team_logo",
        UploadPurpose::MatchHeader => "match_header",
    }
}

fn asset_status_from_str(s: &str) -> AssetStatus {
    match s {
        "uploaded" => AssetStatus::Uploaded,
        "failed" => AssetStatus::Failed,
        _ => AssetStatus::Pending,
    }
}

/// Refresh pending uploads with a new presigned PUT URL so clients can retry.
/// Sign uploaded match headers on read. Other assets use their public URLs.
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

/// Resolve uploaded assets in input order. Return the first ownership, purpose
/// or upload error as a client-facing message.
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

/// Sign private match headers before returning them to clients. Development
/// environments without signing configured keep the canonical URLs.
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
