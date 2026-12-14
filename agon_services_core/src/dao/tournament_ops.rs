//! Tournament operations: create/get the tournament meta item, entries
//! (request/accept/withdraw), the entry-count counter, status transitions,
//! and bracket edges. Generating a tournament's matches from an accepted
//! entry list is not part of this module — the pure shape (which matches,
//! which fixtures, which squads) lives in `agon_services_core::tournament`; actually
//! writing them is `agon_service`'s `start` handler, via the ordinary
//! `Dao::create_match` every other match creation path uses, same split as
//! `dao::series_ops`/`agon_worker`'s `materialize_series`.

use aws_sdk_dynamodb::error::SdkError;
use aws_sdk_dynamodb::operation::put_item::PutItemError;
use aws_sdk_dynamodb::types::{AttributeValue, Delete, Put, TransactWriteItem, Update};

use super::client::Dao;
use super::error::{DaoError, DaoResult};
use super::is_update_conditional_failure;
use super::item::{ATTR_GSI1PK, ATTR_PK, ATTR_SK, ItemBuilder, from_item, s, to_item};
use super::keys::{Pk, Sk, team_tournaments_gsi1pk, team_tournaments_gsi1sk};
use super::page::Page;
use super::records::{
    MatchRecord, SquadLabelRecord, TournamentBracketEdgeRecord, TournamentEntryAudienceRecord,
    TournamentEntryRecord, TournamentRecord,
};

mod rounds;
pub use rounds::RoundConversion;

pub const TYPE_TOURNAMENT: &str = "tournament";
pub const TYPE_TOURNAMENT_ENTRY: &str = "tournament_entry";
pub const TYPE_TOURNAMENT_BRACKET_EDGE: &str = "tournament_bracket_edge";

