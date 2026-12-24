//! Match series operations: create, get, the two guarded updates the
//! `materialize_series` workflow drives generation forward with
//! (`bump_series_occurrences_generated`, `update_series_status`), and the
//! occurrence claim/list operations that make generation idempotent and
//! queryable. Actually generating a series' occurrences into independent
//! matches is not part of this module — that's `agon_worker`'s
//! `materialize_series` workflow, via the ordinary `Dao::create_match` every
//! other match creation path uses.
//!
//! Idempotency note: generation used to derive each occurrence's match id
//! from `(series_id, index)` via a hash, so a retried activity would land on
//! the same id and hit `Conflict` instead of duplicating. That's gone —
//! occurrence match ids are now ordinary random ids (`agon_services_core::id::new_id`),
//! and idempotency instead comes from [`Dao::claim_series_occurrence`]: a
//! conditional-put "claim" item, keyed on the occurrence's `starts_at` rather
//! than its index (so two occurrences a date-math bug computed onto the same
//! instant collide on this key instead of silently both generating, which an
//! index-keyed scheme couldn't catch), written *before* the match itself. A
//! retry that loses the claim's conditional put reads back whichever match id
//! the winning attempt offered and proceeds with that one instead of minting
//! a second. This item collection is also now the source for
//! [`Dao::list_series_occurrences`] — "what has this series generated, and
//! when" — which the hash scheme gave no way to answer short of scanning for
//! matches by `series_id`.

use aws_sdk_dynamodb::error::SdkError;
use aws_sdk_dynamodb::operation::put_item::PutItemError;
use aws_sdk_dynamodb::types::AttributeValue;

use super::client::Dao;
use super::error::{DaoError, DaoResult};
use super::is_update_conditional_failure;
use super::item::{ATTR_PK, ATTR_SK, from_item, s, to_item};
use super::keys::{Pk, Sk};
use super::page::Page;
use super::records::{HeaderPhotoRecord, LocationRecord, SeriesOccurrenceRecord, SeriesRecord};

pub const TYPE_SERIES: &str = "series";
pub const TYPE_SERIES_OCCURRENCE: &str = "series_occurrence";

/// The series template fields to overwrite; `None` leaves one unchanged.
#[derive(Debug, Default)]
pub struct SeriesTemplateUpdate {
    pub name: Option<String>,
    pub description: Option<String>,
    pub location: Option<LocationRecord>,
    pub first_occurrence_starts_at: Option<String>,
    pub header_photos: Option<Vec<HeaderPhotoRecord>>,
}

