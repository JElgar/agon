//! Raw wearable-metric batches (heart rate today; later GPS/cadence/...)
//! posted by a paired device during a match, plus the incremental heart-rate
//! summary derived from them.
//!
//! Unlike `StatContributionRecord`'s sport-specific `counters`, which
//! `Dao::reconcile_match_contribution` fully recomputes from the match's
//! confirmed score every time, a wearable metric arrives as a live stream
//! throughout the match itself — there's no "current state" to recompute
//! from, only an accumulating total. So the raw batch and its derived
//! summary are both written here, independently of the stats reconciler
//! (which only carries `heart_rate` forward — see its doc comment).

use aws_sdk_dynamodb::types::AttributeValue;

use super::client::Dao;
use super::error::{DaoError, DaoResult};
use super::is_update_conditional_failure;
use super::item::{ATTR_PK, ATTR_SK, from_item, item_sk, s, to_item};
use super::keys::{Metric, Pk, Sk};
use super::records::{
    DistanceSampleRecord, GpsContributionRecord, GpsSampleRecord, HeartRateContributionRecord,
    HeartRateSampleRecord, MetricBatchRecord, MetricSamplesRecord, StatContributionRecord,
};

/// Type tag for a raw metric-batch item.
pub const TYPE_METRIC_BATCH: &str = "metric_batch";

/// A GPS fix counts as good at Connect IQ's top quality band.
pub const GPS_QUALITY_GOOD: u8 = 4;

/// A heat map needs at least this many fixes (5 minutes at one per 5s) and
/// at least this share of them good quality; fewer or noisier tracks are too
/// blurry to say anything about where a player was.
pub const HEAT_MAP_MIN_FIXES: u64 = 60;
pub const HEAT_MAP_MIN_GOOD_SHARE: f64 = 0.8;

impl GpsContributionRecord {
    pub fn supports_heat_map(&self) -> bool {
        self.fix_count >= HEAT_MAP_MIN_FIXES
            && self.good_count as f64 >= HEAT_MAP_MIN_GOOD_SHARE * self.fix_count as f64
    }
}

/// One player's wearable-derived figures for a match.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsSummary {
    pub user_id: String,
    pub heart_rate: Option<HeartRateContributionRecord>,
    pub distance_m: Option<f64>,
    pub gps: Option<GpsContributionRecord>,
}

impl MetricsSummary {
    /// `None` when the contribution carries no metrics (a plain box-score
    /// contribution).
    fn from_contribution(user_id: String, rec: StatContributionRecord) -> Option<Self> {
        if rec.heart_rate.is_none() && rec.distance_m.is_none() && rec.gps.is_none() {
            return None;
        }
        Some(MetricsSummary {
            user_id,
            heart_rate: rec.heart_rate,
            distance_m: rec.distance_m,
            gps: rec.gps,
        })
    }
}

impl Dao {
    /// Append one batch of wearable-metric samples for a player. Always a
    /// plain append — unlike live-scoring events, samples never conflict
    /// with each other, so there's no `expected_last_seq`-style gate; a
    /// retry that resends the same `started_at` just overwrites the same
    /// item with the same content.
    ///
    /// Also folds the batch into this player's running summary on
    /// `StatContributionRecord` (heart rate, distance or GPS fix counts) —
    /// deliberately
    /// a second, best-effort write rather than bundled into one
    /// `TransactWriteItems` with the batch put: the max-bpm update below is
    /// itself conditional (it only applies when the batch actually beats
    /// the stored max) and a `TransactWriteItems` member failing its
    /// condition cancels the *whole* transaction, which would wrongly also
    /// drop the raw batch and the sum/count update whenever a batch simply
    /// doesn't contain a new max. Same reasoning as `update_best_figures`'s
    /// own best-effort update outside `reconcile_match_contribution`'s
    /// transaction.
    #[tracing::instrument(skip(self, samples))]
    pub async fn append_metric_batch(
        &self,
        match_id: &str,
        user_id: &str,
        started_at: &str,
        samples: MetricSamplesRecord,
        recorded_at: &str,
    ) -> DaoResult<()> {
        if samples.is_empty() {
            return Err(DaoError::Malformed("no samples to append".into()));
        }

        let metric = samples.metric();
        let record = MetricBatchRecord {
            user_id: user_id.to_string(),
            started_at: started_at.to_string(),
            samples,
            recorded_at: recorded_at.to_string(),
        };
        let item = to_item(
            &Pk::Match(match_id.into()),
            &Sk::MetricBatch {
                metric,
                user_id: user_id.into(),
                started_at: started_at.into(),
            },
            TYPE_METRIC_BATCH,
            &record,
        )?;
        let put = self
            .client
            .put_item()
            .table_name(self.table())
            .set_item(Some(item))
            .condition_expression("attribute_not_exists(SK)")
            .send()
            .await;
        match put {
            Ok(_) => {}
            // The device resent a batch it already got through: the raw item
            // and its summary contribution are both already in, so adding the
            // summary again would double count it.
            Err(e) if is_put_conditional_failure(&e) => return Ok(()),
            Err(e) => return Err(DaoError::Dynamo(e.to_string())),
        }

        match &record.samples {
            MetricSamplesRecord::HeartRate(s) => {
                self.apply_heart_rate_batch(match_id, user_id, s).await?
            }
            MetricSamplesRecord::Distance(s) => {
                self.apply_distance_batch(match_id, user_id, s).await?
            }
            MetricSamplesRecord::Gps(s) => self.apply_gps_batch(match_id, user_id, s).await?,
        }
        Ok(())
    }

