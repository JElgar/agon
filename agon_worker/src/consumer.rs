//! The SQS consumer loop.
//!
//! Long-polls the events queue, parses each message into a [`ChangeEvent`], runs
//! the inline handlers, and **deletes the message only after the work succeeds**
//! — this is the ACK discipline that gives at-least-once processing (see
//! docs/async-design.md §3). On a transient failure the message is left on the
//! queue and redelivered after a short backoff (2s, 4s, 8s, ... capped at 30s,
//! via `ChangeMessageVisibility`) rather than the full visibility timeout; on a permanent failure
//! (unparseable body / bad keys) the message is deleted so it can't loop, with
//! the DLQ redrive policy as the ultimate backstop.
//!
//! Messages within a single receive batch are processed concurrently and each
//! is independently ACKed, so one poison message never blocks its neighbours.
//!
//! `main` runs several `Consumer::run` loops concurrently against the same
//! queue (`AGON_WORKER_CONCURRENCY`, default 4) — one loop can have at most
//! `batch_size` (<=10) messages in flight, which isn't enough throughput to
//! drain a CI-sized burst within the budget an `eventually()` test polls for.

use std::sync::Arc;

use agon_services_core::dao::Dao;
use aws_sdk_sqs::Client as SqsClient;
use aws_sdk_sqs::types::{Message, MessageSystemAttributeName};
use chrono::Utc;
use futures::future::join_all;

use crate::config::Config;
use crate::error::{WorkerError, WorkerResult};
use crate::event::{ChangeEvent, ChangeKind, Envelope};
use crate::handlers;
use agon_services_core::push::PushClient;

/// Shared, cheaply-cloneable dependencies for message processing.
#[derive(Clone)]
pub struct Consumer {
    sqs: SqsClient,
    dao: Dao,
    /// `None` when push isn't configured (e.g. local dev) — handled the same
    /// way as the Temporal client's absence in tests: handlers no-op.
    push: Option<PushClient>,
    opensearch: agon_services_core::opensearch::OpenSearchClient,
    config: Arc<Config>,
    /// Client for starting multi-step workflows. Attached in `main` after the
    /// Temporal connection succeeds; when absent (e.g. in unit tests), multi-step
    /// work is not started here.
    temporal: Option<crate::temporal::client::TemporalClient>,
}

impl Consumer {
    pub fn new(
        sqs: SqsClient,
        dao: Dao,
        push: Option<PushClient>,
        opensearch: agon_services_core::opensearch::OpenSearchClient,
        config: Config,
    ) -> Self {
        Self {
            sqs,
            dao,
            push,
            opensearch,
            config: Arc::new(config),
            temporal: None,
        }
    }

    /// Attach a Temporal client so multi-step events start workflows.
    pub fn with_temporal(mut self, client: crate::temporal::client::TemporalClient) -> Self {
        self.temporal = Some(client);
        self
    }