impl Dao {
    /// Create a tournament meta item. `Conflict` if the id already exists.
    #[tracing::instrument(skip(self, tournament), fields(tournament_id = %tournament.id))]
    pub async fn create_tournament(&self, tournament: &TournamentRecord) -> DaoResult<()> {
        let item = Self::tournament_item(tournament)?;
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
                "tournament {} already exists",
                tournament.id
            ))),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Fetch a tournament by id. `None` if absent.
    #[tracing::instrument(skip(self))]
    pub async fn get_tournament(&self, tournament_id: &str) -> DaoResult<Option<TournamentRecord>> {
        let out = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        match out.item {
            Some(item) => Ok(Some(from_item(item)?)),
            None => Ok(None),
        }
    }

    /// Fetch multiple tournaments in one batch read, keyed by tournament id.
    /// An id with no tournament simply has no entry in the result — mirrors
    /// `batch_get_team_metas`/`batch_get_users`. Used to hydrate
    /// `MatchTournamentInfo` for a whole feed/search page in one round trip
    /// instead of one `get_tournament` per match.
    #[tracing::instrument(skip(self))]
    pub async fn batch_get_tournaments(
        &self,
        tournament_ids: &[String],
    ) -> DaoResult<std::collections::HashMap<String, TournamentRecord>> {
        // De-dup — BatchGetItem rejects duplicate keys in one request.
        let mut seen = std::collections::HashSet::new();
        let keys: Vec<_> = tournament_ids
            .iter()
            .filter(|id| seen.insert((*id).clone()))
            .map(|id| {
                std::collections::HashMap::from([
                    (
                        ATTR_PK.to_string(),
                        s(Pk::Tournament(id.clone()).to_string()),
                    ),
                    (ATTR_SK.to_string(), s(Sk::Meta.to_string())),
                ])
            })
            .collect();

        let items = self.batch_get_all(keys, None).await?;
        let mut out = std::collections::HashMap::with_capacity(items.len());
        for item in items {
            let record: TournamentRecord = from_item(item)?;
            out.insert(record.id.clone(), record);
        }
        Ok(out)
    }

    /// Move a tournament from status `from` to `to`, guarded on it still
    /// reading `from` — same idempotency role as
    /// `Dao::update_series_status`. A retry/replay that finds the status
    /// already moved on is a no-op success rather than an error.
    #[tracing::instrument(skip(self))]
    pub async fn set_tournament_status(
        &self,
        tournament_id: &str,
        from: &str,
        to: &str,
    ) -> DaoResult<()> {
        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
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

    fn tournament_item(tournament: &TournamentRecord) -> DaoResult<super::item::Item> {
        let item = ItemBuilder::new(to_item(
            &Pk::Tournament(tournament.id.clone()),
            &Sk::Meta,
            TYPE_TOURNAMENT,
            tournament,
        )?)
        .entity(
            super::entity_index::EntityKind::Tournament,
            &tournament.created_at,
            &tournament.id,
        )
        .build();
        Ok(item)
    }

    /// Set (or replace) one squad's name/colour on the tournament meta item
    /// (`TournamentRecord::squad_labels`), keyed by squad index. No
    /// existence check on the squad itself — a squad is just an index an
    /// entry's `squad` field points at, so there's nothing else to validate
    /// against before the tournament starts.
    #[tracing::instrument(skip(self))]
    pub async fn set_tournament_squad_label(
        &self,
        tournament_id: &str,
        squad: u32,
        label: &SquadLabelRecord,
    ) -> DaoResult<()> {
        let label_av =
            serde_dynamo::to_attribute_value(label).map_err(|e| DaoError::Dynamo(e.to_string()))?;
        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression("SET squad_labels.#squad = :label")
            .condition_expression("attribute_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_names("#squad", squad.to_string())
            .expression_attribute_values(":label", label_av)
            .send()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(e) if is_update_conditional_failure(&e) => {
                Err(DaoError::NotFound(format!("tournament {tournament_id}")))
            }
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Add an entry: an admin's direct add, a self-join, or a join request
    /// awaiting approval. An `"accepted"` entry bumps the tournament's
    /// `entry_count` in the same `TransactWriteItems`, so the counter can
    /// never drift from the entry rows; a `"requested"` one doesn't count
    /// until `approve_tournament_entry`. Returns a conflict for duplicate
    /// entries or if the last place has already been taken.
    ///
    /// `audience` is the tournament's `entry_audience`: for `Teams` the
    /// entrant is a team, so the entry is also projected into GSI1 as
    /// `TEAMTOURNS#<teamId>` / `<createdAt>#<tournamentId>` (see
    /// `list_team_tournament_entries`). A `Players` entry's entrant is a
    /// user and is not projected.
    #[tracing::instrument(skip(self, entry), fields(tournament_id = %entry.tournament_id, entrant_id = %entry.entrant_id))]
    pub async fn create_tournament_entry(
        &self,
        entry: &TournamentEntryRecord,
        audience: TournamentEntryAudienceRecord,
    ) -> DaoResult<()> {
        let mut tx = self
            .client
            .transact_write_items()
            .transact_items(self.entry_put(entry, audience)?);
        if entry.status == "accepted" {
            tx = tx.transact_items(
                TransactWriteItem::builder()
                    .update(self.tournament_entry_count_counter(&entry.tournament_id, 1)?)
                    .build(),
            );
        }
        match tx.send().await {
            Ok(_) => Ok(()),
            Err(e) if super::item_condition_failed(&e, 1) => {
                Err(DaoError::Conflict("this tournament is full".into()))
            }
            Err(e) if super::item_condition_failed(&e, 0) => Err(DaoError::Conflict(format!(
                "{} already has an entry in tournament {}",
                entry.entrant_id, entry.tournament_id
            ))),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    fn entry_put(
        &self,
        entry: &TournamentEntryRecord,
        audience: TournamentEntryAudienceRecord,
    ) -> DaoResult<TransactWriteItem> {
        let mut builder = ItemBuilder::new(to_item(
            &Pk::Tournament(entry.tournament_id.clone()),
            &Sk::Entry(entry.entrant_id.clone()),
            TYPE_TOURNAMENT_ENTRY,
            entry,
        )?);
        if audience == TournamentEntryAudienceRecord::Teams {
            builder = builder.gsi1(
                team_tournaments_gsi1pk(&entry.entrant_id),
                team_tournaments_gsi1sk(&entry.created_at, &entry.tournament_id),
            );
        }
        let item = builder.build();
        let put = Put::builder()
            .table_name(self.table())
            .set_item(Some(item))
            .condition_expression("attribute_not_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;

        Ok(TransactWriteItem::builder().put(put).build())
    }

    /// Accept a `"requested"` entry and count it, in one transaction.
    /// `NotFound` if there's no entry still awaiting approval.
    #[tracing::instrument(skip(self))]
    pub async fn approve_tournament_entry(
        &self,
        tournament_id: &str,
        entrant_id: &str,
    ) -> DaoResult<()> {
        let accept = Update::builder()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Entry(entrant_id.into()).to_string()))
            .update_expression("SET #status = :to")
            .condition_expression("attribute_exists(#pk) AND #status = :from")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_names("#status", "status")
            .expression_attribute_values(":to", s("accepted"))
            .expression_attribute_values(":from", s("requested"))
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        let result = self
            .client
            .transact_write_items()
            .transact_items(TransactWriteItem::builder().update(accept).build())
            .transact_items(
                TransactWriteItem::builder()
                    .update(self.tournament_entry_count_counter(tournament_id, 1)?)
                    .build(),
            )
            .send()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(e) if super::item_condition_failed(&e, 1) => {
                Err(DaoError::Conflict("this tournament is full".into()))
            }
            Err(e) if super::item_condition_failed(&e, 0) => Err(DaoError::NotFound(format!(
                "request {entrant_id} in tournament {tournament_id}"
            ))),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Set or clear a tournament's open-join policy
    /// (`TournamentRecord::open_join`). `NotFound` if the tournament is gone.
    #[tracing::instrument(skip(self, policy))]
    pub async fn set_tournament_open_join(
        &self,
        tournament_id: &str,
        policy: Option<&super::records::OpenJoinPolicyRecord>,
    ) -> DaoResult<()> {
        let mut req = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .condition_expression("attribute_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_names("#oj", "open_join");
        req = match policy {
            Some(p) => req
                .update_expression("SET #oj = :oj")
                .expression_attribute_values(
                    ":oj",
                    serde_dynamo::to_attribute_value(p)
                        .map_err(|e| DaoError::Dynamo(e.to_string()))?,
                ),
            None => req.update_expression("REMOVE #oj"),
        };
        match req.send().await {
            Ok(_) => Ok(()),
            Err(e) if is_update_conditional_failure(&e) => {
                Err(DaoError::NotFound(format!("tournament {tournament_id}")))
            }
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    fn tournament_entry_count_counter(&self, tournament_id: &str, delta: i64) -> DaoResult<Update> {
        let mut counter = Update::builder()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression("ADD entry_count :delta")
            .expression_attribute_values(":delta", AttributeValue::N(delta.to_string()));
        if delta == 1 {
            // A concurrent conversion or another organiser may take the
            // last place after the handler checks capacity.
            counter = counter.condition_expression(
                "attribute_exists(PK) AND (attribute_not_exists(max_teams) OR entry_count < max_teams)"
            );
        }
        counter.build().map_err(|e| DaoError::Dynamo(e.to_string()))
    }

    /// Fetch one entrant's entry. `None` if absent.
    #[tracing::instrument(skip(self))]
    pub async fn get_tournament_entry(
        &self,
        tournament_id: &str,
        entrant_id: &str,
    ) -> DaoResult<Option<TournamentEntryRecord>> {
        let out = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Entry(entrant_id.into()).to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        match out.item {
            Some(item) => Ok(Some(from_item(item)?)),
            None => Ok(None),
        }
    }

    /// List a tournament's entries, paginated.
    #[tracing::instrument(skip(self))]
    pub async fn list_tournament_entries(
        &self,
        tournament_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> DaoResult<Page<TournamentEntryRecord>> {
        self.query_page(
            self.client
                .query()
                .table_name(self.table())
                .key_condition_expression("#pk = :pk AND begins_with(SK, :sk)")
                .expression_attribute_names("#pk", ATTR_PK)
                .expression_attribute_values(
                    ":pk",
                    s(Pk::Tournament(tournament_id.into()).to_string()),
                )
                .expression_attribute_values(":sk", s(Sk::entry_prefix())),
            cursor,
            limit,
        )
        .await
    }

    /// Assign (or reassign) an entrant's fixed squad, for a teamless
    /// tournament under manual `team_formation`. No idempotency guard
    /// needed — unlike a status transition, the organiser can change their
    /// mind about a squad assignment freely, any number of times, while the
    /// tournament is still `"open"` (enforced by the caller, not here).
    #[tracing::instrument(skip(self))]
    pub async fn set_tournament_entry_squad(
        &self,
        tournament_id: &str,
        entrant_id: &str,
        squad: u32,
    ) -> DaoResult<()> {
        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Entry(entrant_id.into()).to_string()))
            .update_expression("SET squad = :squad")
            .condition_expression("attribute_exists(#pk)")
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_values(":squad", AttributeValue::N(squad.to_string()))
            .send()
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(e) if is_update_conditional_failure(&e) => {
                Err(DaoError::NotFound(format!("entry {entrant_id}")))
            }
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Remove an entry (a withdrawal, a player leaving, or a declined
    /// request). Removing an `"accepted"` entry decrements `entry_count` in
    /// the same `TransactWriteItems`, guarded on the row still being
    /// accepted, so the counter can never drift from the entry rows.
    /// `entry` is the row as last read; `Conflict` if it changed since.
    #[tracing::instrument(skip(self, entry), fields(tournament_id = %entry.tournament_id, entrant_id = %entry.entrant_id))]
    pub async fn delete_tournament_entry(&self, entry: &TournamentEntryRecord) -> DaoResult<()> {
        let delete = Delete::builder()
            .table_name(self.table())
            .key(
                ATTR_PK,
                s(Pk::Tournament(entry.tournament_id.clone()).to_string()),
            )
            .key(ATTR_SK, s(Sk::Entry(entry.entrant_id.clone()).to_string()))
            .condition_expression("#status = :status")
            .expression_attribute_names("#status", "status")
            .expression_attribute_values(":status", s(entry.status.as_str()))
            .build()
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;

        let mut tx = self
            .client
            .transact_write_items()
            .transact_items(TransactWriteItem::builder().delete(delete).build());
        if entry.status == "accepted" {
            tx = tx.transact_items(
                TransactWriteItem::builder()
                    .update(self.tournament_entry_count_counter(&entry.tournament_id, -1)?)
                    .build(),
            );
        }
        match tx.send().await {
            Ok(_) => Ok(()),
            Err(e) if super::is_transaction_conditional_failure(&e) => Err(DaoError::Conflict(
                format!("entry {} changed while removing it", entry.entrant_id),
            )),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Write a knockout bracket edge. Generation-time only (one put per
    /// non-final match, each at a distinct `match_id` it'll never collide
    /// on), so a conditional put is defensive rather than load-bearing —
    /// unlike `Dao::claim_series_occurrence`, nothing here retries a failed
    /// generation attempt onto the same tournament.
    #[tracing::instrument(skip(self, edge), fields(tournament_id = %edge.tournament_id, match_id = %edge.match_id))]
    pub async fn create_tournament_bracket_edge(
        &self,
        edge: &TournamentBracketEdgeRecord,
    ) -> DaoResult<()> {
        let item = to_item(
            &Pk::Tournament(edge.tournament_id.clone()),
            &Sk::BracketEdge(edge.match_id.clone()),
            TYPE_TOURNAMENT_BRACKET_EDGE,
            edge,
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
                "bracket edge for match {} already exists",
                edge.match_id
            ))),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// Fetch one match's bracket edge. `None` for a match with no edge (the
    /// final, or any match outside a knockout tournament).
    #[tracing::instrument(skip(self))]
    pub async fn get_tournament_bracket_edge(
        &self,
        tournament_id: &str,
        match_id: &str,
    ) -> DaoResult<Option<TournamentBracketEdgeRecord>> {
        let out = self
            .client
            .get_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Tournament(tournament_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::BracketEdge(match_id.into()).to_string()))
            .send()
            .await
            .map_err(|e| DaoError::Dynamo(e.to_string()))?;
        match out.item {
            Some(item) => Ok(Some(from_item(item)?)),
            None => Ok(None),
        }
    }

    /// Fill a knockout bracket match's side with the winning team, once its
    /// feeder match's score is confirmed (see `agon_worker`'s tournament
    /// progression handler). Guarded on the side still being empty
    /// (`attribute_not_exists(sides.#sid.team_id)`) — a confirmed score
    /// never un-confirms, so a retry/replay that finds the side already
    /// filled is a harmless no-op success, same idempotency role as
    /// `Dao::set_tournament_status`. Also clears the placeholder `"TBD"`
    /// name and turns on `team_join_enabled`, same shape as an ordinary
    /// team-linked side.
    #[tracing::instrument(skip(self))]
    /// Returns `true` if this call actually performed the fill, `false` if
    /// the side was already filled (redelivery/edit no-op) — callers that
    /// need to do more work only on a genuine first fill (e.g. copying a
    /// teamless squad's roster alongside, in
    /// [`Self::fill_tournament_bracket_squad_side`]) use that to avoid
    /// double-adding.
    pub async fn fill_tournament_bracket_side(
        &self,
        match_id: &str,
        side_id: &str,
        team_id: &str,
    ) -> DaoResult<bool> {
        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression(
                "SET sides.#sid.team_id = :team, sides.#sid.team_join_enabled = :true REMOVE sides.#sid.#name",
            )
            .condition_expression(
                "attribute_exists(#pk) AND attribute_exists(sides.#sid) AND attribute_not_exists(sides.#sid.team_id)",
            )
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_names("#sid", side_id)
            .expression_attribute_names("#name", "name")
            .expression_attribute_values(":team", s(team_id))
            .expression_attribute_values(":true", AttributeValue::Bool(true))
            .send()
            .await;
        match result {
            Ok(_) => Ok(true),
            Err(e) if is_update_conditional_failure(&e) => Ok(false),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// The teamless-tournament counterpart to
    /// [`Self::fill_tournament_bracket_side`]: `team_id` is the winning
    /// squad's team (a tournament team, see `TeamRecord::tournament_id`). Like
    /// the other method it clears the placeholder name (and any colour), so
    /// the side shows the team's own name and colour. Unlike it, it leaves
    /// `team_join_enabled` off: a squad's roster is fixed, so its members
    /// shouldn't be invited to self-join. Returns `true` on a genuine first
    /// fill, same meaning as the other method. The caller still has to copy
    /// the squad's player roster across separately (via
    /// `add_match_player_tx`), since that isn't part of this single-item
    /// update.
    pub async fn fill_tournament_bracket_squad_side(
        &self,
        match_id: &str,
        side_id: &str,
        team_id: &str,
    ) -> DaoResult<bool> {
        let result = self
            .client
            .update_item()
            .table_name(self.table())
            .key(ATTR_PK, s(Pk::Match(match_id.into()).to_string()))
            .key(ATTR_SK, s(Sk::Meta.to_string()))
            .update_expression(
                "SET sides.#sid.team_id = :team REMOVE sides.#sid.#name, sides.#sid.colour",
            )
            .condition_expression(
                "attribute_exists(#pk) AND attribute_exists(sides.#sid) AND attribute_not_exists(sides.#sid.team_id)",
            )
            .expression_attribute_names("#pk", ATTR_PK)
            .expression_attribute_names("#sid", side_id)
            .expression_attribute_names("#name", "name")
            .expression_attribute_values(":team", s(team_id))
            .send()
            .await;
        match result {
            Ok(_) => Ok(true),
            Err(e) if is_update_conditional_failure(&e) => Ok(false),
            Err(e) => Err(DaoError::Dynamo(e.to_string())),
        }
    }

    /// List a tournament's generated matches via their GSI1 projection
    /// (`TMATCHES#<id>` / `<round>#<matchId>` — see `Dao::create_match`),
    /// ordered by round. Paginated — used by standings computation and any
    /// future `GET /tournaments/{id}/matches`.
    #[tracing::instrument(skip(self))]
    pub async fn list_tournament_matches(
        &self,
        tournament_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> DaoResult<Page<MatchRecord>> {
        self.query_page(
            self.client
                .query()
                .table_name(self.table())
                .index_name("GSI1")
                .key_condition_expression("#pk = :pk")
                .expression_attribute_names("#pk", ATTR_GSI1PK)
                .expression_attribute_values(":pk", s(format!("TMATCHES#{tournament_id}"))),
            cursor,
            limit,
        )
        .await
    }

    /// Every generated match of a tournament (all pages of
    /// `list_tournament_matches`). A tournament has at most a few dozen
    /// matches, so this is a handful of reads — what standings sum over.
    #[tracing::instrument(skip(self))]
    pub async fn list_all_tournament_matches(
        &self,
        tournament_id: &str,
    ) -> DaoResult<Vec<MatchRecord>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = self
                .list_tournament_matches(tournament_id, cursor.as_deref(), 50)
                .await?;
            out.extend(page.items);
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => return Ok(out),
            }
        }
    }

    /// The entries a team has made into `Teams`-audience tournaments, via
    /// their GSI1 projection (`TEAMTOURNS#<teamId>` / `<createdAt>#<tid>`,
    /// written by `create_tournament_entry`), newest entry first. Every
    /// entry status is returned (`"requested"` as well as `"accepted"`);
    /// filtering is the caller's call. A squad team of a teamless
    /// tournament has no entry and is never listed here — it belongs to
    /// exactly one tournament, `TeamRecord::tournament_id`.
    #[tracing::instrument(skip(self))]
    pub async fn list_team_tournament_entries(
        &self,
        team_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> DaoResult<Page<TournamentEntryRecord>> {
        self.query_page(
            self.client
                .query()
                .table_name(self.table())
                .index_name("GSI1")
                .key_condition_expression("#pk = :pk")
                .expression_attribute_names("#pk", ATTR_GSI1PK)
                .expression_attribute_values(":pk", s(team_tournaments_gsi1pk(team_id)))
                .scan_index_forward(false),
            cursor,
            limit,
        )
        .await
    }

    /// Every entry a team has made (all pages of
    /// `list_team_tournament_entries`, any entry status), newest first. A
    /// team enters a handful of tournaments, not thousands.
    #[tracing::instrument(skip(self))]
    pub async fn list_all_team_tournament_entries(
        &self,
        team_id: &str,
    ) -> DaoResult<Vec<TournamentEntryRecord>> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = self
                .list_team_tournament_entries(team_id, cursor.as_deref(), 100)
                .await?;
            out.extend(page.items);
            match page.next_cursor {
                Some(c) => cursor = Some(c),
                None => return Ok(out),
            }
        }
    }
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
