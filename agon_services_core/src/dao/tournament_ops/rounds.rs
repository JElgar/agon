//! Allocating a rotating round and committing its match are a single operation.
//! Only the first conversion creates a tournament and attaches round zero.
use std::collections::HashMap;

use aws_sdk_dynamodb::error::SdkError;
use aws_sdk_dynamodb::operation::transact_write_items::TransactWriteItemsError;
use aws_sdk_dynamodb::types::{AttributeValue, Put, TransactWriteItem, Update};

use crate::dao::item::{ATTR_GSI1PK, ATTR_PK, ATTR_SK, s};
use crate::dao::keys::{Pk, Sk};
use crate::dao::records::{
    ConfirmedScoreRecord, MatchPlayerRecord, MatchRecord, TournamentEntryRecord,
    TournamentFormatRecord, TournamentRecord, TournamentRoundInfo,
};
use crate::dao::{
    Dao, DaoError, DaoResult, describe_transact_error, is_transaction_conditional_failure,
};

pub struct RoundConversion<'a> {
    pub source: &'a MatchRecord,
    pub score: ConfirmedScoreRecord,
    pub added_by: &'a str,
}

impl Dao {
    /// Direct rounds use the existing pool. Conversions bring the joined
    /// roster across, including guests, and settle their source match.
    pub async fn create_rotating_round(
        &self,
        mut tournament: TournamentRecord,
        next: &mut MatchRecord,
        players: &[MatchPlayerRecord],
        conversion: Option<RoundConversion<'_>>,
    ) -> DaoResult<()> {
        if tournament.format != TournamentFormatRecord::Rotating
            || tournament.status != "in_progress"
        {
            return Err(DaoError::Conflict(
                "expected a running rotating tournament".into(),
            ));
        }
        let first = conversion
            .as_ref()
            .is_some_and(|c| c.source.tournament_id.is_none());
        // Converting a standalone match makes the source round zero.
        let round = if first { 1 } else { tournament.next_round };
        let following = round
            .checked_add(1)
            .ok_or_else(|| DaoError::Conflict("round number limit reached".into()))?;
        next.tournament_id = Some(tournament.id.clone());
        next.tournament_round = Some(TournamentRoundInfo { round, slot: 0 });
        let mut writes = self.match_creation_items(next, players)?;
        let mut added = 0;
        if let Some(conversion) = conversion {
            writes.push(self.finish_round(&tournament.id, &conversion)?);
            let entries = self
                .missing_entries(
                    &tournament.id,
                    players,
                    conversion.added_by,
                    &next.created_at,
                    first,
                )
                .await?;
            added = entries.len() as u64;
            for entry in entries {
                writes.push(self.entry_put(&entry)?);
            }
        }
        if first {
            if tournament
                .max_teams
                .is_some_and(|max| added > u64::from(max))
            {
                return Err(DaoError::Conflict("tournament player pool is full".into()));
            }
            tournament.next_round = following;
            tournament.entry_count = added;
            let put = Put::builder()
                .table_name(self.table())
                .set_item(Some(Self::tournament_item(&tournament)?))
                .condition_expression("attribute_not_exists(PK)")
                .build()
                .map_err(|e| DaoError::Dynamo(e.to_string()))?;
            writes.push(TransactWriteItem::builder().put(put).build());
        } else {
            writes.push(self.advance_round(&tournament, following, added)?);
        }
        // Splitting this transaction would leave partial rounds on failure.
        if writes.len() > 100 {
            return Err(DaoError::Conflict(
                "roster too large to create this round atomically".into(),
            ));
        }
        let result = self
            .client
            .transact_write_items()
            .set_transact_items(Some(writes))
            .send()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(e) if is_transaction_conditional_failure(&e) || transaction_conflict(&e) => {
                Err(DaoError::Conflict(
                    "the match or tournament changed, refresh before retrying".into(),
                ))
            }
            Err(e) => Err(DaoError::Dynamo(describe_transact_error(&e))),
        }
    }

    /// Turns a scheduled match into an open rotating tournament with no
    /// rounds. The joined roster becomes the pool and the match is
    /// cancelled, all in one transaction.
    pub async fn create_open_rotating_tournament_from_match(
        &self,
        mut tournament: TournamentRecord,
        source: &MatchRecord,
        players: &[MatchPlayerRecord],
        added_by: &str,
    ) -> DaoResult<()> {
        if tournament.format != TournamentFormatRecord::Rotating || tournament.status != "open" {
            return Err(DaoError::Conflict(
                "expected an open rotating tournament".into(),
            ));
        }
        let entries = self
            .missing_entries(
                &tournament.id,
                players,
                added_by,
                &tournament.created_at,
                true,
            )
            .await?;
        tournament.entry_count = entries.len() as u64;
        let mut writes = vec![self.cancel_scheduled_match(&source.id)?];
        let put = Put::builder()
            .table_name(self.table())
            .set_item(Some(Self::tournament_item(&tournament)?))
            .condition_expression("attribute_not_exists(PK)")
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        writes.push(TransactWriteItem::builder().put(put).build());
        for entry in &entries {
            writes.push(self.entry_put(entry)?);
        }
        if writes.len() > 100 {
            return Err(DaoError::Conflict(
                "roster too large to convert atomically".into(),
            ));
        }
        match self
            .client
            .transact_write_items()
            .set_transact_items(Some(writes))
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(e) if is_transaction_conditional_failure(&e) || transaction_conflict(&e) => Err(
                DaoError::Conflict("the match changed, refresh before retrying".into()),
            ),
            Err(e) => Err(DaoError::Dynamo(describe_transact_error(&e))),
        }
    }

    fn cancel_scheduled_match(&self, match_id: &str) -> DaoResult<TransactWriteItem> {
        let update = Update::builder()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.to_owned()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .expression_attribute_names("#status", "status")
            .expression_attribute_names("#tid", "tournament_id")
            .expression_attribute_values(":cancelled", s("cancelled"))
            .expression_attribute_values(":scheduled", s("scheduled"))
            .condition_expression("#status = :scheduled AND attribute_not_exists(#tid)")
            .update_expression("SET #status = :cancelled")
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(TransactWriteItem::builder().update(update).build())
    }

    /// DynamoDB permits one action per item. Reserve the number and
    /// increment the pool count together on the tournament metadata row.
    fn advance_round(
        &self,
        t: &TournamentRecord,
        following: u32,
        added: u64,
    ) -> DaoResult<TransactWriteItem> {
        let mut update = Update::builder()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(t.id.clone()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .expression_attribute_names("#status", "status")
            .expression_attribute_names("#format", "format")
            .expression_attribute_values(":running", s("in_progress"))
            .expression_attribute_values(":rotating", s("rotating"))
            .expression_attribute_values(":expected", AttributeValue::N(t.next_round.to_string()))
            .expression_attribute_values(":following", AttributeValue::N(following.to_string()));
        let mut guard =
            String::from("#status = :running AND #format = :rotating AND next_round = :expected");
        let mut expr = String::from("SET next_round = :following");
        if added > 0 {
            let count = t.entry_count + added;
            if t.max_teams.is_some_and(|max| count > u64::from(max)) {
                return Err(DaoError::Conflict("tournament player pool is full".into()));
            }
            guard.push_str(" AND entry_count = :old AND (attribute_not_exists(max_teams) OR max_teams >= :count)");
            expr.push_str(", entry_count = :count");
            update = update
                .expression_attribute_values(":old", AttributeValue::N(t.entry_count.to_string()))
                .expression_attribute_values(":count", AttributeValue::N(count.to_string()));
        }
        let update = update
            .condition_expression(guard)
            .update_expression(expr)
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(TransactWriteItem::builder().update(update).build())
    }

    /// No read for the initial pool. In later rounds, read the roster keys
    /// together and avoid re-inserting existing entrants or changing names.
    async fn missing_entries(
        &self,
        tournament_id: &str,
        players: &[MatchPlayerRecord],
        added_by: &str,
        now: &str,
        first: bool,
    ) -> DaoResult<Vec<TournamentEntryRecord>> {
        let mut candidates = HashMap::new();
        for p in players.iter().filter(|p| p.has_joined()) {
            let id = p.user_id.as_deref().unwrap_or(&p.player_id);
            candidates.entry(id).or_insert(p);
        }
        if !first && !candidates.is_empty() {
            let pk = s(Pk::Tournament(tournament_id.into()).to_string());
            let keys = candidates
                .keys()
                .map(|id| {
                    HashMap::from([
                        (ATTR_PK.to_owned(), pk.clone()),
                        (
                            ATTR_SK.to_owned(),
                            s(Sk::Entry((*id).to_owned()).to_string()),
                        ),
                    ])
                })
                .collect();
            for item in self
                .batch_get_with_consistency(keys, Some("entrant_id"), true)
                .await?
            {
                if let Some(AttributeValue::S(id)) = item.get("entrant_id") {
                    candidates.remove(id.as_str());
                }
            }
        }
        Ok(candidates
            .into_iter()
            .map(|(id, p)| TournamentEntryRecord {
                tournament_id: tournament_id.into(),
                entrant_id: id.into(),
                status: "accepted".into(),
                seed: None,
                squad: None,
                display_name: p
                    .user_id
                    .is_none()
                    .then(|| p.display_name.clone().unwrap_or_default()),
                added_by_user_id: added_by.into(),
                joined_via: None,
                created_at: now.into(),
            })
            .collect())
    }

    fn finish_round(
        &self,
        tournament_id: &str,
        conversion: &RoundConversion<'_>,
    ) -> DaoResult<TransactWriteItem> {
        let match_id = &conversion.source.id;
        let mut expr = String::from("SET #status = :done, #cs = :cs REMOVE #ps");
        let mut req = Update::builder()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.clone()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .expression_attribute_names("#tid", "tournament_id")
            .expression_attribute_names("#status", "status")
            .expression_attribute_names("#cs", "confirmed_score")
            .expression_attribute_names("#ps", "pending_score")
            .expression_attribute_values(":done", s("completed"))
            .expression_attribute_values(":from", s("in_progress"))
            .expression_attribute_values(
                ":cs",
                serde_dynamo::to_attribute_value(&conversion.score)?,
            );
        if conversion.source.tournament_id.is_none() {
            let round = 0;
            expr = format!(
                "SET #status = :done, #cs = :cs, #tid = :tid, #tr = :tr, {ATTR_GSI1PK} = :g1pk, GSI1SK = :g1sk REMOVE #ps"
            );
            req = req
                .condition_expression("#status = :from AND attribute_not_exists(#tid)")
                .expression_attribute_names("#tr", "tournament_round")
                .expression_attribute_values(":tid", s(tournament_id))
                .expression_attribute_values(
                    ":tr",
                    serde_dynamo::to_attribute_value(TournamentRoundInfo { round, slot: 0 })?,
                )
                .expression_attribute_values(":g1pk", s(format!("TMATCHES#{tournament_id}")))
                .expression_attribute_values(":g1sk", s(format!("{round:010}#{match_id}")));
        } else {
            req = req
                .condition_expression("#status = :from AND #tid = :tid")
                .expression_attribute_values(":tid", s(tournament_id));
        }
        let update = req
            .update_expression(expr)
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        Ok(TransactWriteItem::builder().update(update).build())
    }
}

fn transaction_conflict(err: &SdkError<TransactWriteItemsError>) -> bool {
    matches!(err, SdkError::ServiceError(se)
        if matches!(se.err(), TransactWriteItemsError::TransactionCanceledException(e)
            if e.cancellation_reasons().iter().any(|r| r.code() == Some("TransactionConflict"))))
}
