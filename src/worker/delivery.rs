//! Concurrent lease-based delivery and retry policy.
//!
//! Several workers run side by side, so a reminder must not depend on this one finishing:
//!
//! - Quick deliveries (Ting only) are claimed into their own pool and sent in batches to Ting,
//!   while webhook-bearing deliveries use a separate pool with a per-owner cap so one Silicon's
//!   silent webhooks never block others.
//! - Right before each batch or single webhook send, the database is asked whether the claim is
//!   still this worker's and extended for one full lease. A worker that lost its claim sends
//!   nothing more.
//! - Each webhook's final answer, and Ting's, is saved the moment it is known. A retry, by
//!   whichever worker, goes only to channels and webhooks without a saved answer.
//! - A stopping worker claims nothing, lets running sends finish and gives the rest back.
//!
//! One case is left: a worker that dies after a receiver answered and before that is saved.
//! The receiver then gets the same id once more, and should ignore it.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    time::Duration,
};

use chrono::TimeDelta;
use secrecy::ExposeSecret as _;
use sha2::{Digest as _, Sha256};
use tokio::{
    task::JoinSet,
    time::{Instant, sleep, timeout_at},
};
use url::Url;
use uuid::Uuid;

use crate::{
    config::RetrySettings,
    infrastructure::{
        crypto::{EncryptedSecret, SecretCipherKeyring, stored_destination_associated_data},
        identity::{DeliveryOwner, IdentityStore},
        postgres::{
            Claim, ExecutionRow, HookDestinationRow, Outcome, PostgresRepository, RepositoryError,
            Room, Settled,
        },
        webhook::{
            ReminderEvent, WebhookClient, WebhookDeliveryError, WebhookDestination,
            destination_url_is_allowed,
        },
    },
    metrics::Metrics,
    shutdown::Stopping,
};

/// Maximum simultaneous Ting-only deliveries in flight across batches in one worker.
pub(crate) const QUICK_CAPACITY: u32 = 400;
/// Maximum Ting-only deliveries claimed into a single Ting batch call.
pub(crate) const QUICK_CLAIM_MAX: u32 = 100;
/// Concurrent webhook requests for a single reminder occurrence.
pub(crate) const WEBHOOK_FANOUT: usize = 4;

/// A reminder is late when its occurrence was saved more than this after its time. Both times are
/// stored, so the answer is the same at every try. Ting takes the same `key` again only with
/// exactly the same content.
const LATE_AFTER: TimeDelta = TimeDelta::minutes(10);
/// A send ends at least this long before its claim does: time to save the answer.
const SAVE_MARGIN: Duration = Duration::from_secs(5);
/// Waits between tries to save an answer while the database is away for a moment.
const SAVE_RETRIES: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_millis(1_500),
];

/// Why a channel has no final outcome yet.
#[derive(Debug)]
enum Unfinished {
    /// This worker is stopping: the rest is for another one.
    Stopping,
    /// The claim is not this worker's any more: nothing more may be sent.
    ClaimLost,
    /// It was tried and failed.
    Failed(WebhookDeliveryError),
}

impl From<WebhookDeliveryError> for Unfinished {
    fn from(error: WebhookDeliveryError) -> Self {
        Self::Failed(error)
    }
}

/// What ends a delivery round without an outcome to save.
#[derive(Clone, Copy, Debug)]
enum Interruption {
    Stopping,
    ClaimLost,
}

/// Result of one spawned delivery task, so the worker loop can refill freed slots immediately.
pub(crate) enum Finished {
    /// A batch of Ting-only occurrences ended.
    Quick {
        count: u32,
        error: Option<anyhow::Error>,
    },
    /// One webhook-bearing occurrence ended.
    Webhook {
        owner_key: Uuid,
        error: Option<anyhow::Error>,
    },
}

/// Leave for one single send.
struct Permit {
    /// The database's time, which the send is signed with.
    now: chrono::DateTime<chrono::Utc>,
    /// This webhook already gave its final answer to somebody else.
    answered: bool,
    /// When the send has to be over.
    until: Instant,
}

enum SingleWebhook {
    Accepted,
    Rejected(String),
    AlreadyAnswered,
}

/// Claims and concurrently delivers reminder occurrences.
#[derive(Clone, Debug)]
pub struct DeliveryProcessor {
    repository: PostgresRepository,
    identity: IdentityStore,
    webhook_client: WebhookClient,
    ting: Option<crate::infrastructure::ting::Ting>,
    encryption: SecretCipherKeyring,
    worker_id: String,
    lease_duration: Duration,
    max_concurrency: u32,
    retry: RetrySettings,
    metrics: Metrics,
    stopping: Stopping,
    production: bool,
    testing: bool,
    test_webhook_urls: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct DeliveryProcessorConfig {
    pub(crate) production: bool,
    pub(crate) worker_id: String,
    pub(crate) lease_duration: Duration,
    pub(crate) max_concurrency: u32,
    pub(crate) retry: RetrySettings,
}

impl DeliveryProcessor {
    /// Creates a delivery stage from validated process settings.
    #[must_use]
    pub(crate) fn new(
        repository: PostgresRepository,
        identity: IdentityStore,
        webhook_client: WebhookClient,
        encryption: SecretCipherKeyring,
        config: DeliveryProcessorConfig,
        metrics: Metrics,
    ) -> Self {
        Self {
            repository,
            identity,
            webhook_client,
            ting: None,
            encryption,
            worker_id: config.worker_id,
            lease_duration: config.lease_duration,
            max_concurrency: config.max_concurrency,
            retry: config.retry,
            metrics,
            stopping: Stopping::default(),
            production: config.production,
            testing: false,
            test_webhook_urls: Vec::new(),
        }
    }

