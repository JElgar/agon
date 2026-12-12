//! agon_worker — the async processing worker.
//!
//! Long-polls the SQS events queue (fed by DynamoDB Streams via an EventBridge
//! Pipe). The main consumer (`consumer.rs`) doesn't run any handler itself: for
//! each event it fans out onto the shared `agon-actions` queue, one message
//! per `action::Action` — notifications, push, stats, tournament, rating,
//! and OpenSearch syncing. `action_consumer::ActionConsumer` is the
//! independent poll loop that actually runs those handlers, with its own
//! retry/DLQ, so a failure in one can never hold up or replay another. See
//! docs/opensearch.md.
//!
//! Multi-step orchestration (feed fan-out, the accept-invitation saga) lives
//! in the `temporal` module and runs a Temporal worker alongside the consumer
//! loops in this same binary.
//!
//! `agon_worker backfill-opensearch [...]` runs the OpenSearch backfill instead
//! of the worker and exits (see `backfill`).

mod action;
mod action_consumer;
mod asset_consumer;
mod backfill;
mod config;
mod consumer;
mod error;
mod event;
mod handlers;
mod image_variants;
mod opensearch_sync;
mod temporal;

use agon_services_core::dao::Dao;
use aws_sdk_sqs::Client as SqsClient;

use crate::action_consumer::{ActionConsumer, ActionProducer};
use crate::config::Config;
use crate::consumer::Consumer;
use agon_services_core::push::PushClient;

