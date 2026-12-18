//! Clients upload directly to private S3 storage. The worker serves only resized,
//! metadata-free WebP variants through CloudFront. Profile and team images are public.
//! Match headers use short-lived signed URLs when signing is configured.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_sdk_s3::presigning::PresigningConfig;
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::sign::Signer;

use crate::models::{UploadHeader, UploadTarget};

/// A fresh asset read renews an expired upload URL.
const UPLOAD_URL_TTL: Duration = Duration::from_secs(15 * 60);

const SIGNED_GET_TTL: Duration = Duration::from_secs(60 * 60);

struct CloudFrontSigner {
    key_pair_id: String,
    private_key: PKey<Private>,
}

/// Presign S3 uploads and build public or signed CloudFront URLs.
#[derive(Clone)]
pub struct Assets {
    s3: aws_sdk_s3::Client,
    bucket: String,
    /// CloudFront base URL, no trailing slash, e.g. `https://cdn.get-agon.com`.
    cdn_base: String,
    signer: Option<std::sync::Arc<CloudFrontSigner>>,
}

impl Assets {
    /// `AGON_ASSETS_BUCKET` defaults to `agon-assets`. Set `AGON_ASSETS_CDN_URL` for absolute URLs.
    /// Signing needs both `AGON_CLOUDFRONT_KEY_PAIR_ID` and a valid PEM `AGON_CLOUDFRONT_PRIVATE_KEY`.
    /// Without them, URLs stay unsigned. Set `AGON_ASSETS_S3_FORCE_PATH_STYLE` for local stores
    /// without wildcard DNS.
    pub async fn from_env() -> Self {
        let config = aws_config::load_from_env().await;
        let force_path_style = std::env::var("AGON_ASSETS_S3_FORCE_PATH_STYLE").is_ok();
        let s3_config = aws_sdk_s3::config::Builder::from(&config)
            .force_path_style(force_path_style)
            .build();
        let s3 = aws_sdk_s3::Client::from_conf(s3_config);
        let bucket = std::env::var("AGON_ASSETS_BUCKET").unwrap_or_else(|_| "agon-assets".into());
        let cdn_base = std::env::var("AGON_ASSETS_CDN_URL")
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string();

        let signer = match (
            std::env::var("AGON_CLOUDFRONT_KEY_PAIR_ID").ok(),
            std::env::var("AGON_CLOUDFRONT_PRIVATE_KEY").ok(),
        ) {
            (Some(key_pair_id), Some(pem)) if !key_pair_id.is_empty() && !pem.is_empty() => {
                match PKey::private_key_from_pem(pem.as_bytes()) {
                    Ok(private_key) => Some(std::sync::Arc::new(CloudFrontSigner {
                        key_pair_id,
                        private_key,
                    })),
                    Err(e) => {
                        tracing::error!(error = %e, "invalid AGON_CLOUDFRONT_PRIVATE_KEY; match-header URLs will be unsigned");
                        None
                    }
                }
            }
            _ => {
                tracing::info!(
                    "CloudFront signing not configured; match-header URLs served unsigned"
                );
                None
            }
        };

        Self {
            s3,
            bucket,
            cdn_base,
            signer,
        }
    }

    /// Clients must replay the signed content type and exact byte length.
    /// Legacy uploads with nonpositive lengths omit the length constraint.
    pub async fn presign_put(
        &self,
        storage_key: &str,
        content_type: &str,
        content_length: i64,
    ) -> Result<UploadTarget, String> {
        let mut req = self
            .s3
            .put_object()
            .bucket(&self.bucket)
            .key(storage_key)
            .content_type(content_type);
        if content_length > 0 {
            req = req.content_length(content_length);
        }
        let presigned = req
            .presigned(
                PresigningConfig::expires_in(UPLOAD_URL_TTL)
                    .map_err(|e| format!("presign config: {e}"))?,
            )
            .await
            .map_err(|e| format!("presign put: {e}"))?;

        // Replay every header the SDK signed (at minimum host/content-type), so the
        // client's PUT matches the signature exactly.
        let headers = presigned
            .headers()
            .map(|(name, value)| UploadHeader {
                name: name.to_string(),
                value: value.to_string(),
            })
            .collect();

        Ok(UploadTarget {
            upload_url: presigned.uri().to_string(),
            method: String::from("PUT"),
            headers,
        })
    }

    /// Canonical URL before signing. Requires a configured CDN base to be absolute.
    pub fn public_url(&self, storage_key: &str) -> String {
        format!("{}/{}", self.cdn_base, storage_key)
    }

    /// Sign a single resource with an expiry-only CloudFront canned policy.
    /// Without a signer, return the original URL.
    pub fn sign_get(&self, url: &str) -> String {
        let Some(signer) = &self.signer else {
            return url.to_string();
        };
        match sign_canned(signer, url, SIGNED_GET_TTL) {
            Ok(signed) => signed,
            Err(e) => {
                // Never fail a read on a signing error — fall back to the plain
                // URL (which a private distribution will 403, surfacing the misconfig
                // without taking the endpoint down).
                tracing::error!(error = %e, "cloudfront signing failed; returning unsigned url");
                url.to_string()
            }
        }
    }
}

fn sign_canned(signer: &CloudFrontSigner, url: &str, ttl: Duration) -> Result<String, String> {
    let expiry = (SystemTime::now() + ttl)
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("clock: {e}"))?
        .as_secs();

    // Canned policy: exact resource + a DateLessThan expiry. Must be compact
    // (no whitespace) — the signature is over these exact bytes.
    let policy = format!(
        r#"{{"Statement":[{{"Resource":"{url}","Condition":{{"DateLessThan":{{"AWS:EpochTime":{expiry}}}}}}}]}}"#
    );

    let mut s = Signer::new(MessageDigest::sha1(), &signer.private_key)
        .map_err(|e| format!("signer init: {e}"))?;
    s.update(policy.as_bytes())
        .map_err(|e| format!("signer update: {e}"))?;
    let signature = s.sign_to_vec().map_err(|e| format!("sign: {e}"))?;

    let sig = cf_base64(&signature);
    let sep = if url.contains('?') { '&' } else { '?' };
    Ok(format!(
        "{url}{sep}Expires={expiry}&Signature={sig}&Key-Pair-Id={kpid}",
        kpid = signer.key_pair_id
    ))
}

/// CloudFront's URL-safe base64 variant: standard base64 with `+/=` replaced by
/// `-~_` respectively.
fn cf_base64(bytes: &[u8]) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    STANDARD
        .encode(bytes)
        .replace('+', "-")
        .replace('/', "~")
        .replace('=', "_")
}