    pub(crate) fn with_ting(mut self, ting: Option<crate::infrastructure::ting::Ting>) -> Self {
        self.ting = ting;
        self
    }

    /// Stops claiming and sending once `stopping` says so.
    pub(crate) fn with_stopping(mut self, stopping: Stopping) -> Self {
        self.stopping = stopping;
        self
    }

    pub(crate) fn with_test_destinations(mut self, urls: Vec<String>) -> Self {
        self.test_webhook_urls = urls;
        self
    }

    /// Reuses delivery policy against a test environment's repository.
    pub(crate) fn with_repository(&self, repository: PostgresRepository) -> Self {
        let mut delivery = self.clone();
        delivery.repository = repository;
        delivery.testing = true;
        delivery
    }

    /// Returns this process's maximum simultaneous outbound webhook deliveries.
    #[must_use]
    pub(crate) const fn max_concurrency(&self) -> u32 {
        self.max_concurrency
    }

    /// Maximum simultaneous webhook-bearing deliveries claimed for any single owner.
    #[must_use]
    pub(crate) fn each_owner(&self) -> u32 {
        (self.max_concurrency / 4).clamp(1, 8)
    }

    /// Claims deliveries up to the capacities in `room`.
    ///
    /// # Errors
    ///
    /// Returns a database error if claiming fails.
    pub(crate) async fn claim(&self, room: &Room) -> Result<Vec<Claim>, RepositoryError> {
        if self.stopping.is_stopping() {
            return Ok(Vec::new());
        }
        self.repository
            .claim_deliveries(&self.worker_id, None, self.lease_duration, room)
            .await
    }

