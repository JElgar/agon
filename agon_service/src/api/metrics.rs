use crate::access::{AuthSchema, DeviceTouchCache, require_uid_scoped};
use crate::mapping::dao_internal;
use crate::models::ErrorMessage;
use crate::util::now_iso;
use agon_core::scope::Scope;
use agon_services_core::dao;
use poem::Result;
use poem::web::Data;
use poem_openapi::param::{Path, Query};
use poem_openapi::payload::Json;
use poem_openapi::{ApiResponse, Enum, Object, OpenApi, Union};

/// Up to this many samples in one `POST .../metrics` call.
/// The watch normally sends 6 per 30s, but a watch that was offline catches up
/// in larger batches. 500 samples is about 40 KB of GPS fixes, well under
/// DynamoDB's 400 KB item limit, and covers 40 minutes of 5s samples.
const MAX_METRIC_SAMPLES_PER_BATCH: usize = 500;

/// A heart-rate reading.
#[derive(Object)]
struct HeartRateSampleInput {
    /// Seconds after the batch's `started_at`.
    offset_s: i64,
    /// Beats per minute.
    bpm: u32,
}

/// Distance covered since the previous distance sample.
#[derive(Object)]
struct DistanceSampleInput {
    /// Seconds after the batch's `started_at`.
    offset_s: i64,
    metres: f64,
}

/// A GPS fix.
#[derive(Object)]
struct GpsSampleInput {
    /// Seconds after the batch's `started_at`.
    offset_s: i64,
    /// Degrees.
    lat: f64,
    lng: f64,
    /// Connect IQ position quality, 0 (not available) to 4 (good).
    quality: u8,
}

/// A batch of heart-rate readings.
#[derive(Object)]
struct HeartRateBatchInput {
    /// When the device took the batch's first sample; `offset_s` on each
    /// sample is relative to this.
    started_at: chrono::DateTime<chrono::Utc>,
    samples: Vec<HeartRateSampleInput>,
}

#[derive(Object)]
struct DistanceBatchInput {
    started_at: chrono::DateTime<chrono::Utc>,
    samples: Vec<DistanceSampleInput>,
}

#[derive(Object)]
struct GpsBatchInput {
    started_at: chrono::DateTime<chrono::Utc>,
    samples: Vec<GpsSampleInput>,
}

/// A batch of wearable-metric samples to append for the calling device's own
/// account; the `metric` says which kind.
#[derive(Union)]
#[oai(one_of, discriminator_name = "metric")]
enum AppendMetricBatchInput {
    #[oai(mapping = "heart_rate")]
    HeartRate(HeartRateBatchInput),
    #[oai(mapping = "distance")]
    Distance(DistanceBatchInput),
    #[oai(mapping = "gps")]
    Gps(GpsBatchInput),
}

/// One player's heart rate and distance for a match, from their watch.
#[derive(Object)]
struct PlayerMetricsSummary {
    user_id: String,
    /// Highest heart rate recorded, in beats per minute.
    max_heart_rate_bpm: Option<u32>,
    /// Mean heart rate over the match, in beats per minute.
    avg_heart_rate_bpm: Option<u32>,
    /// Distance travelled during the match, in metres.
    distance_m: Option<f64>,
    /// Whether this player's GPS fixes are good enough to draw a heat map:
    /// enough fixes, and most of them at Connect IQ's top quality band.
    gps_heat_map_available: bool,
}

#[derive(Object)]
struct HeartRatePoint {
    at: chrono::DateTime<chrono::Utc>,
    bpm: u32,
}

#[derive(Object)]
struct DistancePoint {
    at: chrono::DateTime<chrono::Utc>,
    /// Metres covered since the previous point.
    metres: f64,
}

#[derive(Object)]
struct GpsPoint {
    at: chrono::DateTime<chrono::Utc>,
    lat: f64,
    lng: f64,
}

