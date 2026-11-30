//! The S3 asset-upload consumer loop.
//!
//! Long-polls the asset-events queue (fed by S3 → EventBridge → SQS on
//! `Object Created`). For each uploaded original it renders the served,
//! metadata-free variants (`image_variants`), writes them to
//! `{purpose}/{id}/{size}.webp`, and only then flips the `Asset` from
//! `pending` to `uploaded`, recording the largest variant's CloudFront URL. An
//! upload that doesn't decode as an image is marked `failed` instead.
//!
//! The variants' own writes land in the same bucket and come back through this
//! queue as `Object Created` too; they're recognised by key and acknowledged
//! without work.
//!
//! This is the transition the API deliberately does NOT perform itself: the API
//! only issues the presigned PUT, and the object actually landing in the bucket
//! is what marks the asset uploaded — so the asset status reflects reality, not
//! the client's word. Match-header URLs are stored unsigned (canonical); the API
//! signs them at read time.
//!
//! ACK discipline mirrors the main consumer: delete only on success, so a
//! transient DynamoDB failure redelivers after the visibility timeout. The
//! handler is idempotent (an asset that's already `uploaded` or `failed` is
//! skipped, and re-rendering would rewrite identical variants), so redelivery
//! is safe.

use std::sync::Arc;

use agon_services_core::dao::Dao;
use agon_services_core::dao::error::DaoError;
use aws_sdk_sqs::Client as SqsClient;
use aws_sdk_sqs::types::Message;
use futures::future::{join_all, try_join_all};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::config::Config;
use crate::error::{WorkerError, WorkerResult};
use crate::image_variants::{self, VARIANT_CONTENT_TYPE};

/// Prefix the API uploads originals under. Private: CloudFront refuses it (see
/// `agon_infra/index.ts`), since an original still has its metadata.
const ORIGINALS_PREFIX: &str = "originals";

/// How many originals are decoded at once. A decoded 12-megapixel photo is
/// tens of MB and a pathological one up to `image_variants`' 400 MB cap, so
/// this bounds the worker's memory, not its throughput (uploads are rare).
const MAX_CONCURRENT_RENDERS: usize = 2;

/// The slice of the S3 EventBridge "Object Created" event we need: the object
/// key. EventBridge wraps the S3 detail under `detail`; we ignore the rest.
///
/// ```json
/// { "detail": { "bucket": { "name": "agon-assets-staging" },
///               "object": { "key": "profile_image/abc123" } } }
/// ```
#[derive(Debug, Deserialize)]
struct S3Event {
    detail: S3Detail,
}

#[derive(Debug, Deserialize)]
struct S3Detail {
    object: S3Object,
}

#[derive(Debug, Deserialize)]
struct S3Object {
    key: String,
}

/// Shared, cheaply-cloneable deps for asset-event processing.
#[derive(Clone)]
pub struct AssetConsumer {
    sqs: SqsClient,
    s3: aws_sdk_s3::Client,
    dao: Dao,
    config: Arc<Config>,
    renders: Arc<Semaphore>,
}

impl AssetConsumer {
    pub fn new(sqs: SqsClient, s3: aws_sdk_s3::Client, dao: Dao, config: Arc<Config>) -> Self {
        Self {
            sqs,
            s3,
            dao,
            config,
            renders: Arc::new(Semaphore::new(MAX_CONCURRENT_RENDERS)),
        }
    }

