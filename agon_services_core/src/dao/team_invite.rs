//! Team invites: a team asked to play as a match side or to enter a
//! tournament, answered by the team's own admins. Standalone items (see
//! `TeamInviteRecord`), projected to GSI1 for the team's inbox and to GSI2 for
//! the match or tournament that sent them.
//!
//! Every status change is one transaction with the write it implies: accepting
//! links the team to the side (or writes its tournament entry), and declining
//! or cancelling clears the side's pending invite, so the two can't disagree.

use aws_sdk_dynamodb::types::{AttributeValue, Put, TransactWriteItem, Update};

use super::client::Dao;
use super::error::{DaoError, DaoResult};
use super::is_transaction_conditional_failure;
use super::item::{
    ATTR_GSI1PK, ATTR_GSI1SK, ATTR_GSI2PK, ATTR_PK, ATTR_SK, Item, ItemBuilder, from_item, s,
    to_item,
};
use super::keys::{Pk, Sk};
use super::page::Page;
use super::records::{TeamInviteRecord, TeamInviteTargetRecord, TournamentEntryRecord};
use super::tournament_ops::TYPE_TOURNAMENT_ENTRY;

pub const TYPE_TEAM_INVITE: &str = "team_invite";

/// How a pending invite gets answered.
pub enum TeamInviteOutcome<'a> {
    /// The team accepts. For a match side, `keep_side_label` keeps the side's
    /// own name and colour (a derby, where both sides are the same team);
    /// otherwise the team's own name and colour take over. For a tournament,
    /// `entry` is the entry to write.
    Accepted {
        keep_side_label: bool,
        entry: Option<&'a TournamentEntryRecord>,
    },
    /// The team declines.
    Declined,
    /// The inviting side withdraws it.
    Cancelled,
}

impl Dao {
    fn team_invite_item(&self, inv: &TeamInviteRecord) -> DaoResult<Item> {
        let base = to_item(
            &Pk::TeamInvite(inv.id.clone()),
            &Sk::Meta,
            TYPE_TEAM_INVITE,
            inv,
        )?;
        Ok(ItemBuilder::new(base)
            .gsi1(
                format!("TEAMINVITES#{}", inv.team_id),
                format!("{}#{}#{}", inv.status, inv.invited_at, inv.id),
            )
            .gsi2(
                format!("TARGETINVITES#{}", inv.target_id()),
                format!("{}#{}", inv.invited_at, inv.id),
            )
            .build())
    }