    /// Fold one batch's samples into this player's running heart-rate
    /// contribution: an unconditional `ADD` on `sum_bpm`/`sample_count`
    /// (always correct, never fails), plus a best-effort conditional `SET`
    /// on `max_bpm` that only applies when the batch's own max beats the
    /// stored one — a `ConditionalCheckFailedException` there just means
    /// this batch didn't set a new high, not an error (same pattern as
    /// `update_best_figures`).
    ///
    /// Both updates create the `StatContributionRecord` item (and its
    /// `heart_rate` map) if it doesn't exist yet — routine the first time a
    /// watch posts heart-rate for a match that hasn't been reconciled yet
    /// (an in-progress, unconfirmed match has no contribution item at all
    /// otherwise). See `StatContributionRecord`'s doc comment for why its
    /// other fields default on deserialize to tolerate that.
    async fn apply_heart_rate_batch(
        &self,
        match_id: &str,
        user_id: &str,
        samples: &[HeartRateSampleRecord],
    ) -> DaoResult<()> {
        let pk = s(Pk::Match(match_id.into()).to_string());
        let sk = s(Sk::StatContribution(user_id.into()).to_string());

        let count = samples.len() as u64;
        let sum_bpm: u64 = samples.iter().map(|smp| u64::from(smp.bpm)).sum();
        let batch_max = samples.iter().map(|smp| smp.bpm).max().unwrap_or(0);

        // DynamoDB can't `ADD` into a nested path whose parent map doesn't
        // exist (nor `SET` and `ADD` overlapping paths in one expression), so
        // create the zeroed map first, then add into it.
        let zeroed = AttributeValue::M(
            ["max_bpm", "sum_bpm", "sample_count"]
                .into_iter()
                .map(|k| (k.to_string(), AttributeValue::N("0".to_string())))
                .collect(),
        );
        self.client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, pk.clone())
            .key(ATTR_SK, sk.clone())
            .update_expression("SET heart_rate = if_not_exists(heart_rate, :zeroed)")
            .expression_attribute_values(":zeroed", zeroed)
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;