    /// Run the poll loop until `shutdown` resolves (e.g. SIGTERM). Each iteration
    /// long-polls for a batch, processes it concurrently, and ACKs successes.
    pub async fn run(&self, mut shutdown: impl std::future::Future<Output = ()> + Unpin) {
        tracing::info!(queue = %self.config.events_queue_url, "worker consumer started");
        loop {
            tokio::select! {
                _ = &mut shutdown => {
                    tracing::info!("shutdown signal received; stopping consumer");
                    return;
                }
                batch = self.poll_once() => {
                    if let Err(e) = batch {
                        // A receive failure is transient; back off briefly and retry.
                        tracing::error!(error = %e, "poll failed; backing off");
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                }
            }
        }
    }

    /// One receive → process → delete cycle. Returns `Ok` even if individual
    /// messages fail (those are simply not deleted); only a receive-level error
    /// bubbles up.
    async fn poll_once(&self) -> WorkerResult<()> {
        let out = self
            .sqs
            .receive_message()
            .queue_url(&self.config.events_queue_url)
            .max_number_of_messages(self.config.batch_size)
            .wait_time_seconds(self.config.wait_time_seconds)
            .visibility_timeout(self.config.visibility_timeout_seconds)
            .message_system_attribute_names(MessageSystemAttributeName::ApproximateReceiveCount)
            .send()
            .await
            .map_err(|e| WorkerError::Sqs(e.to_string()))?;

        let messages = out.messages.unwrap_or_default();
        if messages.is_empty() {
            return Ok(());
        }
        tracing::info!(count = messages.len(), "received batch");

        // Process the batch concurrently; each message ACKs itself on success.
        let futures = messages.iter().map(|m| self.process_and_ack(m));
        join_all(futures).await;
        Ok(())
    }

    /// Process one message; delete it (ACK) only on success. Any failure —
    /// permanent or transient — is left on the queue, so it redelivers and, after
    /// `maxReceiveCount` attempts, SQS moves it to the DLQ.
    ///
    /// We deliberately do NOT delete "permanent" (unparseable) messages: a parse
    /// bug that classifies every message as permanent would otherwise silently
    /// destroy every event (that exact incident happened — a Pipe rendering quirk
    /// made every envelope look malformed). Routing them to the DLQ keeps them
    /// visible and replayable instead of lost. The only cost is a permanently-bad
    /// message is retried a few times before landing in the DLQ, which is cheap.
    async fn process_and_ack(&self, msg: &Message) {
        let receipt = match msg.receipt_handle() {
            Some(r) => r,
            None => {
                tracing::warn!("message has no receipt handle; skipping");
                return;
            }
        };

        match self.process(msg).await {
            Ok(()) => self.delete(receipt).await,
            Err(e) if e.is_permanent() => {
                // Don't delete — let it redeliver into the DLQ for inspection.
                tracing::error!(error = %e, body = ?msg.body(), "permanent failure; routing to DLQ via redelivery");
            }
            Err(e) => {
                // Transient — leave it for redelivery after the visibility timeout.
                // Pull the redelivery in from the full visibility timeout: a
                // transient failure is usually a write conflict between
                // concurrent handlers that clears within seconds.
                let delay = retry_delay_seconds(receive_count(msg));
                tracing::warn!(error = %e, retry_in_seconds = delay, "transient failure; will redeliver");
                self.retry_after(receipt, delay).await;
            }
        }
    }

    /// Parse and handle one message. Errors classify as permanent (bad data) or
    /// transient (retryable) via [`WorkerError::is_permanent`].
    async fn process(&self, msg: &Message) -> WorkerResult<()> {
        let body = msg
            .body()
            .ok_or_else(|| WorkerError::Malformed("message has no body".into()))?;

        let envelope: Envelope = serde_json::from_str(body)
            .map_err(|e| WorkerError::Malformed(format!("bad envelope: {e}")))?;
        let event = ChangeEvent::from_envelope(&envelope)?;

        let now = Utc::now().to_rfc3339();
        handlers::route(
            &self.dao,
            self.push.as_ref(),
            &self.opensearch,
            self.config.ui_base_url.as_deref(),
            &event,
            &now,
        )
        .await?;

        // Multi-step work: start the relevant Temporal workflow (idempotent via
        // deterministic ids). A start failure is transient, so the message is left
        // on the queue and redelivers.
        self.maybe_start_workflow(&event).await?;

        Ok(())
    }

    /// Start the Temporal workflow this event calls for, if a client is attached.
    /// The routing decision is factored out into [`workflow_for`] (pure, so it's
    /// unit-tested); this method just performs the resulting start.
    async fn maybe_start_workflow(&self, event: &ChangeEvent) -> WorkerResult<()> {
        let Some(temporal) = &self.temporal else {
            return Ok(());
        };

        for start in workflow_for(event) {
            match start {
                WorkflowStart::FanOut {
                    match_id,
                    old_starts_at,
                } => temporal
                    .start_fanout(&match_id, old_starts_at)
                    .await
                    .map_err(|e| WorkerError::Sqs(format!("start fanout: {e}")))?,
                WorkflowStart::FanOutTournament {
                    tournament_id,
                    old_starts_at,
                } => temporal
                    .start_tournament_fanout(&tournament_id, old_starts_at)
                    .await
                    .map_err(|e| WorkerError::Sqs(format!("start tournament fanout: {e}")))?,
                WorkflowStart::Accept(input) => temporal
                    .start_accept(input)
                    .await
                    .map_err(|e| WorkerError::Sqs(format!("start accept saga: {e}")))?,
                WorkflowStart::MaterializeSeries { series_id } => temporal
                    .start_materialize_series(&series_id)
                    .await
                    .map_err(|e| WorkerError::Sqs(format!("start materialize series: {e}")))?,
                WorkflowStart::MatchReminder(input) => {
                    temporal
                        .start_match_reminder(input)
                        .await
                        .map_err(|e| WorkerError::Sqs(format!("start match reminder: {e}")))?
                }
            }
        }
        Ok(())
    }

    /// Make a failed message visible again after `seconds`. Best effort: if this
    /// fails the message still redelivers after the full visibility timeout.
    async fn retry_after(&self, receipt_handle: &str, seconds: i32) {
        if let Err(e) = self
            .sqs
            .change_message_visibility()
            .queue_url(&self.config.events_queue_url)
            .receipt_handle(receipt_handle)
            .visibility_timeout(seconds)
            .send()
            .await
        {
            tracing::warn!(error = %e, "failed to shorten retry delay; using the visibility timeout");
        }
    }

    async fn delete(&self, receipt_handle: &str) {
        if let Err(e) = self
            .sqs
            .delete_message()
            .queue_url(&self.config.events_queue_url)
            .receipt_handle(receipt_handle)
            .send()
            .await
        {
            // A failed delete means the message redelivers; handlers are
            // idempotent, so this is safe — just log it.
            tracing::error!(error = %e, "failed to delete message; it will redeliver");
        }
    }
}

/// How many times SQS has delivered this message, including this delivery.
fn receive_count(msg: &Message) -> u32 {
    msg.attributes()
        .and_then(|a| a.get(&MessageSystemAttributeName::ApproximateReceiveCount))
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

/// Seconds to wait before redelivering a message that has failed `receive_count`
/// times: 2, 4, 8, 16, then capped at 30.
fn retry_delay_seconds(receive_count: u32) -> i32 {
    let exp = receive_count.saturating_sub(1).min(4);
    (2i32 << exp).min(30)
}

/// Which Temporal workflow a stream event should start, if any. Kept separate
/// from [`Consumer`] so the routing decision is a pure function of the event —
/// no live Temporal client — and can be asserted directly in unit tests.
#[derive(Debug, Clone, PartialEq)]
enum WorkflowStart {
    /// (Re)fan a match into feeds. `old_starts_at` is `Some` when this write
    /// moved the match's `starts_at` (a reschedule), so the workflow can
    /// delete the stale feed rows left behind under the old value — see
    /// `FanOutMatchInput`.
    FanOut {
        match_id: String,
        old_starts_at: Option<String>,
    },
    /// (Re)fan a tournament's own feed tile to its audience. `old_starts_at`
    /// is `Some` when this write moved the first round's start.
    FanOutTournament {
        tournament_id: String,
        old_starts_at: Option<String>,
    },
    /// Run the invitation-acceptance saga.
    Accept(crate::temporal::workflows::AcceptInvitationInput),
    /// Generate a newly-created series' remaining occurrences.
    MaterializeSeries { series_id: String },
    /// Wait out the reminder window, then notify a match's audience that
    /// it's coming up.
    MatchReminder(crate::temporal::workflows::MatchReminderInput),
}

/// Decide which workflow(s) (if any) a change event should start:
/// - a match meta write (not a remove) → fan-out, plus — when this is the
///   match's creation as a series occurrence — a reminder;
/// - an invitation that just transitioned *into* "accepted" → the accept saga;
/// - a new series (insert only, not every subsequent modify — see below) →
///   materialize its remaining occurrences.
///
/// For the invitation case both images deserialize straight into
/// `InvitationRecord`, so we detect the transition and read the full accepted
/// record with no extra DynamoDB read. Firing on the *transition* means we start
/// once, not on every subsequent modify of an already-accepted invitation.
fn workflow_for(event: &ChangeEvent) -> Vec<WorkflowStart> {
    use agon_services_core::dao::keys::{Pk, Sk};
    use agon_services_core::dao::records::{
        InvitationContextRecord, InvitationRecord, MatchRecord,
    };

    if event.kind.is_remove() {
        return Vec::new();
    }

    match (&event.pk, &event.sk) {
        // A match was created or updated → (re)fan it into feeds. If this
        // write moved `starts_at` (a reschedule), pass the old value along
        // so the workflow can clean up the stale rows it leaves behind under
        // the old sort key — see `FanOutMatchInput`.
        (Pk::Match(match_id), Sk::Meta) => {
            let new = event.new_record::<MatchRecord>();
            let old_starts_at = event
                .old_record::<MatchRecord>()
                .zip(new.as_ref())
                .and_then(|(old, new)| (old.starts_at != new.starts_at).then_some(old.starts_at));
            let mut starts = vec![WorkflowStart::FanOut {
                match_id: match_id.clone(),
                old_starts_at,
            }];
            // A series occurrence's own creation (not a later edit) also
            // gets a pre-kickoff reminder — the only invite-shaped
            // notification it ever gets, since a series only configures
            // team-linked sides with no personal invite list (see
            // `MatchReminder`'s doc comment).
            if event.kind == ChangeKind::Insert
                && let Some(new) = new.filter(|new| new.series_id.is_some())
            {
                starts.push(WorkflowStart::MatchReminder(
                    crate::temporal::workflows::MatchReminderInput {
                        match_id: match_id.clone(),
                        starts_at: new.starts_at,
                    },
                ));
            }
            starts
        }
        // A tournament was created or changed (status, entries, start time) →
        // refresh its feed tile for its audience.
        (Pk::Tournament(tournament_id), Sk::Meta) => {
            use agon_services_core::dao::records::TournamentRecord;
            let old_starts_at = event
                .old_record::<TournamentRecord>()
                .zip(event.new_record::<TournamentRecord>())
                .and_then(|(old, new)| {
                    (old.first_round_starts_at != new.first_round_starts_at)
                        .then_some(old.first_round_starts_at)
                });
            vec![WorkflowStart::FanOutTournament {
                tournament_id: tournament_id.clone(),
                old_starts_at,
            }]
        }
        // A series' own insert → materialize its remaining occurrences.
        // Insert only (not every `Modify`): `materialize_series` itself
        // writes this same item repeatedly (bumping
        // `occurrences_generated`, then flipping `status`), and
        // `UseExisting` would make a start off any of those harmless
        // anyway, but there is no reason to even try — the workflow this
        // event would start is already the one doing the writing.
        (Pk::Series(series_id), Sk::Meta) if event.kind == ChangeKind::Insert => {
            vec![WorkflowStart::MaterializeSeries {
                series_id: series_id.clone(),
            }]
        }
        // An invitation meta write → start the accept saga iff this is a
        // pending → accepted transition.
        (Pk::Invitation(_), Sk::Meta) => {
            let Some(new_inv) = event.new_record::<InvitationRecord>() else {
                return Vec::new();
            };
            // Only act on the transition into "accepted", not every modify of an
            // already-accepted invitation.
            let was_accepted = event
                .old_record::<InvitationRecord>()
                .map(|old| old.status == "accepted")
                .unwrap_or(false);
            if new_inv.status != "accepted" || was_accepted {
                return Vec::new();
            }
            // The accepter is the invited user. Skip if unidentified (unresolved
            // token).
            let Some(accepting_user_id) = new_inv.invited_user_id.clone() else {
                return Vec::new();
            };
            // Only match invites drive a re-fan-out; team invites have no feed
            // impact.
            let match_id = match &new_inv.context {
                InvitationContextRecord::Match { match_id, .. } => Some(match_id.clone()),
                InvitationContextRecord::Team { .. }
                | InvitationContextRecord::Tournament { .. } => None,
            };
            vec![WorkflowStart::Accept(
                crate::temporal::workflows::AcceptInvitationInput {
                    invitation_id: new_inv.id.clone(),
                    accepting_user_id,
                    responded_at: new_inv.responded_at.clone().unwrap_or_default(),
                    match_id,
                },
            )]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_backs_off_and_caps() {
        let delays: Vec<i32> = (0..7).map(retry_delay_seconds).collect();
        assert_eq!(delays, [2, 2, 4, 8, 16, 30, 30]);
    }

    use crate::event::{ChangeKind, Image};
    use agon_services_core::dao::records::{
        InvitationContextRecord, InvitationKindRecord, InvitationRecord,
    };

    /// Build a `ChangeEvent` from typed keys and optional old/new records, going
    /// through the same attribute-value (de)serialization the stream uses.
    fn event(
        kind: ChangeKind,
        pk: &str,
        sk: &str,
        old: Option<&InvitationRecord>,
        new: Option<&InvitationRecord>,
    ) -> ChangeEvent {
        let to_image = |r: &InvitationRecord| -> Image { serde_dynamo::to_item(r).unwrap() };
        ChangeEvent::from_envelope(&Envelope {
            event: kind,
            pk: pk.into(),
            sk: sk.into(),
            old_image: old.map(to_image),
            new_image: new.map(to_image),
        })
        .unwrap()
    }

    fn invitation(status: &str, context: InvitationContextRecord) -> InvitationRecord {
        InvitationRecord {
            id: "inv1".into(),
            status: status.into(),
            invited_by_user_id: "u_host".into(),
            invited_user_id: Some("u_guest".into()),
            invite_token: None,
            kind: InvitationKindRecord::User {
                invited_user_id: "u_guest".into(),
            },
            context,
            invited_at: "2026-07-01T10:00:00Z".into(),
            responded_at: Some("2026-07-02T09:00:00Z".into()),
            reserve_spot: false,
        }
    }

    fn match_ctx() -> InvitationContextRecord {
        InvitationContextRecord::Match {
            match_id: "m1".into(),
            match_name: "Tennis".into(),
        }
    }

    fn team_ctx() -> InvitationContextRecord {
        InvitationContextRecord::Team {
            team_id: "t1".into(),
            team_name: "Aces".into(),
        }
    }

    fn match_record(starts_at: &str) -> agon_services_core::dao::records::MatchRecord {
        agon_services_core::dao::records::MatchRecord {
            id: "m1".into(),
            created_by_user_id: "u_host".into(),
            name: "Tennis".into(),
            description: String::new(),
            match_type: "tennis".into(),
            status: "scheduled".into(),
            starts_at: starts_at.into(),
            allow_unassigned: true,
            total_player_count: 0,
            location: None,
            series_id: None,
            tournament_id: None,
            tournament_round: None,
            sides: Default::default(),
            header_photos: Vec::new(),
            authority: Default::default(),
            side_authority: Default::default(),
            confirmed_score: None,
            pending_score: None,
            like_count: 0,
            comment_count: 0,
            live_seq: 0,
            live_tip_seq: None,
            format: None,
            ranked: false,
            open_join: None,
            open_joined_count: 0,
            created_at: "2026-07-01T10:00:00Z".into(),
        }
    }

    /// Build a `ChangeEvent` for a `MatchRecord` write, going through the same
    /// attribute-value (de)serialization the stream uses.
    fn match_event(
        kind: ChangeKind,
        old: Option<&agon_services_core::dao::records::MatchRecord>,
        new: Option<&agon_services_core::dao::records::MatchRecord>,
    ) -> ChangeEvent {
        let to_image = |r: &agon_services_core::dao::records::MatchRecord| -> Image {
            serde_dynamo::to_item(r).unwrap()
        };
        ChangeEvent::from_envelope(&Envelope {
            event: kind,
            pk: "MATCH#m1".into(),
            sk: "#META".into(),
            old_image: old.map(to_image),
            new_image: new.map(to_image),
        })
        .unwrap()
    }

    #[test]
    fn match_meta_write_starts_fanout() {
        let new = match_record("2026-07-11T18:00:00Z");
        let ev = match_event(ChangeKind::Insert, None, Some(&new));
        assert_eq!(
            workflow_for(&ev),
            vec![WorkflowStart::FanOut {
                match_id: "m1".into(),
                old_starts_at: None,
            }]
        );
    }

    #[test]
    fn match_reschedule_passes_old_starts_at() {
        let old = match_record("2026-07-10T18:00:00Z");
        let new = match_record("2026-07-11T18:00:00Z");
        let ev = match_event(ChangeKind::Modify, Some(&old), Some(&new));

        assert_eq!(
            workflow_for(&ev),
            vec![WorkflowStart::FanOut {
                match_id: "m1".into(),
                old_starts_at: Some("2026-07-10T18:00:00Z".into()),
            }]
        );
    }

    #[test]
    fn match_non_reschedule_write_has_no_old_starts_at() {
        let old = match_record("2026-07-10T18:00:00Z");
        let mut new = match_record("2026-07-10T18:00:00Z");
        new.name = "Renamed".into();
        let ev = match_event(ChangeKind::Modify, Some(&old), Some(&new));

        assert_eq!(
            workflow_for(&ev),
            vec![WorkflowStart::FanOut {
                match_id: "m1".into(),
                old_starts_at: None,
            }]
        );
    }

    #[test]
    fn match_meta_remove_starts_nothing() {
        let ev = event(ChangeKind::Remove, "MATCH#m1", "#META", None, None);
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    #[test]
    fn non_meta_match_write_starts_nothing() {
        // A side write under the same match partition is not a fan-out trigger.
        let ev = event(ChangeKind::Modify, "MATCH#m1", "SIDE#s1", None, None);
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    #[test]
    fn series_occurrence_insert_also_starts_reminder() {
        // A series occurrence's own creation gets both the usual fan-out and
        // a pre-kickoff reminder — see `MatchReminder`'s doc comment.
        let mut new = match_record("2026-07-11T18:00:00Z");
        new.series_id = Some("sr1".into());
        let ev = match_event(ChangeKind::Insert, None, Some(&new));

        assert_eq!(
            workflow_for(&ev),
            vec![
                WorkflowStart::FanOut {
                    match_id: "m1".into(),
                    old_starts_at: None,
                },
                WorkflowStart::MatchReminder(crate::temporal::workflows::MatchReminderInput {
                    match_id: "m1".into(),
                    starts_at: "2026-07-11T18:00:00Z".into(),
                }),
            ]
        );
    }

    #[test]
    fn series_occurrence_modify_does_not_restart_reminder() {
        // Only the occurrence's creation should start the reminder, not every
        // later edit (e.g. a rename, a score update).
        let mut old = match_record("2026-07-11T18:00:00Z");
        old.series_id = Some("sr1".into());
        let mut new = old.clone();
        new.name = "Renamed".into();
        let ev = match_event(ChangeKind::Modify, Some(&old), Some(&new));

        assert_eq!(
            workflow_for(&ev),
            vec![WorkflowStart::FanOut {
                match_id: "m1".into(),
                old_starts_at: None,
            }]
        );
    }

    #[test]
    fn non_series_match_insert_has_no_reminder() {
        // An ad-hoc (non-series) match already has its own invite flow — no
        // reminder workflow needed.
        let new = match_record("2026-07-11T18:00:00Z");
        let ev = match_event(ChangeKind::Insert, None, Some(&new));

        assert_eq!(
            workflow_for(&ev),
            vec![WorkflowStart::FanOut {
                match_id: "m1".into(),
                old_starts_at: None,
            }]
        );
    }

    #[test]
    fn series_meta_insert_starts_materialize() {
        let ev = event(ChangeKind::Insert, "SERIES#sr1", "#META", None, None);
        assert_eq!(
            workflow_for(&ev),
            vec![WorkflowStart::MaterializeSeries {
                series_id: "sr1".into()
            }]
        );
    }

    #[test]
    fn series_meta_modify_starts_nothing() {
        // `materialize_series` itself repeatedly rewrites this same item
        // (bumping `occurrences_generated`, then flipping `status`) — those
        // writes must not re-trigger a start.
        let ev = event(ChangeKind::Modify, "SERIES#sr1", "#META", None, None);
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    #[test]
    fn series_meta_remove_starts_nothing() {
        let ev = event(ChangeKind::Remove, "SERIES#sr1", "#META", None, None);
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    #[test]
    fn series_occurrence_claim_insert_starts_nothing() {
        // An occurrence claim item (`Dao::claim_series_occurrence`) is a
        // write under the series' own partition too, but only its `#META`
        // item should ever start `materialize_series`.
        let ev = event(
            ChangeKind::Insert,
            "SERIES#sr1",
            "OCCURRENCE#2026-06-01T10:00:00Z",
            None,
            None,
        );
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    #[test]
    fn accept_transition_starts_accept_saga_with_match_id() {
        let old = invitation("pending", match_ctx());
        let new = invitation("accepted", match_ctx());
        let ev = event(
            ChangeKind::Modify,
            "INVITATION#inv1",
            "#META",
            Some(&old),
            Some(&new),
        );
        assert_eq!(
            workflow_for(&ev),
            vec![WorkflowStart::Accept(
                crate::temporal::workflows::AcceptInvitationInput {
                    invitation_id: "inv1".into(),
                    accepting_user_id: "u_guest".into(),
                    responded_at: "2026-07-02T09:00:00Z".into(),
                    match_id: Some("m1".into()),
                }
            )]
        );
    }

    #[test]
    fn team_invite_accept_has_no_match_fanout() {
        let old = invitation("pending", team_ctx());
        let new = invitation("accepted", team_ctx());
        let ev = event(
            ChangeKind::Modify,
            "INVITATION#inv1",
            "#META",
            Some(&old),
            Some(&new),
        );
        match workflow_for(&ev).as_slice() {
            [WorkflowStart::Accept(input)] => assert_eq!(input.match_id, None),
            other => panic!("expected exactly one accept saga, got {other:?}"),
        }
    }

    #[test]
    fn already_accepted_modify_starts_nothing() {
        // Both images already accepted → not a transition → no saga.
        let old = invitation("accepted", match_ctx());
        let new = invitation("accepted", match_ctx());
        let ev = event(
            ChangeKind::Modify,
            "INVITATION#inv1",
            "#META",
            Some(&old),
            Some(&new),
        );
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    #[test]
    fn pending_insert_starts_nothing() {
        // A freshly-created pending invitation is not yet accepted.
        let new = invitation("pending", match_ctx());
        let ev = event(
            ChangeKind::Insert,
            "INVITATION#inv1",
            "#META",
            None,
            Some(&new),
        );
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    #[test]
    fn accept_without_invited_user_starts_nothing() {
        // An accepted invitation with no resolved invitee (bare token) can't
        // identify the accepter, so the saga is skipped.
        let mut new = invitation("accepted", match_ctx());
        new.invited_user_id = None;
        let ev = event(
            ChangeKind::Modify,
            "INVITATION#inv1",
            "#META",
            None,
            Some(&new),
        );
        assert_eq!(workflow_for(&ev), Vec::new());
    }

    /// A tournament write refreshes its feed tile, passing the old first-round
    /// time along when it moved so stale rows get cleaned up.
    #[test]
    fn tournament_write_fans_out_its_tile() {
        let record = |first_round: &str| -> Image {
            serde_dynamo::to_item(
                serde_json::from_value::<agon_services_core::dao::records::TournamentRecord>(
                    serde_json::json!({
                        "id": "t1", "created_by_user_id": "u", "name": "Cup",
                        "match_type": "football", "format": "knockout", "status": "open",
                        "entry_audience": "teams", "min_teams": 2, "frequency": "weekly",
                        "weekday": 6, "first_round_starts_at": first_round,
                        "seeding": "random", "created_at": "2026-11-01T00:00:00+00:00"
                    }),
                )
                .unwrap(),
            )
            .unwrap()
        };
        let ev = |old: Option<Image>, new: Image| {
            ChangeEvent::from_envelope(&Envelope {
                event: ChangeKind::Modify,
                pk: "TOURNAMENT#t1".into(),
                sk: "#META".into(),
                old_image: old,
                new_image: Some(new),
            })
            .unwrap()
        };
        let same = ev(
            Some(record("2026-11-14T10:00:00+00:00")),
            record("2026-11-14T10:00:00+00:00"),
        );
        assert_eq!(
            workflow_for(&same),
            vec![WorkflowStart::FanOutTournament {
                tournament_id: "t1".into(),
                old_starts_at: None
            }]
        );
        let moved = ev(
            Some(record("2026-11-14T10:00:00+00:00")),
            record("2026-11-21T10:00:00+00:00"),
        );
        assert_eq!(
            workflow_for(&moved),
            vec![WorkflowStart::FanOutTournament {
                tournament_id: "t1".into(),
                old_starts_at: Some("2026-11-14T10:00:00+00:00".into())
            }]
        );
    }
}