    /// Run the poll loop until `shutdown` resolves.
    pub async fn run(&self, mut shutdown: impl std::future::Future<Output = ()> + Unpin) {
        tracing::info!(
            queue = %self.config.asset_events_queue_url,
            "asset consumer started"
        );
        loop {
            tokio::select! {
                _ = &mut shutdown => {
                    tracing::info!("shutdown signal received; stopping asset consumer");
                    return;
                }
                batch = self.poll_once() => {
                    if let Err(e) = batch {
                        tracing::error!(error = %e, "asset poll failed; backing off");
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                }
            }
        }
    }

    async fn poll_once(&self) -> WorkerResult<()> {
        let out = self
            .sqs
            .receive_message()
            .queue_url(&self.config.asset_events_queue_url)
            .max_number_of_messages(self.config.batch_size)
            .wait_time_seconds(self.config.wait_time_seconds)
            .visibility_timeout(self.config.visibility_timeout_seconds)
            .send()
            .await
            .map_err(|e| WorkerError::Sqs(e.to_string()))?;

        let messages = out.messages.unwrap_or_default();
        if messages.is_empty() {
            return Ok(());
        }
        tracing::info!(count = messages.len(), "received asset batch");

        let futures = messages.iter().map(|m| self.process_and_ack(m));
        join_all(futures).await;
        Ok(())
    }

    async fn process_and_ack(&self, msg: &Message) {
        let receipt = match msg.receipt_handle() {
            Some(r) => r,
            None => {
                tracing::warn!("asset message has no receipt handle; skipping");
                return;
            }
        };
        match self.process(msg).await {
            Ok(()) => self.delete(receipt).await,
            Err(e) if e.is_permanent() => {
                tracing::error!(error = %e, body = ?msg.body(), "permanent asset failure; routing to DLQ via redelivery");
            }
            Err(e) => {
                tracing::warn!(error = %e, "transient asset failure; will redeliver");
            }
        }
    }

    async fn process(&self, msg: &Message) -> WorkerResult<()> {
        let body = msg
            .body()
            .ok_or_else(|| WorkerError::Malformed("asset message has no body".into()))?;

        let event: S3Event = serde_json::from_str(body)
            .map_err(|e| WorkerError::Malformed(format!("bad S3 event: {e}")))?;
        let storage_key = event.detail.object.key;

        let (served_prefix, asset_id) = match classify_key(&storage_key) {
            Some(ObjectKey::Original {
                served_prefix,
                asset_id,
            }) => (served_prefix, asset_id),
            Some(ObjectKey::Variant) => {
                tracing::debug!(key = %storage_key, "variant written; nothing to do");
                return Ok(());
            }
            None => {
                return Err(WorkerError::Malformed(format!(
                    "unexpected object key: {storage_key}"
                )));
            }
        };

        // A missing asset is transient: this event can race the API's create
        // write, so it redelivers, and lands in the DLQ if it never appears.
        let asset = self
            .dao
            .get_asset(asset_id)
            .await?
            .ok_or_else(|| DaoError::NotFound(format!("asset {asset_id}")))?;
        if asset.status != "pending" {
            tracing::info!(asset = %asset_id, status = %asset.status, "asset already processed; skipping");
            return Ok(());
        }

        let _permit = self
            .renders
            .acquire()
            .await
            .map_err(|e| WorkerError::Storage(format!("render semaphore closed: {e}")))?;

        let original = self.read_object(&storage_key).await?;
        let rendered =
            tokio::task::spawn_blocking(move || image_variants::render_variants(&original))
                .await
                // A panic inside a decoder is a property of these bytes, not a
                // transient fault: retrying would only panic again.
                .unwrap_or_else(|e| Err(format!("render panicked: {e}")));
        let variants = match rendered {
            Ok(v) => v,
            Err(reason) => {
                tracing::warn!(asset = %asset_id, reason = %reason, "upload is not a usable image; marking failed");
                self.dao.mark_asset_failed(asset_id).await?;
                return Ok(());
            }
        };

        try_join_all(variants.into_iter().map(|v| {
            let key = image_variants::variant_key(&served_prefix, v.size);
            async move { self.write_object(&key, v.bytes).await }
        }))
        .await?;

        let url = format!(
            "{}/{}",
            self.config.assets_cdn_url,
            image_variants::variant_key(&served_prefix, image_variants::FULL_SIZE)
        );
        self.dao.mark_asset_uploaded(asset_id, &url).await?;
        tracing::info!(asset = %asset_id, "asset variants rendered; marked uploaded");
        Ok(())
    }

    async fn read_object(&self, key: &str) -> WorkerResult<Vec<u8>> {
        let out = self
            .s3
            .get_object()
            .bucket(&self.config.assets_bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| WorkerError::Storage(format!("get {key}: {e}")))?;
        let bytes = out
            .body
            .collect()
            .await
            .map_err(|e| WorkerError::Storage(format!("read {key}: {e}")))?;
        Ok(bytes.into_bytes().to_vec())
    }

    async fn write_object(&self, key: &str, bytes: Vec<u8>) -> WorkerResult<()> {
        self.s3
            .put_object()
            .bucket(&self.config.assets_bucket)
            .key(key)
            .content_type(VARIANT_CONTENT_TYPE)
            .body(bytes.into())
            .send()
            .await
            .map_err(|e| WorkerError::Storage(format!("put {key}: {e}")))?;
        Ok(())
    }

    async fn delete(&self, receipt_handle: &str) {
        if let Err(e) = self
            .sqs
            .delete_message()
            .queue_url(&self.config.asset_events_queue_url)
            .receipt_handle(receipt_handle)
            .send()
            .await
        {
            tracing::error!(error = %e, "failed to delete asset message; it will redeliver");
        }
    }
}

/// What an `Object Created` key in the assets bucket is.
#[derive(Debug, PartialEq)]
enum ObjectKey<'a> {
    /// An upload to render: `originals/{purpose}/{id}`, or the bare
    /// `{purpose}/{id}` the API used before originals moved under
    /// `originals/` (an asset created just before that deploy).
    /// `served_prefix` is `{purpose}/{id}`, where its variants go.
    Original {
        served_prefix: String,
        asset_id: &'a str,
    },
    /// One of the variants this consumer wrote: `{purpose}/{id}/{file}`.
    Variant,
}