    /// Claims and drains one delivery batch, awaiting every acquired lease.
    ///
    /// # Errors
    ///
    /// Returns the first persistence/task error after all claimed executions
    /// have been processed, avoiding abandoned leases within this process.
    pub async fn run_once(&self) -> anyhow::Result<usize> {
        if self.stopping.is_stopping() {
            return Ok(0);
        }
        let room = Room {
            quick: QUICK_CLAIM_MAX,
            webhooks: self.max_concurrency,
            each_owner: self.each_owner(),
            busy: Vec::new(),
        };
        let claims = self.claim(&room).await?;
        let claimed = claims.len();
        let mut tasks = JoinSet::new();
        let mut quick = Vec::new();
        for claim in claims {
            if claim.webhooks {
                let processor = self.clone();
                tasks.spawn(async move { processor.deliver_with_webhooks(claim).await });
            } else {
                quick.push(claim);
            }
        }
        if !quick.is_empty() {
            let processor = self.clone();
            tasks.spawn(async move { processor.deliver_quick_batch(quick).await });
        }

        let mut first_error = None;
        while let Some(result) = tasks.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error.into());
                    }
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(claimed),
        }
    }

    /// Delivers a batch of Ting-only occurrences with batched owner resolution, lease renewal,
    /// Ting API calls, and settlement.
    pub(crate) async fn deliver_quick_batch(&self, claims: Vec<Claim>) -> anyhow::Result<()> {
        if claims.is_empty() {
            return Ok(());
        }
        if self.stopping.is_stopping() {
            self.release_all(&claims).await?;
            return Ok(());
        }

        let keys: Vec<Uuid> = claims
            .iter()
            .map(|claim| claim.owner_key)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let Ok(owners) = self.identity.owners_for_delivery(&keys).await else {
            let settled: Vec<Settled> = claims
                .iter()
                .map(|claim| {
                    self.settle_error(&claim.execution, &retryable("Reminder owner lookup failed"))
                })
                .collect();
            self.settle_and_count(&settled).await?;
            return Ok(());
        };

        let mut settled = Vec::with_capacity(claims.len());
        let mut to_send: Vec<(Claim, DeliveryOwner, ReminderEvent)> = Vec::new();
        for claim in claims {
            let owner = owners.get(&claim.owner_key);
            if let Some(owner) = owner
                && owner.status != "active"
            {
                settled.push(self.settle_error(
                    &claim.execution,
                    &terminal("Reminder owner is no longer active"),
                ));
                continue;
            }
            let webhooks = quick_webhook_status(&claim.execution);
            if claim.execution.ting_status != "pending" {
                let ting = known_ting_status(&claim.execution.ting_status);
                settled.push(self.settle_one(&claim.execution, &Ok(ting), &Ok(webhooks)));
                continue;
            }
            if self.testing {
                settled.push(self.settle_one(&claim.execution, &Ok("simulated"), &Ok(webhooks)));
                continue;
            }
            if self.ting.is_none() {
                settled.push(self.settle_one(&claim.execution, &Ok("disabled"), &Ok(webhooks)));
                continue;
            }
            let Some(owner) = owner.cloned() else {
                settled.push(self.settle_one(&claim.execution, &Ok("unsubscribed"), &Ok(webhooks)));
                continue;
            };
            let event = build_event(&claim.execution, Some(&owner));
            to_send.push((claim, owner, event));
        }

        if !to_send.is_empty() {
            self.send_ting_batch(to_send, &mut settled).await?;
        }
        self.settle_and_count(&settled).await?;
        Ok(())
    }

    async fn send_ting_batch(
        &self,
        to_send: Vec<(Claim, DeliveryOwner, ReminderEvent)>,
        settled: &mut Vec<Settled>,
    ) -> anyhow::Result<()> {
        if self.stopping.is_stopping() {
            for (claim, _, _) in &to_send {
                self.repository
                    .release_delivery(claim.execution.id, &self.worker_id, None)
                    .await?;
            }
            return Ok(());
        }
        let Some(ting) = &self.ting else {
            return Ok(());
        };
        let ids: Vec<Uuid> = to_send.iter().map(|(c, _, _)| c.execution.id).collect();
        let asked_at = Instant::now();
        let Ok(alive_ids) = self
            .repository
            .renew_delivery_leases(&ids, &self.worker_id, self.lease_duration)
            .await
        else {
            for (claim, _, _) in &to_send {
                settled.push(self.settle_error(
                    &claim.execution,
                    &retryable("The delivery claim could not be checked"),
                ));
            }
            return Ok(());
        };
        let alive: HashSet<Uuid> = alive_ids.into_iter().collect();
        let mut active = Vec::with_capacity(alive.len());
        for entry in to_send {
            if alive.contains(&entry.0.execution.id) {
                active.push(entry);
            } else {
                tracing::info!(
                    execution.id = %entry.0.execution.id,
                    "delivery claim ended; another worker or a change took over"
                );
            }
        }
        if active.is_empty() {
            return Ok(());
        }

        let margin = SAVE_MARGIN.min(self.lease_duration / 4);
        let until = asked_at + self.lease_duration.saturating_sub(margin);
        let request_items: Vec<(&str, &ReminderEvent)> = active
            .iter()
            .map(|(_, owner, event)| (owner.uuid.as_str(), event))
            .collect();
        let raw_results = timeout_at(until, ting.send_many(&request_items))
            .await
            .unwrap_or_else(|_| vec![Err(retryable("Ting did not answer in time")); active.len()]);

        let mut ting_answers: Vec<(Uuid, &'static str)> = Vec::with_capacity(active.len());
        let mut final_results = Vec::with_capacity(active.len());
        for ((claim, owner, _), result) in active.iter().zip(raw_results) {
            let outcome = match result {
                Ok("unsubscribed") if !owner.ting_registered => Err(retryable(
                    "Ting is waiting for the Silicon to open Remind or enable notifications",
                )),
                Ok(status) => {
                    ting_answers.push((claim.execution.id, status));
                    Ok(status)
                }
                Err(error) => {
                    if !error.is_retryable() {
                        ting_answers.push((claim.execution.id, "failed"));
                    }
                    Err(error)
                }
            };
            final_results.push(outcome);
        }
        self.save_ting_answers(&ting_answers).await;

        for ((claim, _, _), ting_result) in active.into_iter().zip(final_results) {
            let webhooks = quick_webhook_status(&claim.execution);
            settled.push(self.settle_one(&claim.execution, &ting_result, &Ok(webhooks)));
        }
        Ok(())
    }

    /// Delivers one occurrence that also has webhooks, running Ting and parallel webhooks together.
    pub(crate) async fn deliver_with_webhooks(&self, claim: Claim) -> anyhow::Result<()> {
        let owner = match self.resolve_owner(claim.owner_key).await {
            Ok(owner) => owner,
            Err(error) => {
                let settled = self.settle_error(&claim.execution, &error);
                self.settle_and_count(&[settled]).await?;
                return Ok(());
            }
        };
        let event = build_event(&claim.execution, owner.as_ref());
        let ting_registered = owner.as_ref().is_some_and(|row| row.ting_registered);
        let (ting, hooks) = tokio::join!(
            async {
                if claim.execution.ting_status == "pending" {
                    self.deliver_ting(&event, ting_registered).await
                } else {
                    Ok(known_ting_status(&claim.execution.ting_status))
                }
            },
            async {
                if claim.execution.webhook_status == "pending" {
                    self.deliver_webhooks(claim.owner_key, &event).await
                } else {
                    Ok(known_webhook_status(&claim.execution.webhook_status))
                }
            }
        );
        let (ting, hooks) = match (failed_or_settled(ting), failed_or_settled(hooks)) {
            (Ok(ting), Ok(hooks)) => (ting, hooks),
            (Err(Interruption::ClaimLost), _) | (_, Err(Interruption::ClaimLost)) => {
                tracing::info!(
                    execution.id = %claim.execution.id,
                    "delivery claim ended; another worker or a change took over"
                );
                return Ok(());
            }
            _ => {
                self.repository
                    .release_delivery(claim.execution.id, &self.worker_id, None)
                    .await?;
                return Ok(());
            }
        };
        let settled = self.settle_one(&claim.execution, &ting, &hooks);
        self.settle_and_count(&[settled]).await?;
        Ok(())
    }

    async fn release_all(&self, claims: &[Claim]) -> anyhow::Result<()> {
        for claim in claims {
            self.repository
                .release_delivery(claim.execution.id, &self.worker_id, None)
                .await?;
        }
        Ok(())
    }

    /// Asks the database right before one single send whether the claim is still ours, and
    /// makes it last one full lease from now.
    async fn before_send(
        &self,
        execution_id: Uuid,
        destination_id: Option<Uuid>,
    ) -> Result<Permit, Unfinished> {
        if self.stopping.is_stopping() {
            return Err(Unfinished::Stopping);
        }
        // Counted from before the question, so it always ends before the lease in the database.
        let asked_at = Instant::now();
        let lease = self
            .repository
            .renew_delivery_lease(
                execution_id,
                &self.worker_id,
                None,
                self.lease_duration,
                destination_id,
            )
            .await
            .map_err(|_| retryable("The delivery claim could not be checked"))?
            .ok_or(Unfinished::ClaimLost)?;
        let margin = SAVE_MARGIN.min(self.lease_duration / 4);
        Ok(Permit {
            now: lease.now,
            answered: lease.answered.is_some(),
            until: asked_at + self.lease_duration.saturating_sub(margin),
        })
    }

    /// Saves what a receiver answered. Losing it would send the reminder again, so a database
    /// that is away for a moment is waited for.
    async fn save_answer<F, Saved>(&self, execution_id: Option<Uuid>, write: F)
    where
        F: Fn() -> Saved,
        Saved: Future<Output = Result<(), RepositoryError>>,
    {
        for wait in SAVE_RETRIES {
            match write().await {
                Ok(()) => return,
                Err(error) => {
                    tracing::warn!(execution.id = ?execution_id, %error, "saving a delivery answer will be tried again");
                    sleep(wait).await;
                }
            }
        }
        if let Err(error) = write().await {
            tracing::error!(execution.id = ?execution_id, %error, "a delivery answer could not be saved");
        }
    }

    async fn save_ting_answers(&self, answers: &[(Uuid, &str)]) {
        if answers.is_empty() {
            return;
        }
        let one = (answers.len() == 1).then(|| answers[0].0);
        self.save_answer(one, || self.repository.record_ting_answers(answers))
            .await;
    }

    fn retry_window_exhausted(&self, execution: &ExecutionRow) -> bool {
        let now = execution.attempted_at.unwrap_or(execution.created_at);
        let elapsed = (now - execution.created_at)
            .to_std()
            .unwrap_or(Duration::ZERO);
        elapsed >= self.retry.window
    }

    fn settle_one(
        &self,
        execution: &ExecutionRow,
        ting: &Result<&'static str, WebhookDeliveryError>,
        hooks: &Result<&'static str, WebhookDeliveryError>,
    ) -> Settled {
        let last_attempt = self.retry_window_exhausted(execution);
        let ting_status = channel_status(ting, last_attempt);
        let webhook_status = channel_status(hooks, last_attempt);

        // A terminal failure in one channel must never suppress retries for the other.
        let outcome = if ting_status == "pending" || webhook_status == "pending" {
            let reason = [ting, hooks]
                .into_iter()
                .filter_map(|result| result.as_ref().err())
                .find(|error| error.is_retryable())
                .map_or("Delivery is pending", WebhookDeliveryError::reason)
                .to_owned();
            let attempt = u16::try_from(execution.attempt_count).unwrap_or(u16::MAX);
            Outcome::Again(retry_delay(&self.retry, execution.id, attempt), reason)
        } else if ting_status == "failed" || webhook_status == "failed" {
            let reason = ting
                .as_ref()
                .err()
                .or(hooks.as_ref().err())
                .map_or("A delivery channel failed", WebhookDeliveryError::reason)
                .to_owned();
            Outcome::Failed(reason)
        } else if ting_status == "unsubscribed" && webhook_status == "none" {
            Outcome::Failed("Ting has no Remind subscription and there are no webhooks".to_owned())
        } else {
            Outcome::Delivered(webhook_status == "delivered")
        };

        Settled {
            execution_id: execution.id,
            ting: ting_status,
            webhooks: webhook_status,
            outcome,
        }
    }

    fn settle_error(&self, execution: &ExecutionRow, error: &WebhookDeliveryError) -> Settled {
        let attempt = u16::try_from(execution.attempt_count).unwrap_or(u16::MAX);
        let ting = known_ting_status(&execution.ting_status);
        let webhooks = known_webhook_status(&execution.webhook_status);
        let outcome = if error.is_retryable() && !self.retry_window_exhausted(execution) {
            Outcome::Again(
                retry_delay(&self.retry, execution.id, attempt),
                error.reason().to_owned(),
            )
        } else {
            Outcome::Failed(error.reason().to_owned())
        };
        Settled {
            execution_id: execution.id,
            ting,
            webhooks,
            outcome,
        }
    }

    async fn settle_and_count(&self, settled: &[Settled]) -> anyhow::Result<()> {
        if settled.is_empty() {
            return Ok(());
        }
        let applied: HashSet<Uuid> = self
            .repository
            .settle_deliveries(&self.worker_id, None, settled)
            .await?
            .into_iter()
            .collect();
        for one in settled {
            if !applied.contains(&one.execution_id) {
                continue;
            }
            match one.outcome {
                Outcome::Delivered(_) => self.metrics.deliveries_succeeded.inc(),
                Outcome::Again(_, _) => self.metrics.deliveries_retried.inc(),
                Outcome::Failed(_) => self.metrics.deliveries_failed.inc(),
            };
        }
        Ok(())
    }

    async fn deliver_ting(
        &self,
        event: &ReminderEvent,
        ting_registered: bool,
    ) -> Result<&'static str, Unfinished> {
        if self.testing {
            return Ok("simulated");
        }
        let Some(ting) = &self.ting else {
            return Ok("disabled");
        };
        let Some(recipient) = &event.silicon_uuid else {
            return Ok("unsubscribed");
        };
        let permit = self.before_send(event.execution_id, None).await?;
        let sent = timeout_at(permit.until, ting.send(recipient, event))
            .await
            .unwrap_or_else(|_| Err(retryable("Ting did not answer in time")));
        let result = match sent {
            Ok(result) => result,
            Err(error) => {
                if !error.is_retryable() {
                    self.save_ting_answers(&[(event.execution_id, "failed")])
                        .await;
                }
                return Err(error.into());
            }
        };
        if result == "unsubscribed" && !ting_registered {
            return Err(retryable(
                "Ting is waiting for the Silicon to open Remind or enable notifications",
            )
            .into());
        }
        self.save_ting_answers(&[(event.execution_id, result)])
            .await;
        Ok(result)
    }

    /// Sends to every webhook that has not given its final answer yet, up to [`WEBHOOK_FANOUT`]
    /// at a time.
    async fn deliver_webhooks(
        &self,
        key: Uuid,
        event: &ReminderEvent,
    ) -> Result<&'static str, Unfinished> {
        let answers: HashMap<Uuid, _> = self
            .repository
            .webhook_answers(event.execution_id)
            .await
            .map_err(|_| retryable("Webhook answer lookup failed"))?
            .into_iter()
            .map(|answer| (answer.destination_id, answer))
            .collect();
        let rows = self
            .repository
            .destinations_for_owner_account(key)
            .await
            .map_err(|_| retryable("Webhook destination lookup failed"))?;
        if rows.is_empty() && answers.is_empty() {
            return Ok("none");
        }
        let mut delivered = answers.values().any(|answer| answer.status == "accepted");
        let mut rejected = answers
            .values()
            .find(|answer| answer.status == "rejected")
            .map(|answer| answer.reason.clone().unwrap_or_default());
        let mut again = None;
        let mut pending = self
            .prepare_pending_webhooks(
                &rows,
                &answers,
                event.execution_id,
                &mut rejected,
                &mut again,
            )
            .await;

        let mut tasks = JoinSet::new();
        let mut interrupted: Option<Interruption> = None;

        while tasks.len() < WEBHOOK_FANOUT && !self.stopping.is_stopping() {
            let Some((destination_id, destination)) = pending.pop_front() else {
                break;
            };
            self.spawn_webhook(&mut tasks, destination_id, destination, event);
        }

        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok(Ok(SingleWebhook::Accepted)) => delivered = true,
                Ok(Ok(SingleWebhook::Rejected(reason))) => rejected = rejected.or(Some(reason)),
                Ok(Ok(SingleWebhook::AlreadyAnswered)) => {}
                Ok(Err(Unfinished::Failed(error))) => {
                    again.get_or_insert(error);
                }
                Ok(Err(Unfinished::ClaimLost)) => {
                    interrupted = Some(Interruption::ClaimLost);
                }
                Ok(Err(Unfinished::Stopping)) => {
                    if !matches!(interrupted, Some(Interruption::ClaimLost)) {
                        interrupted = Some(Interruption::Stopping);
                    }
                }
                Err(_) => {
                    again.get_or_insert(retryable("Webhook delivery task did not finish"));
                }
            }
            if interrupted.is_none()
                && !self.stopping.is_stopping()
                && let Some((destination_id, destination)) = pending.pop_front()
            {
                self.spawn_webhook(&mut tasks, destination_id, destination, event);
            }
        }

        match interrupted {
            Some(Interruption::ClaimLost) => return Err(Unfinished::ClaimLost),
            Some(Interruption::Stopping) => return Err(Unfinished::Stopping),
            None if !pending.is_empty() && self.stopping.is_stopping() => {
                return Err(Unfinished::Stopping);
            }
            None => {}
        }
        if let Some(error) = again {
            return Err(error.into());
        }
        if let Some(reason) = rejected {
            return Err(WebhookDeliveryError::Terminal { reason }.into());
        }
        Ok(if delivered { "delivered" } else { "simulated" })
    }

    async fn prepare_pending_webhooks(
        &self,
        rows: &[HookDestinationRow],
        answers: &HashMap<Uuid, crate::infrastructure::postgres::WebhookAnswer>,
        execution_id: Uuid,
        rejected: &mut Option<String>,
        again: &mut Option<WebhookDeliveryError>,
    ) -> VecDeque<(Uuid, WebhookDestination)> {
        let mut pending = VecDeque::new();
        for row in rows.iter().filter(|row| !answers.contains_key(&row.id)) {
            match self.decrypt_destination(row) {
                Ok(destination) => {
                    if self.testing
                        && !self
                            .test_webhook_urls
                            .iter()
                            .any(|url| url == destination.endpoint_url.as_str())
                    {
                        continue;
                    }
                    pending.push_back((row.id, destination));
                }
                Err(error) if error.is_retryable() => {
                    again.get_or_insert(error);
                }
                Err(error) => {
                    let reason = error.reason().to_owned();
                    self.save_answer(Some(execution_id), || {
                        self.repository.record_webhook_answer(
                            execution_id,
                            row.id,
                            Some(reason.as_str()),
                        )
                    })
                    .await;
                    *rejected = rejected.take().or(Some(reason));
                }
            }
        }
        pending
    }

    fn spawn_webhook(
        &self,
        tasks: &mut JoinSet<Result<SingleWebhook, Unfinished>>,
        destination_id: Uuid,
        destination: WebhookDestination,
        event: &ReminderEvent,
    ) {
        let processor = self.clone();
        let event = event.clone();
        tasks.spawn(async move {
            processor
                .deliver_single_webhook(destination_id, destination, event)
                .await
        });
    }

    async fn deliver_single_webhook(
        &self,
        destination_id: Uuid,
        destination: WebhookDestination,
        event: ReminderEvent,
    ) -> Result<SingleWebhook, Unfinished> {
        let permit = self
            .before_send(event.execution_id, Some(destination_id))
            .await?;
        if permit.answered {
            return Ok(SingleWebhook::AlreadyAnswered);
        }
        let result = timeout_at(
            permit.until,
            self.webhook_client
                .deliver(&destination, &event, permit.now),
        )
        .await
        .unwrap_or_else(|_| Err(retryable("Webhook did not answer in time")));
        let rejection = match result {
            Ok(_) => None,
            Err(error) if error.is_retryable() => return Err(error.into()),
            Err(error) => Some(error.reason().to_owned()),
        };
        self.save_answer(Some(event.execution_id), || {
            self.repository.record_webhook_answer(
                event.execution_id,
                destination_id,
                rejection.as_deref(),
            )
        })
        .await;
        Ok(match rejection {
            None => SingleWebhook::Accepted,
            Some(reason) => SingleWebhook::Rejected(reason),
        })
    }

    /// Resolve the stable recipient and check production lifecycle state even for a sandbox copy.
    async fn resolve_owner(
        &self,
        key: Uuid,
    ) -> Result<Option<DeliveryOwner>, WebhookDeliveryError> {
        let owner = self
            .identity
            .owners_for_delivery(&[key])
            .await
            .map_err(|_| retryable("Reminder owner lookup failed"))?
            .remove(&key);
        if let Some(owner) = &owner
            && owner.status != "active"
        {
            return Err(terminal("Reminder owner is no longer active"));
        }
        Ok(owner)
    }

    fn decrypt_destination(
        &self,
        row: &HookDestinationRow,
    ) -> Result<WebhookDestination, WebhookDeliveryError> {
        let key_version = row.encryption_key_version;
        let url = EncryptedSecret {
            key_version,
            nonce: row.endpoint_url_nonce.clone(),
            ciphertext: row.endpoint_url_ciphertext.clone(),
        };
        let secret = EncryptedSecret {
            key_version,
            nonce: row.signing_secret_nonce.clone(),
            ciphertext: row.signing_secret_ciphertext.clone(),
        };
        let aad = |field| {
            stored_destination_associated_data(
                row.aad_version,
                row.org_id.as_deref(),
                &row.silicon_id,
                row.id,
                row.owner_principal_id,
                field,
            )
            .map_err(|_| terminal("Webhook destination has unusable associated data"))
        };
        let url_aad = aad("endpoint_url")?;
        let secret_aad = aad("signing_secret")?;
        let endpoint_url = self
            .encryption
            .decrypt(&url, &url_aad)
            .map_err(|_| retryable("Webhook destination URL could not be decrypted"))?;
        let signing_secret = self
            .encryption
            .decrypt(&secret, &secret_aad)
            .map_err(|_| retryable("Webhook signing credential could not be decrypted"))?;
        let endpoint_url = Url::parse(endpoint_url.expose_secret())
            .map_err(|_| terminal("Webhook destination URL is malformed"))?;
        if !destination_url_is_allowed(&endpoint_url, self.production && !self.testing) {
            return Err(terminal("Webhook destination URL is not allowed"));
        }
        Ok(WebhookDestination {
            endpoint_url,
            signing_secret,
        })
    }
}