/// Which wearable metric to read.
#[derive(Enum, Clone, Copy)]
#[oai(rename_all = "snake_case")]
enum MetricKind {
    HeartRate,
    Distance,
    Gps,
}

#[derive(Object)]
struct HeartRateSeries {
    points: Vec<HeartRatePoint>,
}

#[derive(Object)]
struct DistanceSeries {
    points: Vec<DistancePoint>,
}

#[derive(Object)]
struct GpsSeries {
    /// False when the player's GPS track isn't good enough for a heat map
    /// (see `GpsContributionRecord::supports_heat_map`); `points` is then
    /// empty.
    available: bool,
    /// Good-quality fixes only.
    points: Vec<GpsPoint>,
}

/// One player's readings of one metric over a match, oldest first.
#[derive(Union)]
#[oai(one_of, discriminator_name = "metric")]
enum PlayerMetricSeries {
    #[oai(mapping = "heart_rate")]
    HeartRate(HeartRateSeries),
    #[oai(mapping = "distance")]
    Distance(DistanceSeries),
    #[oai(mapping = "gps")]
    Gps(GpsSeries),
}

#[derive(Object)]
struct MatchMetricsSummary {
    /// Only players whose watch recorded something.
    players: Vec<PlayerMetricsSummary>,
}

#[derive(ApiResponse)]
enum AppendMetricBatchResponse {
    /// Appended. The summary and series are read from their own endpoints.
    #[oai(status = 204)]
    Ok,

    #[oai(status = 400)]
    ValidationError(Json<ErrorMessage>),

    #[oai(status = 403)]
    Forbidden(Json<ErrorMessage>),

    #[oai(status = 404)]
    NotFound(Json<ErrorMessage>),
}

fn player_metrics_summary(w: dao::metrics::MetricsSummary) -> PlayerMetricsSummary {
    PlayerMetricsSummary {
        user_id: w.user_id,
        max_heart_rate_bpm: w.heart_rate.map(|h| h.max_bpm),
        avg_heart_rate_bpm: w
            .heart_rate
            .filter(|h| h.sample_count > 0)
            .map(|h| (h.sum_bpm as f64 / h.sample_count as f64).round() as u32),
        distance_m: w.distance_m,
        gps_heat_map_available: w.gps.is_some_and(|g| g.supports_heat_map()),
    }
}

pub(super) struct MetricsApi;

