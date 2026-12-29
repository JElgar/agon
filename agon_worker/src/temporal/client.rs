//! Temporal client wrapper the SQS consumer uses to *start* workflows on the
//! relevant stream events, with deterministic (idempotent) workflow ids.
//!
//! Starting a workflow whose id already exists is treated as success (the point
//! of deterministic ids): a redelivered stream event attaches to the existing
//! run rather than erroring or double-processing.

use temporalio_client::{
    Client, ClientOptions, Connection, WorkflowStartOptions,
    envconfig::LoadClientConfigProfileOptions,
};
use temporalio_common::protos::temporal::api::enums::v1::WorkflowIdConflictPolicy;

use super::workflows::{
    AcceptInvitation, AcceptInvitationInput, FanOutMatch, FanOutMatchInput, MatchReminder,
    MatchReminderInput, MaterializeSeries,
};
use super::{
    TASK_QUEUE, accept_workflow_id, fanout_workflow_id, materialize_workflow_id,
    reminder_workflow_id, tournament_fanout_workflow_id,
};

/// Thin wrapper over a Temporal client for starting Agon workflows.
#[derive(Clone)]
pub struct TemporalClient {
    client: Client,
}

impl TemporalClient {
    /// Connect using the standard Temporal env / config profile.
    pub async fn connect() -> Result<Self, Box<dyn std::error::Error>> {
        let (conn_options, client_options) =
            ClientOptions::load_from_config(LoadClientConfigProfileOptions::default())?;
        let connection = Connection::connect(conn_options).await?;
        Ok(Self {
            client: Client::new(connection, client_options)?,
        })
    }

    /// Start (or attach to) the fan-out workflow for a match. Idempotent via the
    /// deterministic `fanout-<match_id>` id: the `UseExisting` conflict policy
    /// means a duplicate start returns a handle to the running run rather than
    /// erroring, so a redelivered stream event is a no-op. `old_starts_at` is
    /// `Some` only when this run was triggered by a reschedule (see
    /// `FanOutMatchInput`).
    pub async fn start_fanout(
        &self,
        match_id: &str,
        old_starts_at: Option<String>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.client
            .start_workflow(
                FanOutMatch::run,
                FanOutMatchInput {
                    match_id: match_id.to_string(),
                    old_starts_at,
                    is_tournament: false,
                },
                WorkflowStartOptions::new(TASK_QUEUE, fanout_workflow_id(match_id))
                    .id_conflict_policy(WorkflowIdConflictPolicy::UseExisting)
                    .build(),
            )
            .await?;
        Ok(())
    }

    /// Start (or attach to) the fan-out of a tournament's own feed tile, same
    /// idempotency as [`Self::start_fanout`].
    pub async fn start_tournament_fanout(
        &self,
        tournament_id: &str,
        old_starts_at: Option<String>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.client
            .start_workflow(
                FanOutMatch::run,
                FanOutMatchInput {
                    match_id: tournament_id.to_string(),
                    old_starts_at,
                    is_tournament: true,
                },
                WorkflowStartOptions::new(TASK_QUEUE, tournament_fanout_workflow_id(tournament_id))
                    .id_conflict_policy(WorkflowIdConflictPolicy::UseExisting)
                    .build(),
            )
            .await?;
        Ok(())
    }

    /// Start (or attach to) the accept-invitation saga. Idempotent via the
    /// deterministic `accept-<invitation_id>` id + `UseExisting` conflict policy.
    pub async fn start_accept(
        &self,
        input: AcceptInvitationInput,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let id = accept_workflow_id(&input.invitation_id);
        self.client
            .start_workflow(
                AcceptInvitation::run,
                input,
                WorkflowStartOptions::new(TASK_QUEUE, id)
                    .id_conflict_policy(WorkflowIdConflictPolicy::UseExisting)
                    .build(),
            )
            .await?;
        Ok(())
    }

    /// Start (or attach to) a series' materialization — generating its
    /// remaining occurrences. Idempotent via the deterministic
    /// `materialize-<series_id>` id + `UseExisting` conflict policy, same as
    /// `start_fanout`/`start_accept` above.
    pub async fn start_materialize_series(
        &self,
        series_id: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.client
            .start_workflow(
                MaterializeSeries::run,
                series_id.to_string(),
                WorkflowStartOptions::new(TASK_QUEUE, materialize_workflow_id(series_id))
                    .id_conflict_policy(WorkflowIdConflictPolicy::UseExisting)
                    .build(),
            )
            .await?;
        Ok(())
    }

    /// Start (or attach to) a match's pre-kickoff reminder. Idempotent via the
    /// deterministic `reminder-<match_id>` id + `UseExisting` conflict policy,
    /// same as the other workflows above.
    pub async fn start_match_reminder(
        &self,
        input: MatchReminderInput,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let id = reminder_workflow_id(&input.match_id);
        self.client
            .start_workflow(
                MatchReminder::run,
                input,
                WorkflowStartOptions::new(TASK_QUEUE, id)
                    .id_conflict_policy(WorkflowIdConflictPolicy::UseExisting)
                    .build(),
            )
            .await?;
        Ok(())
    }
}