fn build_event(execution: &ExecutionRow, owner: Option<&DeliveryOwner>) -> ReminderEvent {
    ReminderEvent {
        execution_id: execution.id,
        schedule_id: execution.schedule_id,
        silicon_id: owner
            .map(|account| &account.id)
            .filter(|id| !id.is_empty())
            .unwrap_or(&execution.silicon_id)
            .clone(),
        silicon_uuid: owner.map(|account| account.uuid.clone()),
        text: execution.text.clone(),
        scheduled_for: execution.scheduled_for,
        timezone: execution.timezone.clone(),
        late: execution.created_at - execution.scheduled_for > LATE_AFTER,
    }
}

/// Calculates capped exponential delay with deterministic execution jitter.
#[must_use]
pub fn retry_delay(policy: &RetrySettings, execution_id: Uuid, attempt: u16) -> Duration {
    let exponent = u32::from(attempt.saturating_sub(1).min(31));
    let multiplier = 1_u128 << exponent;
    let maximum_ms = policy.max_delay.as_millis();
    let base_ms = policy.base_delay.as_millis();
    let delay_ms = base_ms.saturating_mul(multiplier).min(maximum_ms);
    let jitter_window = delay_ms.saturating_mul(u128::from(policy.jitter_percent)) / 100;
    let mut hasher = Sha256::new();
    hasher.update(execution_id.as_bytes());
    hasher.update(attempt.to_be_bytes());
    let digest = hasher.finalize();
    let entropy = u64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    let jitter = if jitter_window == 0 {
        0
    } else {
        u128::from(entropy) % jitter_window.saturating_add(1)
    };
    let total_ms = delay_ms.saturating_add(jitter).min(maximum_ms);
    Duration::from_millis(u64::try_from(total_ms).unwrap_or(u64::MAX))
}