#[OpenApi]
impl MetricsApi {
    /// Append a batch of wearable-metric samples (heart rate today) for the
    /// calling device's own paired account, during a match.
    ///
    /// Scoped like `append_live_events` (the same paired-device identity —
    /// see `docs/garmin-live-scoring.md`), but with no match-admin check:
    /// unlike recording a goal, posting your own heart rate isn't an
    /// organiser action, and there's nothing to authorize beyond "this is
    /// really this account's own device" — `caller_uid` from the scoped
    /// token *is* the `user_id` samples are attributed to, never a
    /// caller-supplied id, so there's no way to post on anyone else's
    /// behalf.
    #[oai(
        path = "/matches/:match_id/metrics",
        method = "post",
        operation_id = "append_metric_batch"
    )]
    async fn append_metric_batch(
        &self,
        Data(dao): Data<&dao::Dao>,
        Data(device_touch): Data<&DeviceTouchCache>,
        AuthSchema(jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        input: Json<AppendMetricBatchInput>,
    ) -> Result<AppendMetricBatchResponse> {
        let caller_uid =
            require_uid_scoped(dao, device_touch, &jwt_data, Scope::LiveScoring).await?;

        let (started_at, samples) = match input.0 {
            AppendMetricBatchInput::HeartRate(b) => (
                b.started_at,
                dao::records::MetricSamplesRecord::HeartRate(
                    b.samples
                        .into_iter()
                        .map(|s| dao::records::HeartRateSampleRecord {
                            offset_s: s.offset_s,
                            bpm: s.bpm,
                        })
                        .collect(),
                ),
            ),
            AppendMetricBatchInput::Distance(b) => (
                b.started_at,
                dao::records::MetricSamplesRecord::Distance(
                    b.samples
                        .into_iter()
                        .map(|s| dao::records::DistanceSampleRecord {
                            offset_s: s.offset_s,
                            metres: s.metres,
                        })
                        .collect(),
                ),
            ),
            AppendMetricBatchInput::Gps(b) => (
                b.started_at,
                dao::records::MetricSamplesRecord::Gps(
                    b.samples
                        .into_iter()
                        .map(|s| dao::records::GpsSampleRecord {
                            offset_s: s.offset_s,
                            lat: s.lat,
                            lng: s.lng,
                            quality: s.quality,
                        })
                        .collect(),
                ),
            ),
        };

        let invalid = match &samples {
            dao::records::MetricSamplesRecord::HeartRate(_) => false,
            dao::records::MetricSamplesRecord::Distance(s) => {
                s.iter().any(|x| !x.metres.is_finite())
            }
            dao::records::MetricSamplesRecord::Gps(s) => s.iter().any(|x| {
                !(-90.0..=90.0).contains(&x.lat)
                    || !(-180.0..=180.0).contains(&x.lng)
                    || x.quality > 4
            }),
        };
        if invalid {
            return Ok(AppendMetricBatchResponse::ValidationError(Json(
                ErrorMessage {
                    message: "sample values out of range".into(),
                },
            )));
        }
        if samples.is_empty() {
            return Ok(AppendMetricBatchResponse::ValidationError(Json(
                ErrorMessage {
                    message: "samples must not be empty".into(),
                },
            )));
        }
        if samples.len() > MAX_METRIC_SAMPLES_PER_BATCH {
            return Ok(AppendMetricBatchResponse::ValidationError(Json(
                ErrorMessage {
                    message: format!(
                        "batch of {} exceeds the {MAX_METRIC_SAMPLES_PER_BATCH}-sample limit per request",
                        samples.len()
                    ),
                },
            )));
        }

        let Some(agg) = dao.get_match(&match_id).await.map_err(dao_internal)? else {
            return Ok(AppendMetricBatchResponse::NotFound(Json(ErrorMessage {
                message: "match not found".into(),
            })));
        };
        // Metrics are the caller's own, so they must be on the roster.
        if !agg
            .players
            .iter()
            .any(|p| p.user_id.as_deref() == Some(caller_uid.as_str()) && p.occupies_slot())
        {
            return Ok(AppendMetricBatchResponse::Forbidden(Json(ErrorMessage {
                message: "only players in the match can record metrics for it".into(),
            })));
        }

        let started_at = started_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let recorded_at = now_iso();
        dao.append_metric_batch(&match_id, &caller_uid, &started_at, samples, &recorded_at)
            .await
            .map_err(dao_internal)?;

        Ok(AppendMetricBatchResponse::Ok)
    }

    /// Heart rate and distance summaries for every player in a match whose
    /// watch recorded them.
    #[oai(
        path = "/matches/:match_id/metrics/summary",
        method = "get",
        operation_id = "get_match_metrics_summary"
    )]
    async fn get_match_metrics_summary(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
    ) -> Result<Json<MatchMetricsSummary>> {
        let players = dao
            .list_metrics_summaries(&match_id)
            .await
            .map_err(dao_internal)?
            .into_iter()
            .map(player_metrics_summary)
            .collect();
        Ok(Json(MatchMetricsSummary { players }))
    }

    /// One player's metrics summary for a match. All fields are empty when
    /// their watch recorded nothing.
    #[oai(
        path = "/matches/:match_id/players/:user_id/metrics/summary",
        method = "get",
        operation_id = "get_player_metrics_summary"
    )]
    async fn get_player_metrics_summary(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
    ) -> Result<Json<PlayerMetricsSummary>> {
        let summary = dao
            .get_metrics_summary(&match_id, &user_id)
            .await
            .map_err(dao_internal)?;
        Ok(Json(match summary {
            Some(w) => player_metrics_summary(w),
            None => PlayerMetricsSummary {
                user_id,
                max_heart_rate_bpm: None,
                avg_heart_rate_bpm: None,
                distance_m: None,
                gps_heat_map_available: false,
            },
        }))
    }

    /// One player's readings of a single metric for a match, each point with
    /// its own timestamp, for plotting. Ask for one metric at a time.
    /// `gps` is empty (`available: false`) unless the player's whole track is
    /// good enough for a heat map.
    #[oai(
        path = "/matches/:match_id/players/:user_id/metrics",
        method = "get",
        operation_id = "get_player_metric_series"
    )]
    async fn get_player_metric_series(
        &self,
        Data(dao): Data<&dao::Dao>,
        AuthSchema(_jwt_data): AuthSchema,
        Path(match_id): Path<String>,
        Path(user_id): Path<String>,
        Query(metric): Query<MetricKind>,
    ) -> Result<Json<PlayerMetricSeries>> {
        let at = |started_at: &str, offset_s: i64| -> Result<chrono::DateTime<chrono::Utc>> {
            let start = chrono::DateTime::parse_from_rfc3339(started_at)
                .map_err(|e| dao_internal(dao::DaoError::Malformed(e.to_string())))?;
            Ok(start.with_timezone(&chrono::Utc) + chrono::Duration::seconds(offset_s))
        };

        let key = match metric {
            MetricKind::HeartRate => dao::keys::Metric::HeartRate,
            MetricKind::Distance => dao::keys::Metric::Distance,
            MetricKind::Gps => dao::keys::Metric::Gps,
        };
        if matches!(metric, MetricKind::Gps) {
            let eligible = dao
                .get_metrics_summary(&match_id, &user_id)
                .await
                .map_err(dao_internal)?
                .and_then(|w| w.gps)
                .is_some_and(|g| g.supports_heat_map());
            if !eligible {
                return Ok(Json(PlayerMetricSeries::Gps(GpsSeries {
                    available: false,
                    points: vec![],
                })));
            }
        }

        let batches = dao
            .list_metric_batches(&match_id, &user_id, key)
            .await
            .map_err(dao_internal)?;
        let mut heart_rate = Vec::new();
        let mut distance = Vec::new();
        let mut gps = Vec::new();
        for batch in batches {
            match batch.samples {
                dao::records::MetricSamplesRecord::HeartRate(samples) => {
                    for s in samples {
                        heart_rate.push(HeartRatePoint {
                            at: at(&batch.started_at, s.offset_s)?,
                            bpm: s.bpm,
                        });
                    }
                }
                dao::records::MetricSamplesRecord::Distance(samples) => {
                    for s in samples {
                        distance.push(DistancePoint {
                            at: at(&batch.started_at, s.offset_s)?,
                            metres: s.metres,
                        });
                    }
                }
                dao::records::MetricSamplesRecord::Gps(samples) => {
                    for s in samples
                        .into_iter()
                        .filter(|s| s.quality >= dao::metrics::GPS_QUALITY_GOOD)
                    {
                        gps.push(GpsPoint {
                            at: at(&batch.started_at, s.offset_s)?,
                            lat: s.lat,
                            lng: s.lng,
                        });
                    }
                }
            }
        }
        Ok(Json(match metric {
            MetricKind::HeartRate => {
                PlayerMetricSeries::HeartRate(HeartRateSeries { points: heart_rate })
            }
            MetricKind::Distance => {
                PlayerMetricSeries::Distance(DistanceSeries { points: distance })
            }
            MetricKind::Gps => PlayerMetricSeries::Gps(GpsSeries {
                available: true,
                points: gps,
            }),
        }))
    }
}