/// Classify an object key, or `None` if it's none of the shapes we write.
fn classify_key(key: &str) -> Option<ObjectKey<'_>> {
    let segments: Vec<&str> = key.split('/').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return None;
    }
    match segments.as_slice() {
        [ORIGINALS_PREFIX, purpose, id] | [purpose, id] if *purpose != ORIGINALS_PREFIX => {
            Some(ObjectKey::Original {
                served_prefix: format!("{purpose}/{id}"),
                asset_id: id,
            })
        }
        [purpose, _id, _file] if *purpose != ORIGINALS_PREFIX => Some(ObjectKey::Variant),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original<'a>(prefix: &str, id: &'a str) -> Option<ObjectKey<'a>> {
        Some(ObjectKey::Original {
            served_prefix: prefix.to_string(),
            asset_id: id,
        })
    }

    #[test]
    fn classifies_originals() {
        assert_eq!(
            classify_key("originals/profile_image/abc123"),
            original("profile_image/abc123", "abc123")
        );
        assert_eq!(
            classify_key("originals/match_header/xy_-Z"),
            original("match_header/xy_-Z", "xy_-Z")
        );
    }

    #[test]
    fn classifies_legacy_bare_keys_as_originals() {
        assert_eq!(
            classify_key("team_logo/abc123"),
            original("team_logo/abc123", "abc123")
        );
    }

    #[test]
    fn classifies_variants() {
        assert_eq!(
            classify_key("profile_image/abc123/128.webp"),
            Some(ObjectKey::Variant)
        );
    }

    #[test]
    fn rejects_other_keys() {
        assert_eq!(classify_key("noslash"), None);
        assert_eq!(classify_key("profile_image/"), None);
        assert_eq!(classify_key("originals/profile_image"), None);
        assert_eq!(classify_key("originals/profile_image/abc/extra"), None);
        assert_eq!(classify_key("a/b/c/d"), None);
    }

    #[test]
    fn parses_s3_eventbridge_event() {
        let body = r#"{
            "detail": {
                "bucket": { "name": "agon-assets-staging" },
                "object": { "key": "originals/match_header/m1abc" }
            }
        }"#;
        let event: S3Event = serde_json::from_str(body).unwrap();
        assert_eq!(event.detail.object.key, "originals/match_header/m1abc");
        assert_eq!(
            classify_key(&event.detail.object.key),
            original("match_header/m1abc", "m1abc")
        );
    }
}