fn failed_or_settled(
    result: Result<&'static str, Unfinished>,
) -> Result<Result<&'static str, WebhookDeliveryError>, Interruption> {
    match result {
        Ok(status) => Ok(Ok(status)),
        Err(Unfinished::Failed(error)) => Ok(Err(error)),
        Err(Unfinished::Stopping) => Err(Interruption::Stopping),
        Err(Unfinished::ClaimLost) => Err(Interruption::ClaimLost),
    }
}

fn channel_status(
    result: &Result<&'static str, WebhookDeliveryError>,
    last_attempt: bool,
) -> &'static str {
    match result {
        Ok(status) => status,
        Err(error) if error.is_retryable() && !last_attempt => "pending",
        Err(_) => "failed",
    }
}

fn quick_webhook_status(execution: &ExecutionRow) -> &'static str {
    if matches!(execution.webhook_status.as_str(), "pending" | "untracked") {
        "none"
    } else {
        known_webhook_status(&execution.webhook_status)
    }
}

fn known_ting_status(status: &str) -> &'static str {
    match status {
        "untracked" => "untracked",
        "accepted" => "accepted",
        "blocked" => "blocked",
        "unsubscribed" => "unsubscribed",
        "disabled" => "disabled",
        "simulated" => "simulated",
        "failed" => "failed",
        _ => "pending",
    }
}