#[tokio::main]
async fn main() {
    // Held for the process lifetime; dropping it on the way out of `main`
    // flushes the OTLP batch exporters. See agon_services_core::telemetry.
    let _telemetry = agon_services_core::telemetry::init("agon-worker");

    // One-off jobs share the binary (and its image) but not the worker's config.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("backfill-opensearch") {
        let code = match backfill::BackfillArgs::parse(&args[1..]) {
            Ok(a) => backfill::run(a).await,
            Err(e) => {
                tracing::error!(error = %e, "invalid backfill arguments");
                2
            }
        };
        drop(_telemetry);
        std::process::exit(code);
    }

    let config = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "invalid configuration; exiting");
            std::process::exit(1);
        }
    };

    let aws_config = aws_config::load_from_env().await;
    let sqs = SqsClient::new(&aws_config);
    let dao = Dao::from_env(config.table_name.clone()).await;

    // Push is opt-in: absent config means "not configured" (e.g. local dev),
    // not a failure. Present-but-invalid is a real misconfiguration, so that
    // still exits.
    let push = match &config.fcm_service_account_json {
        None => {
            tracing::info!("AGON_FCM_SERVICE_ACCOUNT_JSON unset; push notifications disabled");
            None
        }
        Some(json) => match PushClient::new(json).await {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::error!(error = %e, "failed to build FCM push client; exiting");
                std::process::exit(1);
            }
        },
    };

    // The asset consumer shares the SQS client, DAO and config; build it before
    // moving `config` into the main consumer.
    // Path-style only for a local S3 stand-in (MinIO); see the same switch in
    // agon_service/src/assets.rs.
    let s3 = aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::config::Builder::from(&aws_config)
            .force_path_style(std::env::var("AGON_ASSETS_S3_FORCE_PATH_STYLE").is_ok())
            .build(),
    );
    let asset_consumer = asset_consumer::AssetConsumer::new(
        sqs.clone(),
        s3,
        dao.clone(),
        std::sync::Arc::new(config.clone()),
    );

    // OpenSearch is required: the API's search endpoints read what this worker
    // keeps in sync. Refuse to start without valid settings or if an index
    // can't be created.
    let opensearch =
        agon_services_core::opensearch::OpenSearchClient::from_env().unwrap_or_else(|e| {
            tracing::error!(error = %e, "OpenSearch is required, refusing to start");
            std::process::exit(1);
        });
    for def in agon_services_core::opensearch::all_indices() {
        if let Err(e) = opensearch.ensure_index(&def).await {
            tracing::error!(index = %opensearch.write_index(&def), error = %e, "opensearch index setup failed; exiting");
            std::process::exit(1);
        }
    }

    let config_arc = std::sync::Arc::new(config.clone());
    let action_consumer = ActionConsumer::new(
        sqs.clone(),
        dao.clone(),
        push,
        opensearch.clone(),
        config.actions_queue_url.clone(),
        config_arc.clone(),
    );
    let actions = ActionProducer::new(sqs.clone(), config.actions_queue_url.clone());

    let consumer = Consumer::new(sqs, actions, config);

    // Attach a client so multi-step stream events start workflows. A connection
    // failure here is fatal — Temporal is a required dependency of the worker.
    let consumer = match temporal::client::TemporalClient::connect().await {
        Ok(client) => consumer.with_temporal(client),
        Err(e) => {
            tracing::error!(error = %e, "failed to connect Temporal client; exiting");
            std::process::exit(1);
        }
    };

    // How many `Consumer::run` loops to poll the events queue with
    // concurrently. Each one can have at most `batch_size` (<=10, an SQS
    // limit) messages in flight at a time, so with one loop the worker can
    // never have more than 10 events in flight regardless of how fast
    // DynamoDB Streams produces them — exactly the bottleneck that let a CI
    // burst (one `agon_tests` run writes thousands of stream events in a few
    // minutes) pile up a multi-minute backlog on `agon-events-staging` and
    // blow past every test's 20s `eventually()` budget, even though nothing
    // was actually stuck or erroring. Running several independent loops
    // against the same queue multiplies that ceiling; SQS has no issue with
    // many concurrent long-pollers on one queue. Default chosen to give real
    // headroom over a burst without needing a bigger k8s deployment.
    let worker_concurrency: usize = std::env::var("AGON_WORKER_CONCURRENCY")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(4);

    // Run the SQS consumers AND the Temporal worker concurrently. The Temporal
    // worker's futures are `!Send` (workflows run single-threaded by design,
    // using Rc/RefCell internally), so it cannot be `tokio::spawn`ed — `join!`
    // polls all of them on this same task, which doesn't require `Send`. All
    // consumer loops observe the same shutdown signal (fanned out below).
    let (shutdown_tx, _) = tokio::sync::broadcast::channel::<()>(1);
    let events_shutdowns: Vec<_> = (0..worker_concurrency)
        .map(|_| subscribe_shutdown(&shutdown_tx))
        .collect();
    let asset_shutdown = subscribe_shutdown(&shutdown_tx);
    let action_shutdown = subscribe_shutdown(&shutdown_tx);
    let signal_fut = async move {
        shutdown_signal().await;
        // Best-effort broadcast; receivers stop on the first (or a lagged) recv.
        let _ = shutdown_tx.send(());
    };

    let consumer_fut = futures::future::join_all(
        events_shutdowns
            .into_iter()
            .map(|sd| consumer.run(Box::pin(sd))),
    );
    let asset_fut = asset_consumer.run(Box::pin(asset_shutdown));
    let action_fut = action_consumer.run(Box::pin(action_shutdown));
    let temporal_fut = async {
        if let Err(e) = temporal::worker::run(dao, opensearch).await {
            tracing::error!(error = %e, "temporal worker exited with error");
        }
    };
    tokio::join!(
        signal_fut,
        consumer_fut,
        asset_fut,
        action_fut,
        temporal_fut
    );

    tracing::info!("worker stopped");
}

/// A future that resolves when the shutdown broadcast fires (or the sender is
/// dropped / the receiver lags), used to stop each consumer loop cleanly.
fn subscribe_shutdown(
    tx: &tokio::sync::broadcast::Sender<()>,
) -> impl std::future::Future<Output = ()> + use<> {
    let mut rx = tx.subscribe();
    async move {
        let _ = rx.recv().await;
    }
}

/// Resolves on SIGTERM (k8s pod termination) or Ctrl-C, so in-flight messages
/// aren't cut off mid-process and the loop stops cleanly.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => tracing::error!(error = %e, "failed to install SIGTERM handler"),
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