    /// Write a new pending invite. For a match side this also marks the side
    /// as waiting on the team (`MatchSideRecord::invited_team_id`), guarded
    /// on the side existing with no team and no other pending invite; pass
    /// `mark_side: false` when the match was just created with that already
    /// set. `Conflict` if the side can't take the invite.
    #[tracing::instrument(skip(self, inv), fields(invite_id = %inv.id))]
    pub async fn create_team_invite(
        &self,
        inv: &TeamInviteRecord,
        mark_side: bool,
    ) -> DaoResult<()> {
        let put = Put::builder()
            .table_name(self.table())
            .set_item(Some(self.team_invite_item(inv)?))
            .condition_expression("attribute_not_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        let mut tx = self
            .client
            .transact_write_items()
            .transact_items(TransactWriteItem::builder().put(put).build());
        if let (
            TeamInviteTargetRecord::MatchSide {
                match_id, side_id, ..
            },
            true,
        ) = (&inv.target, mark_side)
        {
            let update = Update::builder()
                .table_name(self.table())
                .key(ATTR_PK, s(Pk::Match(match_id.clone()).to_string()))
                .key(ATTR_SK, s(Sk::Meta.to_string()))
                .update_expression("SET sides.#sid.invited_team_id = :team")
                .condition_expression(
                    "attribute_exists(sides.#sid) AND attribute_not_exists(sides.#sid.team_id) \
                     AND attribute_not_exists(sides.#sid.invited_team_id)",
                )
                .expression_attribute_names("#sid", side_id.clone())
                .expression_attribute_values(":team", s(inv.team_id.as_str()))
                .build()
                .map_err(|e| DaoError::Dynamo(e.to_string()))?;
            tx = tx.transact_items(TransactWriteItem::builder().update(update).build());
        }
        match tx.send().await {
            Ok(_) => Ok(()),
            Err(e) if is_transaction_conditional_failure(&e) => Err(DaoError::Conflict(
                "that side already has a team or a pending team invite".into(),
            )),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Fetch a team invite by id. `None` if absent.
    #[tracing::instrument(skip(self))]
    pub async fn get_team_invite(&self, invite_id: &str) -> DaoResult<Option<TeamInviteRecord>> {
        let out = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::TeamInvite(invite_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        match out.item {
            Some(item) => Ok(Some(from_item(item)?)),
            None => Ok(None),
        }
    }

    /// A team's invites, newest first: only pending ones when `pending_only`.
    #[tracing::instrument(skip(self))]
    pub async fn list_team_invites(
        &self,
        team_id: &str,
        pending_only: bool,
        cursor: Option<&str>,
        limit: u32,
    ) -> DaoResult<Page<TeamInviteRecord>> {
        let mut query = self
            .client
            .query()
            .table_name(self.table())
            .index_name("GSI1")
            .scan_index_forward(false)
            .expression_attribute_names("#pk", ATTR_GSI1PK)
            .expression_attribute_values(":pk", s(format!("TEAMINVITES#{team_id}")));
        query = if pending_only {
            query
                .key_condition_expression("#pk = :pk AND begins_with(#sk, :pending)")
                .expression_attribute_names("#sk", ATTR_GSI1SK)
                .expression_attribute_values(":pending", s("pending#"))
        } else {
            query.key_condition_expression("#pk = :pk")
        };
        self.query_page(query, cursor, limit).await
    }

    /// Every team invite a match or tournament has sent, newest first.
    #[tracing::instrument(skip(self))]
    pub async fn list_target_team_invites(
        &self,
        target_id: &str,
    ) -> DaoResult<Vec<TeamInviteRecord>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let query = self
                .client
                .query()
                .table_name(self.table())
                .index_name("GSI2")
                .scan_index_forward(false)
                .key_condition_expression("#pk = :pk")
                .expression_attribute_names("#pk", ATTR_GSI2PK)
                .expression_attribute_values(":pk", s(format!("TARGETINVITES#{target_id}")));
            let page: Page<TeamInviteRecord> =
                self.query_page(query, cursor.as_deref(), 100).await?;
            out.extend(page.items);
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => return Ok(out),
            }
        }
    }

    /// Answer a pending invite. `inv` is the invite as last read, still
    /// pending; the write is guarded on that, so `Conflict` means someone
    /// answered it first (or, accepting a match side, the side changed).
    #[tracing::instrument(skip(self, inv, outcome), fields(invite_id = %inv.id))]
    pub async fn resolve_team_invite(
        &self,
        inv: &TeamInviteRecord,
        outcome: TeamInviteOutcome<'_>,
        responder_user_id: &str,
        now: &str,
    ) -> DaoResult<()> {
        let mut updated = inv.clone();
        updated.status = match outcome {
            TeamInviteOutcome::Accepted { .. } => "accepted",
            TeamInviteOutcome::Declined => "declined",
            TeamInviteOutcome::Cancelled => "cancelled",
        }
        .to_string();
        updated.responded_by_user_id = Some(responder_user_id.to_string());
        updated.responded_at = Some(now.to_string());
        let put = Put::builder()
            .table_name(self.table())
            .set_item(Some(self.team_invite_item(&updated)?))
            .condition_expression("#status = :pending")
            .expression_attribute_names("#status", "status")
            .expression_attribute_values(":pending", s("pending"))
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        let mut tx = self
            .client
            .transact_write_items()
            .transact_items(TransactWriteItem::builder().put(put).build());

        match (&inv.target, &outcome) {
            (
                TeamInviteTargetRecord::MatchSide {
                    match_id, side_id, ..
                },
                _,
            ) => {
                let expression = match outcome {
                    TeamInviteOutcome::Accepted {
                        keep_side_label: true,
                        ..
                    } => "SET sides.#sid.team_id = :team, sides.#sid.team_join_enabled = :true \
                          REMOVE sides.#sid.invited_team_id"
                        .to_string(),
                    TeamInviteOutcome::Accepted { .. } => {
                        "SET sides.#sid.team_id = :team, sides.#sid.team_join_enabled = :true \
                         REMOVE sides.#sid.invited_team_id, sides.#sid.#name, sides.#sid.colour"
                            .to_string()
                    }
                    TeamInviteOutcome::Declined | TeamInviteOutcome::Cancelled => {
                        "REMOVE sides.#sid.invited_team_id".to_string()
                    }
                };
                let accepting = matches!(outcome, TeamInviteOutcome::Accepted { .. });
                let mut update = Update::builder()
                    .table_name(self.table())
                    .key(ATTR_PK, s(Pk::Match(match_id.clone()).to_string()))
                    .key(ATTR_SK, s(Sk::Meta.to_string()))
                    .update_expression(expression.clone())
                    .condition_expression("sides.#sid.invited_team_id = :team")
                    .expression_attribute_names("#sid", side_id.clone())
                    .expression_attribute_values(":team", s(inv.team_id.as_str()));
                if accepting {
                    update =
                        update.expression_attribute_values(":true", AttributeValue::Bool(true));
                }
                if expression.contains("#name") {
                    update = update.expression_attribute_names("#name", "name");
                }
                tx = tx.transact_items(
                    TransactWriteItem::builder()
                        .update(
                            update
                                .build()
                                .map_err(|e| DaoError::Dynamo(e.to_string()))?,
                        )
                        .build(),
                );
            }
            (
                TeamInviteTargetRecord::Tournament { tournament_id, .. },
                TeamInviteOutcome::Accepted {
                    entry: Some(entry), ..
                },
            ) => {
                let item = to_item(
                    &Pk::Tournament(tournament_id.clone()),
                    &Sk::Entry(entry.entrant_id.clone()),
                    TYPE_TOURNAMENT_ENTRY,
                    *entry,
                )?;
                let put_entry = Put::builder()
                    .table_name(self.table())
                    .set_item(Some(item))
                    .condition_expression("attribute_not_exists(#pk)")
                    .expression_attribute_names("#pk", ATTR_PK)
                    .build()
                    .map_err(|e| DaoError::Dynamo(e.to_string()))?;
                tx = tx
                    .transact_items(TransactWriteItem::builder().put(put_entry).build())
                    .transact_items(
                        TransactWriteItem::builder()
                            .update(self.tournament_entry_count_counter(tournament_id, 1)?)
                            .build(),
                    );
            }
            (TeamInviteTargetRecord::Tournament { .. }, _) => {}
        }

        match tx.send().await {
            Ok(_) => Ok(()),
            Err(e) if is_transaction_conditional_failure(&e) => Err(DaoError::Conflict(format!(
                "invite {} was already answered, or its side or entry changed",
                inv.id
            ))),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Link a team straight to a match side, for an admin of that team: no
    /// invite needed. Guarded on the side existing with no team and no
    /// pending team invite. `keep_side_label` as for an accepted invite.
    /// `Conflict` if the side can't take it.
    #[tracing::instrument(skip(self))]
    pub async fn link_match_side_team(
        &self,
        match_id: &str,
        side_id: &str,
        team_id: &str,
        keep_side_label: bool,
    ) -> DaoResult<()> {
        let expression = if keep_side_label {
            "SET sides.#sid.team_id = :team, sides.#sid.team_join_enabled = :true"
        } else {
            "SET sides.#sid.team_id = :team, sides.#sid.team_join_enabled = :true \
             REMOVE sides.#sid.#name, sides.#sid.colour"
        };
        let mut req = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression(expression)
            .condition_expression(
                "attribute_exists(sides.#sid) AND attribute_not_exists(sides.#sid.team_id) \
                 AND attribute_not_exists(sides.#sid.invited_team_id)",
            )
            .expression_attribute_names("#sid", side_id)
            .expression_attribute_values(":team", s(team_id))
            .expression_attribute_values(":true", AttributeValue::Bool(true));
        if !keep_side_label {
            req = req.expression_attribute_names("#name", "name");
        }
        match req.send().await {
            Ok(_) => Ok(()),
            Err(e) if super::is_update_conditional_failure(&e) => Err(DaoError::Conflict(
                "that side already has a team or a pending team invite".into(),
            )),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }
}