fn known_webhook_status(status: &str) -> &'static str {
    match status {
        "untracked" => "untracked",
        "delivered" => "delivered",
        "none" => "none",
        "simulated" => "simulated",
        "failed" => "failed",
        _ => "pending",
    }
}

fn retryable(reason: &'static str) -> WebhookDeliveryError {
    WebhookDeliveryError::Retryable {
        reason: reason.to_owned(),
    }
}

fn terminal(reason: &'static str) -> WebhookDeliveryError {
    WebhookDeliveryError::Terminal {
        reason: reason.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, time::Duration};

    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use chrono::Utc;
    use secrecy::SecretString;
    use uuid::Uuid;

    use crate::{
        config::RetrySettings,
        infrastructure::{
            crypto::{
                SecretCipherKeyring, destination_field_associated_data,
                destination_field_associated_data_v2,
            },
            postgres::{HookDestinationRow, PostgresRepository},
            webhook::{WebhookClient, WebhookDeliveryError},
        },
        metrics::Metrics,
    };

    use super::{DeliveryProcessor, DeliveryProcessorConfig, retry_delay};

    #[tokio::test]
    async fn a_test_environment_cannot_deliver_for_an_owner_removed_in_production()
    -> anyhow::Result<()> {
        let production_db = crate::test_support::TestPostgres::start().await?;
        let environment_db = crate::test_support::TestPostgres::start().await?;
        let production_pool = production_db.pool(2).await?;
        let environment_pool = environment_db.pool(2).await?;
        let key = Uuid::now_v7();
        for pool in [&production_pool, &environment_pool] {
            crate::infrastructure::postgres::migrate(pool).await?;
            sqlx::query("INSERT INTO accounts(uuid,kind,public_id,status,looked_up_at) VALUES('Owner','silicon','si:owner','active',clock_timestamp())").execute(pool).await?;
            sqlx::query("INSERT INTO account_keys(storage_id,account_uuid,origin) VALUES($1,'Owner','accounts')").bind(key).execute(pool).await?;
        }
        let schedule = Uuid::now_v7();
        let execution_id = Uuid::now_v7();
        sqlx::query("INSERT INTO schedules(id,org_id,owner_principal_id,silicon_id,reminder_text,schedule_kind,cron_expression) VALUES($1,NULL,$2,'si:owner','fixture','one_time','* * * * *')")
            .bind(schedule).bind(key).execute(&environment_pool).await?;
        sqlx::query("INSERT INTO executions(id,schedule_id,org_id,silicon_id,schedule_version,schedule_kind,scheduled_for,reminder_text,timezone,next_attempt_at) VALUES($1,$2,NULL,'si:owner',1,'one_time',clock_timestamp(),'fixture','UTC',clock_timestamp())")
            .bind(execution_id).bind(schedule).execute(&environment_pool).await?;
        let encryption = SecretCipherKeyring::from_base64url(
            1,
            &BTreeMap::from([(1, SecretString::from(URL_SAFE_NO_PAD.encode([7; 32])))]),
        )?;
        let processor = DeliveryProcessor::new(
            PostgresRepository::new(production_pool.clone()),
            crate::test_support::identity_store(production_pool.clone(), "http://127.0.0.1:9")?,
            WebhookClient::new(Duration::from_secs(1), Duration::from_secs(1), 1024)?,
            encryption,
            DeliveryProcessorConfig {
                production: false,
                worker_id: "removed-owner".into(),
                lease_duration: Duration::from_secs(60),
                max_concurrency: 1,
                retry: policy(),
            },
            Metrics::new(),
        )
        .with_repository(PostgresRepository::new(environment_pool.clone()));
        assert!(processor.resolve_owner(key).await.is_ok());
        for status in ["access_removed", "deleted"] {
            sqlx::query("UPDATE accounts SET status=$1 WHERE uuid='Owner'")
                .bind(status)
                .execute(&production_pool)
                .await?;
            assert!(matches!(
                processor.resolve_owner(key).await,
                Err(WebhookDeliveryError::Terminal { .. })
            ));
        }
        let still_active: String =
            sqlx::query_scalar("SELECT status FROM accounts WHERE uuid='Owner'")
                .fetch_one(&environment_pool)
                .await?;
        assert_eq!(
            still_active, "active",
            "the sandbox copy cannot override production lifecycle state"
        );
        Ok(())
    }

    #[tokio::test]
    async fn decrypted_destination_respects_development_production_and_sandbox_policy()
    -> anyhow::Result<()> {
        let encryption = SecretCipherKeyring::from_base64url(
            1,
            &BTreeMap::from([(1, SecretString::from(URL_SAFE_NO_PAD.encode([7; 32])))]),
        )?;
        let pool =
            sqlx::postgres::PgPoolOptions::new().connect_lazy("postgres://localhost/unused")?;
        let repository = PostgresRepository::new(pool.clone());
        let mut processor = DeliveryProcessor::new(
            repository,
            crate::test_support::identity_store(pool, "http://127.0.0.1:9")?,
            WebhookClient::new(Duration::from_secs(1), Duration::from_secs(1), 1024)?,
            encryption.clone(),
            DeliveryProcessorConfig {
                production: false,
                worker_id: "policy-test".into(),
                lease_duration: Duration::from_secs(60),
                max_concurrency: 1,
                retry: policy(),
            },
            Metrics::new(),
        );
        let id = Uuid::from_u128(5);
        let owner = Uuid::from_u128(6);
        for (scheme, aad_version) in [("http", 1_i16), ("https", 1), ("http", 2), ("https", 2)] {
            let endpoint = format!("{scheme}://127.0.0.1:8787/reminders");
            let aad = |field| {
                if aad_version == 1 {
                    destination_field_associated_data("test", "si:clock", field)
                } else {
                    destination_field_associated_data_v2(id, owner, field)
                }
            };
            let url =
                encryption.encrypt(&SecretString::from(endpoint.clone()), &aad("endpoint_url"))?;
            let secret = encryption.encrypt(
                &SecretString::from("fixture-signing-secret"),
                &aad("signing_secret"),
            )?;
            let now = Utc::now();
            let row = HookDestinationRow {
                id,
                org_id: (aad_version == 1).then(|| "test".to_owned()),
                owner_principal_id: owner,
                silicon_id: "si:clock".into(),
                endpoint_url_ciphertext: url.ciphertext,
                endpoint_url_nonce: url.nonce,
                signing_secret_ciphertext: secret.ciphertext,
                signing_secret_nonce: secret.nonce,
                encryption_key_version: 1,
                version: 1,
                disabled_at: None,
                purge_after: None,
                created_at: now,
                updated_at: now,
                aad_version,
            };
            for production in [false, true] {
                for testing in [false, true] {
                    processor.production = production;
                    processor.testing = testing;
                    let result = processor.decrypt_destination(&row);
                    if production && !testing {
                        assert!(matches!(result, Err(WebhookDeliveryError::Terminal { .. })));
                    } else {
                        assert_eq!(result?.endpoint_url.as_str(), endpoint);
                    }
                }
            }
        }
        Ok(())
    }

    fn policy() -> RetrySettings {
        RetrySettings {
            window: Duration::from_hours(72),
            base_delay: Duration::from_secs(30),
            max_delay: Duration::from_secs(3_600),
            jitter_percent: 20,
        }
    }

    #[tokio::test]
    async fn retries_keep_going_past_eight_attempts_until_the_window_elapses() -> anyhow::Result<()>
    {
        let encryption = SecretCipherKeyring::from_base64url(
            1,
            &BTreeMap::from([(1, SecretString::from(URL_SAFE_NO_PAD.encode([7; 32])))]),
        )?;
        let pool =
            sqlx::postgres::PgPoolOptions::new().connect_lazy("postgres://localhost/unused")?;
        let processor = DeliveryProcessor::new(
            PostgresRepository::new(pool.clone()),
            crate::test_support::identity_store(pool, "http://127.0.0.1:9")?,
            WebhookClient::new(Duration::from_secs(1), Duration::from_secs(1), 1024)?,
            encryption,
            DeliveryProcessorConfig {
                production: false,
                worker_id: "retry-window-test".into(),
                lease_duration: Duration::from_secs(60),
                max_concurrency: 1,
                retry: policy(),
            },
            Metrics::new(),
        );
        let created = Utc::now();
        let make_row = |attempt_count: i32, elapsed: chrono::TimeDelta| {
            crate::infrastructure::postgres::ExecutionRow {
                id: Uuid::now_v7(),
                schedule_id: Uuid::now_v7(),
                org_id: None,
                silicon_id: "si:one".to_owned(),
                schedule_version: 1,
                schedule_kind: "one_time".to_owned(),
                scheduled_for: created,
                text: "wake".to_owned(),
                timezone: "UTC".to_owned(),
                status: "retrying".to_owned(),
                ting_status: "pending".to_owned(),
                webhook_status: "none".to_owned(),
                attempt_count,
                next_attempt_at: Some(created + elapsed),
                attempted_at: Some(created + elapsed),
                delivered_at: None,
                hook_event_id: None,
                failure_reason: None,
                lease_owner: Some("retry-window-test".to_owned()),
                lease_expires_at: Some(created + elapsed + chrono::TimeDelta::seconds(60)),
                created_at: created,
                updated_at: created + elapsed,
            }
        };
        let transient = Err(WebhookDeliveryError::Retryable {
            reason: "Ting is temporarily unavailable".to_owned(),
        });
        let mid_outage = processor.settle_one(
            &make_row(20, chrono::TimeDelta::hours(24)),
            &transient,
            &Ok("none"),
        );
        assert!(matches!(
            mid_outage.outcome,
            crate::infrastructure::postgres::Outcome::Again(delay, _) if delay <= Duration::from_secs(3_600)
        ));
        assert_eq!(mid_outage.ting, "pending");

        let expired = processor.settle_one(
            &make_row(80, chrono::TimeDelta::hours(72)),
            &transient,
            &Ok("none"),
        );
        assert!(matches!(
            expired.outcome,
            crate::infrastructure::postgres::Outcome::Failed(_)
        ));
        assert_eq!(expired.ting, "failed");
        Ok(())
    }

    #[test]
    fn retry_delay_is_deterministic_and_capped() {
        let execution_id = uuid::Uuid::from_u128(42);
        let first = retry_delay(&policy(), execution_id, 1);
        assert_eq!(first, retry_delay(&policy(), execution_id, 1));
        assert!(first >= Duration::from_secs(30));
        assert!(retry_delay(&policy(), execution_id, 100) <= Duration::from_secs(3_600));
    }

    #[test]
    fn retries_grow_before_the_cap() {
        let execution_id = uuid::Uuid::from_u128(7);
        assert!(retry_delay(&policy(), execution_id, 2) > retry_delay(&policy(), execution_id, 1));
    }
}