        self.client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, pk.clone())
            .key(ATTR_SK, sk.clone())
            .update_expression("ADD heart_rate.sum_bpm :sum, heart_rate.sample_count :count")
            .expression_attribute_values(":sum", AttributeValue::N(sum_bpm.to_string()))
            .expression_attribute_values(":count", AttributeValue::N(count.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;

        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, pk)
            .key(ATTR_SK, sk)
            .update_expression("SET heart_rate.max_bpm = :new")
            .condition_expression("heart_rate.max_bpm < :new")
            .expression_attribute_values(":new", AttributeValue::N(batch_max.to_string()))
            .send()
            .await;
        match result {
            Ok(_) => {}
            Err(e) if is_update_conditional_failure(&e) => {}
            Err(e) => return Err(DaoError::Dynamo(e.to_string())),
        }
        Ok(())
    }

    /// Add one batch's metres to this player's running `distance_m`.
    async fn apply_distance_batch(
        &self,
        match_id: &str,
        user_id: &str,
        samples: &[DistanceSampleRecord],
    ) -> DaoResult<()> {
        let metres: f64 = samples.iter().map(|smp| smp.metres.max(0.0)).sum();
        self.client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::StatContribution(user_id.into()).to_string()))
            .update_expression("ADD distance_m :m")
            .expression_attribute_values(":m", AttributeValue::N(metres.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(())
    }

    /// Add one batch's fix counts to this player's running GPS summary.
    async fn apply_gps_batch(
        &self,
        match_id: &str,
        user_id: &str,
        samples: &[GpsSampleRecord],
    ) -> DaoResult<()> {
        let pk = s(Pk::Match(match_id.into()).to_string());
        let sk = s(Sk::StatContribution(user_id.into()).to_string());
        let fixes = samples.len();
        let good = samples
            .iter()
            .filter(|p| p.quality >= GPS_QUALITY_GOOD)
            .count();
        let zeroed = AttributeValue::M(
            ["fix_count", "good_count"]
                .into_iter()
                .map(|k| (k.to_string(), AttributeValue::N("0".to_string())))
                .collect(),
        );
        self.client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, pk.clone())
            .key(ATTR_SK, sk.clone())
            .update_expression("SET gps = if_not_exists(gps, :zeroed)")
            .expression_attribute_values(":zeroed", zeroed)
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        self.client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, pk)
            .key(ATTR_SK, sk)
            .update_expression("ADD gps.fix_count :fixes, gps.good_count :good")
            .expression_attribute_values(":fixes", AttributeValue::N(fixes.to_string()))
            .expression_attribute_values(":good", AttributeValue::N(good.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(())
    }

    /// One player's metrics summary for a match, or `None` when their watch
    /// recorded nothing.
    #[tracing::instrument(skip(self))]
    pub async fn get_metrics_summary(
        &self,
        match_id: &str,
        user_id: &str,
    ) -> DaoResult<Option<MetricsSummary>> {
        let out = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::StatContribution(user_id.into()).to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        let Some(item) = out.item else {
            return Ok(None);
        };
        let rec: StatContributionRecord = from_item(item)?;
        Ok(MetricsSummary::from_contribution(user_id.to_string(), rec))
    }

    /// Every player's metrics summary for a match: heart rate, distance and
    /// GPS fix counts from their `StatContributionRecord`, for players who
    /// have any.
    #[tracing::instrument(skip(self))]
    pub async fn list_metrics_summaries(&self, match_id: &str) -> DaoResult<Vec<MetricsSummary>> {
        let out = self
            .client
            .query()
            .table_name(self.table())
            .key_condition_expression("#pk = :pk AND begins_with(SK, :sk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_values(":pk", s(Pk::Match(match_id.into()).to_string()))
            .expression_attribute_values(":sk", s(Sk::stat_contribution_prefix()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;

        let mut summaries = Vec::new();
        for item in out.items.unwrap_or_default() {
            let Sk::StatContribution(user_id) = item_sk(&item)? else {
                continue;
            };
            let rec: StatContributionRecord = from_item(item)?;
            summaries.extend(MetricsSummary::from_contribution(user_id, rec));
        }
        Ok(summaries)
    }

    /// One player's batches of one kind for a match, oldest first.
    #[tracing::instrument(skip(self))]
    pub async fn list_metric_batches(
        &self,
        match_id: &str,
        user_id: &str,
        metric: Metric,
    ) -> DaoResult<Vec<MetricBatchRecord>> {
        // A long recording can run past DynamoDB's 1 MB page, so follow
        // `last_evaluated_key` until the player's whole trace is read.
        let mut batches = Vec::new();
        let mut start_key = None;
        loop {
            let out = self
                .client
                .query()
                .table_name(self.table())
                .key_condition_expression("#pk = :pk AND begins_with(SK, :sk)")
                .expression_attribute_names("#pk", ATTR_PK)
                .expression_attribute_values(":pk", s(Pk::Match(match_id.into()).to_string()))
                .expression_attribute_values(":sk", s(Sk::metric_player_prefix(metric, user_id)))
                .set_exclusive_start_key(start_key)
                .send()
                .await
                .map_err(|e| DaoError::Dynamo(e.to_string()))?;

            for item in out.items.unwrap_or_default() {
                batches.push(from_item(item)?);
            }
            start_key = out.last_evaluated_key;
            if start_key.is_none() {
                break;
            }
        }
        Ok(batches)
    }
}

fn is_put_conditional_failure(
    err: &aws_sdk_dynamodb::error::SdkError<aws_sdk_dynamodb::operation::put_item::PutItemError>,
) -> bool {
    use aws_sdk_dynamodb::{error::SdkError, operation::put_item::PutItemError};
    matches!(
        err,
        SdkError::ServiceError(se)
            if matches!(se.err(), PutItemError::ConditionalCheckFailedException(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_sample_type_tag_is_stable() {
        // Pinned so a future rename is a deliberate, reviewed change — the
        // `type` attribute is read back by nothing today, but other `TYPE_*`
        // tags in this DAO are relied on by debugging/ops queries.
        assert_eq!(TYPE_METRIC_BATCH, "metric_batch");
    }

    #[test]
    fn heat_map_needs_enough_good_fixes() {
        let g = |fix_count, good_count| GpsContributionRecord {
            fix_count,
            good_count,
        };
        assert!(g(100, 80).supports_heat_map());
        assert!(!g(100, 79).supports_heat_map());
        assert!(!g(59, 59).supports_heat_map());
        assert!(!g(0, 0).supports_heat_map());
    }
}