impl Dao {
    /// Create a series meta item. `Conflict` if the series id already exists.
    #[tracing::instrument(skip(self, series), fields(series_id = %series.id))]
    pub async fn create_series(&self, series: &SeriesRecord) -> DaoResult<()> {
        let item = to_item(
            &Pk::Series(series.id.clone()),
            &Sk::Meta,
            TYPE_SERIES,
            series,
        )?;

        let result = self
            .client
            .put_item()
            .table_name(self.table())
            .set_item(Some(item))
            .condition_expression("attribute_not_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .send()
            .await;

        match result {
            Ok(_) => Ok(()),
            Err(e) if is_put_conditional_failure(&e) => Err(DaoError::Conflict(format!(
                "series {} already exists",
                series.id
            ))),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Fetch a series by id. `None` if absent.
    #[tracing::instrument(skip(self))]
    pub async fn get_series(&self, series_id: &str) -> DaoResult<Option<SeriesRecord>> {
        let out = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Series(series_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        match out.item {
            Some(item) => Ok(Some(from_item(item)?)),
            None => Ok(None),
        }
    }

    /// Change the template that later occurrences are generated from.
    /// Already-generated matches are untouched. `NotFound` if the series
    /// doesn't exist.
    #[tracing::instrument(skip(self, update))]
    pub async fn update_series_template(
        &self,
        series_id: &str,
        update: SeriesTemplateUpdate,
    ) -> DaoResult<()> {
        let mut fields: Vec<(&str, AttributeValue)> = Vec::new();
        if let Some(name) = update.name {
            fields.push(("name", s(name)));
        }
        if let Some(description) = update.description {
            fields.push(("description", s(description)));
        }
        if let Some(location) = update.location {
            fields.push(("location", to_attr(&location)?));
        }
        if let Some(starts_at) = update.first_occurrence_starts_at {
            fields.push(("first_occurrence_starts_at", s(starts_at)));
        }
        if let Some(photos) = update.header_photos {
            fields.push(("header_photos", to_attr(&photos)?));
        }
        if fields.is_empty() {
            return Ok(());
        }

        let expression = (0..fields.len())
            .map(|i| format!("#f{i} = :f{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut request = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Series(series_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression(format!("SET {expression}"))
            .condition_expression("attribute_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK);
        for (i, (field, value)) in fields.into_iter().enumerate() {
            request = request
                .expression_attribute_names(format!("#f{i}"), field)
                .expression_attribute_values(format!(":f{i}"), value);
        }
        match request.send().await {
            Ok(_) => Ok(()),
            Err(e) if is_update_conditional_failure(&e) => {
                Err(DaoError::NotFound(format!("series {series_id} not found")))
            }
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Claim one series occurrence's generation slot: a conditional put
    /// (`attribute_not_exists`) of `occurrence` at
    /// `SERIES#<seriesId>` / `OCCURRENCE#<startsAt>`.
    ///
    /// Returns the record now actually stored at that slot — `occurrence`
    /// itself if this call's put won the race, or whatever an earlier attempt
    /// already wrote if it didn't. The caller must always use the *returned*
    /// `match_id`, never the one it passed in: that substitution is the whole
    /// mechanism that keeps a retried `materialize_series` activity from
    /// generating one occurrence as two different matches. `occurrence`'s own
    /// `match_id` should be a fresh id the caller is only *offering* — nothing
    /// durable should reference it anywhere until this call confirms it won.
    ///
    /// Idempotent by construction rather than by any special-casing here: a
    /// retry passes the same `(series_id, starts_at)` and a *different* fresh
    /// `match_id` offer (it has no way to know the first attempt's), and still
    /// converges, because every caller reads the claim back out of the
    /// returned record rather than trusting what it sent in.
    #[tracing::instrument(skip(self, occurrence), fields(series_id = %occurrence.series_id, starts_at = %occurrence.starts_at))]
    pub async fn claim_series_occurrence(
        &self,
        occurrence: &SeriesOccurrenceRecord,
    ) -> DaoResult<SeriesOccurrenceRecord> {
        let item = to_item(
            &Pk::Series(occurrence.series_id.clone()),
            &Sk::Occurrence(occurrence.starts_at.clone()),
            TYPE_SERIES_OCCURRENCE,
            occurrence,
        )?;

        let result = self
            .client
            .put_item()
            .table_name(self.table())
            .set_item(Some(item))
            .condition_expression("attribute_not_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .send()
            .await;

        match result {
            Ok(_) => Ok(occurrence.clone()),
            Err(e) if is_put_conditional_failure(&e) => {
                let out = self
                    .client
                    .get_item()
                    .table_name(self.table())
                    .key(
                        ATTR_PK,
                        s(Pk::Series(occurrence.series_id.clone()).to_string()),
                    )
                    .key(
                        ATTR_SK,
                        s(Sk::Occurrence(occurrence.starts_at.clone()).to_string()),
                    )
                    .send()
                    .await
                    .map_err(|e| DaoError::Dynamo(e.to_string()))?;
                match out.item {
                    Some(item) => Ok(from_item(item)?),
                    None => Err(DaoError::Dynamo(format!(
                        "series {} occurrence claim at {} vanished after a conditional-put conflict",
                        occurrence.series_id, occurrence.starts_at
                    ))),
                }
            }
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// List a series' claimed occurrences, ordered by `starts_at` (the SK),
    /// paginated — "what has this series generated, and when." Includes the
    /// first occurrence (claimed synchronously at series-creation time)
    /// alongside every one `materialize_series` has generated so far.
    ///
    /// Paginated because this collection isn't bounded in practice: an
    /// indefinite (`Never`) series keeps generating claims for as long as it
    /// runs, and nothing ever prunes a bounded series' claims either — so a
    /// long-lived series' occurrence count has no ceiling to size an
    /// unpaginated read against. Same `query_page` + begins_with pattern as
    /// `Dao::list_team_members`/`Dao::list_feed`.
    #[tracing::instrument(skip(self))]
    pub async fn list_series_occurrences(
        &self,
        series_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> DaoResult<Page<SeriesOccurrenceRecord>> {
        self.query_page(
            self.client
                .query()
                .table_name(self.table())
                .key_condition_expression("#pk = :pk AND begins_with(SK, :sk)")
                .expression_attribute_names("#pk", ATTR_PK)
                .expression_attribute_values(":pk", s(Pk::Series(series_id.into()).to_string()))
                .expression_attribute_values(":sk", s(Sk::occurrence_prefix())),
            cursor,
            limit,
        )
        .await
    }

    /// Bump `occurrences_generated` from `expected` to `expected + 1`,
    /// guarded on it still reading `expected` — the same "expected old
    /// value" idempotency guard as e.g. `Dao::put_rating`'s
    /// `rating_update`. `materialize_series` calls this once per occurrence
    /// it generates, with `expected` = that occurrence's 0-based index (the
    /// count already generated before it). A retry of the same activity
    /// (redelivery, or a resumed workflow replaying past an occurrence it
    /// already created) calls this again with the same `expected`; by then
    /// the stored value has moved on, so the condition fails — treated as
    /// success, not a double count, since the bump this call wanted has
    /// already happened.
    #[tracing::instrument(skip(self))]
    pub async fn bump_series_occurrences_generated(
        &self,
        series_id: &str,
        expected: u32,
    ) -> DaoResult<()> {
        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Series(series_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression("SET occurrences_generated = :new")
            .condition_expression("attribute_exists(#pk) AND occurrences_generated = :expected")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_values(":new", AttributeValue::N((expected + 1).to_string()))
            .expression_attribute_values(":expected", AttributeValue::N(expected.to_string()))
            .send()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(e) if is_update_conditional_failure(&e) => Ok(()),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Move a series from status `from` to `to`, guarded on it still reading
    /// `from` — same idempotency role as
    /// [`Self::bump_series_occurrences_generated`]. `materialize_series`
    /// uses this once, at the end of a successful run, to flip
    /// `"generating"` → `"active"`; a replay/retry of that final step finds
    /// the status already moved on and is a no-op success rather than an
    /// error.
    #[tracing::instrument(skip(self))]
    pub async fn update_series_status(
        &self,
        series_id: &str,
        from: &str,
        to: &str,
    ) -> DaoResult<()> {
        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Series(series_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression("SET #status = :to")
            .condition_expression("attribute_exists(#pk) AND #status = :from")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_names("#status", "status")
            .expression_attribute_values(":to", s(to))
            .expression_attribute_values(":from", s(from))
            .send()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(e) if is_update_conditional_failure(&e) => Ok(()),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Grant `uid` `Admin` authority over a series, or revoke it (an absent
    /// `authority` entry), by setting or removing their one entry in the
    /// map — same shape as `Dao::set_match_player_role`. Never used for
    /// `Owner`: a series has no ownership transfer, so `created_by_user_id`
    /// stays the permanent owner and is never written into `authority`
    /// itself (see `SeriesRecord::authority`'s doc comment). Conditioned
    /// only on the series existing — unlike the match version there's no
    /// owner-entry in this map to guard against clobbering.
    #[tracing::instrument(skip(self))]
    pub async fn set_series_user_role(
        &self,
        series_id: &str,
        uid: &str,
        role: Option<super::records::MatchPlayerRole>,
    ) -> DaoResult<()> {
        let mut request = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Series(series_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .condition_expression("attribute_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_names("#uid", uid);
        request = match role {
            Some(role) => request
                .update_expression("SET authority.#uid = :role")
                .expression_attribute_values(":role", to_attr(&role)?),
            None => request.update_expression("REMOVE authority.#uid"),
        };
        let result = request.send().await;
        match result {
            Ok(_) => Ok(()),
            Err(e) if is_update_conditional_failure(&e) => {
                Err(DaoError::NotFound(format!("series {series_id} not found")))
            }
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }
}

/// Serialize any record value into a DynamoDB AttributeValue (nested map/list).
fn to_attr<T: serde::Serialize>(value: &T) -> DaoResult<AttributeValue> {
    Ok(serde_dynamo::to_attribute_value(value)?)
}

fn is_put_conditional_failure(err: &SdkError<PutItemError>) -> bool {
    matches!(
        err,
        SdkError::ServiceError(se)
            if matches!(
                se.err(),
                PutItemError::ConditionalCheckFailedException(_)
            )
    )
}
