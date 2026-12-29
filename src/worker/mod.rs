//! Durable scheduler, delivery, and retention worker loops.
//!
//! Any number of workers may run at the same time: due reminders, deliveries, account refreshes
//! and bug reports are claimed row by row, and the clean-up sweeps lock what they remove. Time
//! comes from the database, so workers whose clocks differ still agree.

use std::{
    future::IntoFuture as _,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Context as _;
use silicon_accounts_client::{EventFeed, Received};
use sqlx::postgres::PgListener;
use tokio::{
    sync::Notify,
    task::JoinSet,
    time::{Instant, MissedTickBehavior},
};
use uuid::Uuid;

use crate::{
    config::{RuntimeEnvironment, Settings},
    infrastructure::{
        accounts::AccountsGateway,
        crypto::SecretCipherKeyring,
        identity::IdentityStore,
        limits::SharedLimits,
        postgres::{self, Claim, PostgresRepository, Room},
        webhook::WebhookClient,
    },
    metrics::Metrics,
    shutdown::Stopping,
};

const WAKE_CHANNEL: &str = "remind_due";
const SAFETY_SLEEP: Duration = Duration::from_secs(60);
const ERROR_WAIT: Duration = Duration::from_secs(1);
const EVENT_RECEIVER_NAME: &str = "remind-worker";
const EVENT_STREAM_RETRY_WAIT: Duration = Duration::from_secs(30);

pub mod delivery;
mod health;
pub mod retention;
pub mod scheduler;

struct WorkerRuntime {
    identity: IdentityStore,
    tests: Option<crate::infrastructure::testing::TestEnvironments>,
    repository: PostgresRepository,
    encryption: SecretCipherKeyring,
    delivery: delivery::DeliveryProcessor,
    worker_id: String,
    batch_size: u32,
    retention_batch_size: u32,
    poll_interval: Duration,
    retention_interval: Duration,
    metrics: Metrics,
    left_out: scheduler::LeftOut,
    stream_connected: Arc<AtomicBool>,
    stopping: Stopping,
}

/// Publishes the bundled reminder type using a short-lived, type-management proof.
///
/// # Errors
/// Returns an error if Ting is unconfigured or refuses the registration.
pub async fn register_ting(settings: &Settings) -> anyhow::Result<()> {
    // Counts nothing: registering asks for one proof and looks nobody up.
    let limits = SharedLimits::new(postgres::connect_lazy(&settings.database)?);
    let gateway = AccountsGateway::new(&settings.accounts, limits)?;
    crate::infrastructure::ting::Ting::configured(settings, gateway)?
        .ok_or_else(|| {
            anyhow::anyhow!("Set SILICON_TING_BACKEND_URL to register the reminder type")
        })?
        .register_type()
        .await
}

/// Runs durable scheduling, webhook delivery, and retention until shutdown.
///
/// # Errors
///
/// Returns startup/configuration errors. Transient loop failures are observed,
/// logged, and retried rather than terminating the process.
pub async fn run(settings: Settings) -> anyhow::Result<()> {
    crate::logging::install_tls_provider();
    let pool = postgres::connect(&settings.database).await?;
    let repository = PostgresRepository::new(pool.clone());
    let encryption = SecretCipherKeyring::from_base64url(
        settings.encryption.current_version,
        &settings.encryption.keys,
    )?;
    let webhook_client = WebhookClient::new(
        settings.webhook.connect_timeout,
        settings.webhook.request_timeout,
        settings.webhook.max_response_bytes,
    )?
    .public_destinations_only(
        settings.environment == crate::config::RuntimeEnvironment::Production,
    );
    let worker_id = format!("remind-worker-{}", Uuid::now_v7());
    let batch_size = u32::try_from(settings.worker.batch_size.get())?;
    let delivery_concurrency = u32::try_from(settings.worker.max_delivery_concurrency.get())?;
    let retention_batch_size = u32::try_from(settings.retention.batch_size.get())?;
    let metrics = Metrics::new();
    let stopping = Stopping::on_signal();
    let identity = IdentityStore::new(
        pool.clone(),
        AccountsGateway::new(&settings.accounts, SharedLimits::new(pool.clone()))?,
        settings.accounts.lookup_ttl,
    );
    let ting =
        crate::infrastructure::ting::Ting::configured(&settings, identity.gateway().clone())?;
    let delivery = delivery::DeliveryProcessor::new(
        repository.clone(),
        identity.clone(),
        webhook_client,
        encryption.clone(),
        delivery::DeliveryProcessorConfig {
            production: settings.environment == RuntimeEnvironment::Production,
            worker_id: worker_id.clone(),
            lease_duration: settings.worker.lease_duration,
            max_concurrency: delivery_concurrency,
            retry: settings.retry.clone(),
        },
        metrics.clone(),
    )
    .with_ting(ting)
    .with_stopping(stopping.clone())
    .with_test_destinations(settings.test_webhook_urls.clone());
    let operational_listener =
        tokio::net::TcpListener::bind(settings.worker.operational_bind_addr).await?;
    let tests = match &settings.testing_database {
        Some(database) => Some(crate::infrastructure::testing::TestEnvironments::connect(
            database,
            encryption.clone(),
        )?),
        None => None,
    };
    let runtime = WorkerRuntime {
        identity,
        tests,
        repository,
        encryption,
        delivery,
        worker_id,
        batch_size,
        retention_batch_size,
        poll_interval: settings.worker.poll_interval,
        retention_interval: settings.retention.sweep_interval,
        metrics,
        left_out: scheduler::LeftOut::default(),
        stream_connected: Arc::new(AtomicBool::new(false)),
        stopping,
    };
    Box::pin(serve_worker(
        &runtime,
        operational_listener,
        settings.worker.operational_bind_addr,
        settings.postmark_server_token.clone(),
        settings.report_recipients.join(","),
        settings.server.shutdown_timeout,
    ))
    .await
}

fn operational_router(runtime: &WorkerRuntime) -> axum::Router {
    health::router(
        runtime.repository.pool().clone(),
        runtime.metrics.clone(),
        runtime.tests.clone(),
        runtime.stopping.clone(),
    )
}

/// Runs every kind of work side by side, so that a slow one never holds up the others, until
/// the process is told to stop. Then nothing new starts, running deliveries finish, and what
/// they did not send goes back to the queue.
async fn serve_worker(
    runtime: &WorkerRuntime,
    operational_listener: tokio::net::TcpListener,
    operational_bind_addr: std::net::SocketAddr,
    postmark_server_token: Option<secrecy::SecretString>,
    report_recipients: String,
    shutdown_timeout: Duration,
) -> anyhow::Result<()> {
    let (finished, is_finished) = tokio::sync::oneshot::channel::<()>();
    let mut operational_server = tokio::spawn(
        axum::serve(operational_listener, operational_router(runtime))
            .with_graceful_shutdown(async {
                let _ = is_finished.await;
            })
            .into_future(),
    );
    tracing::info!(
        worker.id = %runtime.worker_id,
        operational.address = %operational_bind_addr,
        delivery.max_concurrency = runtime.delivery.max_concurrency(),
        "Silicon Remind worker started"
    );

    let reports = async {
        match postmark_server_token {
            Some(token) => {
                let pool = runtime.repository.pool().clone();
                let stopping = &runtime.stopping;
                crate::infrastructure::reports::run(pool, token, &report_recipients, stopping).await
            }
            None => Ok(()),
        }
    };
    let work = async {
        let ((), (), (), (), (), reported) = tokio::join!(
            deliver_reminders(runtime),
            deliver_test_reminders(runtime),
            receive_account_events(runtime),
            refresh_accounts(runtime),
            sweep_expired(runtime),
            reports,
        );
        reported
    };
    let deadline = async {
        runtime.stopping.wait().await;
        tokio::time::sleep(shutdown_timeout).await;
    };
    let outcome = tokio::select! {
        result = work => result,
        () = deadline => Err(anyhow::anyhow!("worker shutdown deadline exceeded")),
        result = &mut operational_server => Err(match result {
            Ok(Ok(())) => anyhow::anyhow!("worker operational HTTP server stopped unexpectedly"),
            Ok(Err(error)) => {
                anyhow::Error::new(error).context("worker operational HTTP server failed")
            }
            Err(error) => anyhow::Error::new(error).context("worker operational HTTP task failed"),
        }),
    };
    // A failed part ends the process: nothing may be claimed any more.
    runtime.stopping.stop();
    outcome?;

    let closing = async {
        let _ = finished.send(());
        operational_server
            .await
            .context("worker operational HTTP task failed")?
            .context("worker operational HTTP server failed")?;
        runtime.repository.pool().close().await;
        Ok(())
    };
    tokio::time::timeout(Duration::from_secs(3), closing)
        .await
        .map_err(|_| anyhow::anyhow!("worker HTTP and database shutdown deadline exceeded"))?
}

/// Resolves at the next tick, or with `false` once the process is stopping.
async fn next_round(interval: &mut tokio::time::Interval, stopping: &Stopping) -> bool {
    tokio::select! {
        biased;
        () = stopping.wait() => false,
        _ = interval.tick() => true,
    }
}

/// An interval that skips the rounds it was too slow for.
fn every(period: Duration, first: Instant) -> tokio::time::Interval {
    let mut interval = tokio::time::interval_at(first, period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    interval
}

/// Coalesced database wake signals from `LISTEN remind_due`.
#[derive(Default)]
struct WakeChannel {
    state: Mutex<WakeState>,
    connected: AtomicBool,
    notify: Notify,
}

#[derive(Clone, Copy, Default)]
struct WakeState {
    earliest_epoch: Option<f64>,
    check_now: bool,
}

impl WakeChannel {
    fn set_connected(&self, connected: bool) {
        self.connected.store(connected, Ordering::Relaxed);
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    fn note_epoch(&self, epoch: Option<f64>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match epoch {
            Some(epoch) if epoch.is_finite() => {
                state.earliest_epoch = Some(match state.earliest_epoch {
                    Some(current) => current.min(epoch),
                    None => epoch,
                });
            }
            _ => state.check_now = true,
        }
        drop(state);
        self.notify.notify_one();
    }

    fn trigger_check_now(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.check_now = true;
        drop(state);
        self.notify.notify_one();
    }

    fn take(&self) -> WakeState {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *state)
    }
}

/// Dedicated cancel-safe task that holds `LISTEN remind_due` and reconnects on any break.
async fn watch_notifications(pool: sqlx::PgPool, stopping: Stopping, wake: Arc<WakeChannel>) {
    while !stopping.is_stopping() {
        let listener = match PgListener::connect_with(&pool).await {
            Ok(mut listener) => match listener.listen(WAKE_CHANNEL).await {
                Ok(()) => listener,
                Err(error) => {
                    tracing::warn!(%error, "could not listen for database wake notifications");
                    wake.set_connected(false);
                    sleep_or_stop(ERROR_WAIT, &stopping).await;
                    continue;
                }
            },
            Err(error) => {
                tracing::warn!(%error, "could not open database wake listener");
                wake.set_connected(false);
                sleep_or_stop(ERROR_WAIT, &stopping).await;
                continue;
            }
        };
        wake.set_connected(true);
        wake.trigger_check_now();
        run_listener(listener, &stopping, &wake).await;
        wake.set_connected(false);
        if !stopping.is_stopping() {
            sleep_or_stop(ERROR_WAIT, &stopping).await;
        }
    }
}

async fn run_listener(mut listener: PgListener, stopping: &Stopping, wake: &WakeChannel) {
    loop {
        tokio::select! {
            biased;
            () = stopping.wait() => return,
            received = listener.try_recv() => match received {
                Ok(Some(notification)) => {
                    wake.note_epoch(notification.payload().parse::<f64>().ok());
                }
                Ok(None) => {
                    // PgListener reconnected after a drop; re-check for anything missed.
                    wake.trigger_check_now();
                }
                Err(error) => {
                    tracing::warn!(%error, "database wake listener stopped; reconnecting");
                    return;
                }
            }
        }
    }
}

async fn sleep_or_stop(duration: Duration, stopping: &Stopping) {
    tokio::select! {
        biased;
        () = stopping.wait() => {}
        () = tokio::time::sleep(duration) => {}
    }
}

#[derive(Clone, Copy)]
enum WakeReason {
    Schedule,
    Delivery,
    Both,
    Safety,
}

/// Reminders of real accounts. Sleeps until the next due schedule or delivery, wakes immediately
/// on `NOTIFY remind_due` or whenever a running delivery frees a slot, and drains in-flight
/// deliveries before stopping.
#[allow(
    clippy::too_many_lines,
    reason = "The scheduler/delivery sleep-and-refill state machine lives in one place"
)]
async fn deliver_reminders(runtime: &WorkerRuntime) {
    let wake = Arc::new(WakeChannel::default());
    let watcher = tokio::spawn(watch_notifications(
        runtime.repository.pool().clone(),
        runtime.stopping.clone(),
        Arc::clone(&wake),
    ));

    let webhook_capacity = runtime.delivery.max_concurrency();
    let each_owner = runtime.delivery.each_owner();
    let mut tasks: JoinSet<delivery::Finished> = JoinSet::new();
    let mut quick_running: u32 = 0;
    let mut busy_owners: Vec<Uuid> = Vec::new();
    let mut try_schedules = false;
    let mut try_deliveries = false;

    while !runtime.stopping.is_stopping() {
        let mut db_error = false;
        while !runtime.stopping.is_stopping() && (try_schedules || try_deliveries) {
            drain_finished(
                &mut tasks,
                &mut quick_running,
                &mut busy_owners,
                &runtime.metrics,
            );
            let mut did_work = false;
            if try_schedules {
                match materialize_once(runtime).await {
                    Ok((inserted, locked)) => {
                        if locked > 0 {
                            did_work = true;
                        }
                        if inserted > 0 {
                            try_deliveries = true;
                        }
                        if locked < runtime.batch_size {
                            try_schedules = false;
                        }
                    }
                    Err(error) => {
                        runtime.metrics.worker_errors.inc();
                        tracing::error!(error = %error, "schedule materialization failed");
                        db_error = true;
                        break;
                    }
                }
            }
            if try_deliveries {
                let room = current_room(quick_running, &busy_owners, webhook_capacity, each_owner);
                if room.quick > 0 || room.webhooks > 0 {
                    match runtime.delivery.claim(&room).await {
                        Ok(claims) if !claims.is_empty() => {
                            did_work = true;
                            spawn_claims(
                                &runtime.delivery,
                                claims,
                                &mut tasks,
                                &mut quick_running,
                                &mut busy_owners,
                            );
                        }
                        Ok(_) => try_deliveries = false,
                        Err(error) => {
                            runtime.metrics.worker_errors.inc();
                            tracing::error!(error = %error, "claiming deliveries failed");
                            db_error = true;
                            break;
                        }
                    }
                } else {
                    try_deliveries = false;
                }
            }
            if !did_work {
                break;
            }
        }
        if runtime.stopping.is_stopping() {
            break;
        }
        drain_finished(
            &mut tasks,
            &mut quick_running,
            &mut busy_owners,
            &runtime.metrics,
        );

        if db_error {
            wait_after_error(
                &mut tasks,
                &mut quick_running,
                &mut busy_owners,
                &runtime.metrics,
                &runtime.stopping,
            )
            .await;
            try_schedules = true;
            try_deliveries = true;
            continue;
        }

        // Clear notifications seen before `next_due` so only newer ones wake us.
        let _ = wake.take();
        let room = current_room(quick_running, &busy_owners, webhook_capacity, each_owner);
        let next = match runtime
            .repository
            .next_due(&runtime.left_out.now(), &room)
            .await
        {
            Ok(next) => next,
            Err(error) => {
                runtime.metrics.worker_errors.inc();
                tracing::error!(error = %error, "checking next due reminder failed");
                wait_after_error(
                    &mut tasks,
                    &mut quick_running,
                    &mut busy_owners,
                    &runtime.metrics,
                    &runtime.stopping,
                )
                .await;
                try_schedules = true;
                try_deliveries = true;
                continue;
            }
        };

        let schedule_now = next.schedule == Some(Duration::ZERO);
        let delivery_now = next.delivery == Some(Duration::ZERO);
        if schedule_now || delivery_now {
            try_schedules = schedule_now;
            try_deliveries = delivery_now;
            continue;
        }

        let max_wait = if wake.is_connected() {
            SAFETY_SLEEP
        } else {
            ERROR_WAIT
        };
        let (wait, mut wake_reason) = choose_wait(next.schedule, next.delivery, max_wait);
        let anchor = Instant::now();
        let mut deadline = anchor + wait;
        let mut wake_db_epoch = next.now_epoch + wait.as_secs_f64();

        loop {
            let signal = wake.take();
            if signal.check_now {
                try_schedules = true;
                try_deliveries = true;
                break;
            }
            if let Some(due_epoch) = signal.earliest_epoch {
                let now_est = next.now_epoch + anchor.elapsed().as_secs_f64();
                if due_epoch <= now_est {
                    try_schedules = true;
                    try_deliveries = true;
                    break;
                }
                if due_epoch < wake_db_epoch {
                    let remaining =
                        Duration::try_from_secs_f64(due_epoch - now_est).unwrap_or(Duration::ZERO);
                    deadline = Instant::now() + remaining;
                    wake_db_epoch = due_epoch;
                    wake_reason = WakeReason::Both;
                }
            }

            let sleep = tokio::time::sleep_until(deadline);
            tokio::pin!(sleep);
            tokio::select! {
                biased;
                () = runtime.stopping.wait() => break,
                Some(done) = tasks.join_next(), if !tasks.is_empty() => {
                    reap_done(done, &mut quick_running, &mut busy_owners, &runtime.metrics);
                    drain_finished(&mut tasks, &mut quick_running, &mut busy_owners, &runtime.metrics);
                    try_deliveries = true;
                    break;
                }
                () = &mut sleep => {
                    match wake_reason {
                        WakeReason::Schedule => try_schedules = true,
                        WakeReason::Delivery => try_deliveries = true,
                        WakeReason::Both | WakeReason::Safety => {
                            try_schedules = true;
                            try_deliveries = true;
                        }
                    }
                    break;
                }
                () = wake.notify.notified() => {}
            }
        }
    }

    // Drain every in-flight delivery so sends finish and unsent work is released back cleanly.
    while let Some(done) = tasks.join_next().await {
        reap_done(done, &mut quick_running, &mut busy_owners, &runtime.metrics);
    }
    let _ = watcher.await;
}

fn current_room(
    quick_running: u32,
    busy_owners: &[Uuid],
    webhook_capacity: u32,
    each_owner: u32,
) -> Room {
    let quick = delivery::QUICK_CAPACITY
        .saturating_sub(quick_running)
        .min(delivery::QUICK_CLAIM_MAX);
    let webhooks_running = u32::try_from(busy_owners.len()).unwrap_or(u32::MAX);
    let webhooks = webhook_capacity.saturating_sub(webhooks_running);
    Room {
        quick,
        webhooks,
        each_owner,
        busy: busy_owners.to_vec(),
    }
}

fn choose_wait(
    schedule: Option<Duration>,
    delivery: Option<Duration>,
    max_wait: Duration,
) -> (Duration, WakeReason) {
    match (schedule, delivery) {
        (Some(s), Some(d)) if s < max_wait && d < max_wait => match s.cmp(&d) {
            std::cmp::Ordering::Less => (s, WakeReason::Schedule),
            std::cmp::Ordering::Greater => (d, WakeReason::Delivery),
            std::cmp::Ordering::Equal => (s, WakeReason::Both),
        },
        (Some(s), _) if s < max_wait => (s, WakeReason::Schedule),
        (_, Some(d)) if d < max_wait => (d, WakeReason::Delivery),
        _ => (max_wait, WakeReason::Safety),
    }
}

async fn materialize_once(runtime: &WorkerRuntime) -> anyhow::Result<(u64, u32)> {
    let now = runtime.repository.now().await?;
    let (inserted, locked) = scheduler::materialize_batch(
        &runtime.repository,
        now,
        runtime.batch_size,
        &runtime.metrics,
        &runtime.left_out,
    )
    .await?;
    if inserted > 0 {
        tracing::debug!(count = inserted, "materialized due reminder executions");
    }
    Ok((inserted, locked))
}

fn spawn_claims(
    delivery: &delivery::DeliveryProcessor,
    claims: Vec<Claim>,
    tasks: &mut JoinSet<delivery::Finished>,
    quick_running: &mut u32,
    busy_owners: &mut Vec<Uuid>,
) {
    let mut quick = Vec::new();
    for claim in claims {
        if claim.webhooks {
            let owner_key = claim.owner_key;
            busy_owners.push(owner_key);
            let processor = delivery.clone();
            tasks.spawn(async move {
                let error = processor.deliver_with_webhooks(claim).await.err();
                delivery::Finished::Webhook { owner_key, error }
            });
        } else {
            quick.push(claim);
        }
    }
    if !quick.is_empty() {
        let count = u32::try_from(quick.len()).unwrap_or(u32::MAX);
        *quick_running = quick_running.saturating_add(count);
        let processor = delivery.clone();
        tasks.spawn(async move {
            let error = processor.deliver_quick_batch(quick).await.err();
            delivery::Finished::Quick { count, error }
        });
    }
}

fn drain_finished(
    tasks: &mut JoinSet<delivery::Finished>,
    quick_running: &mut u32,
    busy_owners: &mut Vec<Uuid>,
    metrics: &Metrics,
) {
    while let Some(done) = tasks.try_join_next() {
        reap_done(done, quick_running, busy_owners, metrics);
    }
}

fn reap_done(
    done: Result<delivery::Finished, tokio::task::JoinError>,
    quick_running: &mut u32,
    busy_owners: &mut Vec<Uuid>,
    metrics: &Metrics,
) {
    match done {
        Ok(delivery::Finished::Quick { count, error }) => {
            *quick_running = quick_running.saturating_sub(count);
            if let Some(error) = error {
                metrics.worker_errors.inc();
                tracing::error!(error = %error, "Ting delivery batch failed");
            }
        }
        Ok(delivery::Finished::Webhook { owner_key, error }) => {
            if let Some(index) = busy_owners.iter().position(|id| *id == owner_key) {
                busy_owners.swap_remove(index);
            }
            if let Some(error) = error {
                metrics.worker_errors.inc();
                tracing::error!(error = %error, "webhook delivery task failed");
            }
        }
        Err(error) => {
            metrics.worker_errors.inc();
            tracing::error!(error = %error, "delivery worker task panicked");
        }
    }
}

async fn wait_after_error(
    tasks: &mut JoinSet<delivery::Finished>,
    quick_running: &mut u32,
    busy_owners: &mut Vec<Uuid>,
    metrics: &Metrics,
    stopping: &Stopping,
) {
    let sleep = tokio::time::sleep(ERROR_WAIT);
    tokio::pin!(sleep);
    tokio::select! {
        biased;
        () = stopping.wait() => {}
        Some(done) = tasks.join_next(), if !tasks.is_empty() => {
            reap_done(done, quick_running, busy_owners, metrics);
        }
        () = &mut sleep => {}
    }
}

/// Reminders of test environments, apart from the real ones.
async fn deliver_test_reminders(runtime: &WorkerRuntime) {
    let Some(tests) = &runtime.tests else { return };
    let mut cursor = None;
    let mut interval = every(runtime.poll_interval, Instant::now());
    while next_round(&mut interval, &runtime.stopping).await {
        if let Err(error) = run_test_cycles(runtime, tests, &mut cursor).await {
            runtime.metrics.worker_errors.inc();
            tracing::error!(error = %error, "test environment work cycle failed");
        }
    }
}

/// Receives Silicon Accounts account-lifecycle events over the durable SSE stream.
///
/// Copies that share the same database share one receiver name (`remind-worker`) so events that
/// occurred while no worker was connected are replayed on reconnect. On `Reset`, every non-deleted
/// account is marked stale and re-read from Silicon Accounts.
async fn receive_account_events(runtime: &WorkerRuntime) {
    while !runtime.stopping.is_stopping() {
        if let Err(error) = crate::infrastructure::account_events::ensure_stream_subscription(
            runtime.identity.gateway(),
        )
        .await
        {
            runtime.stream_connected.store(false, Ordering::Relaxed);
            tracing::warn!(%error, "account event stream subscription not ready; retrying");
            sleep_or_stop(EVENT_STREAM_RETRY_WAIT, &runtime.stopping).await;
            continue;
        }
        let receiver = runtime
            .identity
            .gateway()
            .event_receiver(EventFeed::AccountEvents, EVENT_RECEIVER_NAME);
        runtime.stream_connected.store(true, Ordering::Relaxed);
        let refused = tokio::select! {
            biased;
            () = runtime.stopping.wait() => {
                runtime.stream_connected.store(false, Ordering::Relaxed);
                return;
            }
            refused = receiver.run(|received| handle_account_event(runtime, received)) => refused,
        };
        runtime.stream_connected.store(false, Ordering::Relaxed);
        tracing::warn!(
            code = %refused.code(),
            error = %refused,
            "Silicon Accounts refused the account event stream; retrying"
        );
        sleep_or_stop(EVENT_STREAM_RETRY_WAIT, &runtime.stopping).await;
    }
}

async fn handle_account_event(
    runtime: &WorkerRuntime,
    received: Received,
) -> Result<(), crate::error::AppError> {
    match received {
        Received::Event(event) => {
            crate::infrastructure::account_events::apply_stream_event(
                &runtime.identity,
                runtime.tests.as_ref(),
                &event,
            )
            .await?;
            Ok(())
        }
        Received::Reset => {
            tracing::info!("Silicon Accounts event stream reset; refreshing cached accounts");
            runtime.identity.mark_all_stale().await?;
            while !runtime.stopping.is_stopping() {
                let count = runtime
                    .identity
                    .refresh_due_accounts_filtered(100, false)
                    .await?;
                if count == 0 {
                    break;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Asks Silicon Accounts again about accounts that do not receive membership events (or all
/// accounts while the event stream is disconnected). Stopping may cut this off: what was not
/// refreshed is found again.
async fn refresh_accounts(runtime: &WorkerRuntime) {
    let mut interval = every(Duration::from_secs(60), Instant::now());
    while next_round(&mut interval, &runtime.stopping).await {
        tokio::select! {
            () = runtime.stopping.wait() => return,
            () = refresh_accounts_once(runtime) => {}
        }
    }
}

async fn refresh_accounts_once(runtime: &WorkerRuntime) {
    let only_non_members = runtime.stream_connected.load(Ordering::Relaxed);
    if let Err(error) = runtime
        .identity
        .refresh_due_accounts_filtered(100, only_non_members)
        .await
    {
        tracing::warn!(%error, "account refresh sweep failed");
    }
    let Some(tests) = &runtime.tests else { return };
    match sqlx::query_scalar::<_, String>("SELECT uuid FROM accounts WHERE status = 'deleted'")
        .fetch_all(runtime.repository.pool())
        .await
    {
        Ok(deleted) => {
            for uuid in deleted {
                if let Err(error) = tests.retire_owned_by(&uuid).await {
                    tracing::warn!(%error, "deleted account environment cleanup will be retried");
                }
            }
        }
        Err(error) => tracing::warn!(%error, "deleted account sweep will be retried"),
    }
}

/// Removes what has expired. Every step is one transaction, so stopping may cut this off too.
async fn sweep_expired(runtime: &WorkerRuntime) {
    let mut interval = every(
        runtime.retention_interval,
        Instant::now() + runtime.retention_interval,
    );
    while next_round(&mut interval, &runtime.stopping).await {
        tokio::select! {
            () = runtime.stopping.wait() => return,
            () = sweep_expired_once(runtime) => {}
        }
    }
}

async fn sweep_expired_once(runtime: &WorkerRuntime) {
    sweep_test_environments(runtime).await;
    if let Ok(now) = runtime.repository.now().await {
        match runtime
            .repository
            .cleanup_revoked_resources(now, runtime.batch_size)
            .await
        {
            Ok(result) if result != postgres::RevokedResourceCleanup::default() => {
                tracing::info!(
                    schedules_deleted = result.schedules_deleted,
                    executions_failed = result.executions_failed,
                    destinations_disabled = result.destinations_disabled,
                    "cleaned resources revoked before the move to Silicon Accounts"
                );
            }
            Ok(_) => {}
            Err(error) => {
                runtime.metrics.worker_errors.inc();
                tracing::error!(error = %error, "revoked-resource cleanup failed");
            }
        }
    }
    if let Err(error) = crate::infrastructure::limits::sweep(runtime.repository.pool()).await {
        tracing::error!(error = %error, "request count sweep failed");
    }
    let swept = async {
        retention::sweep(
            &runtime.repository,
            &runtime.encryption,
            runtime.repository.now().await?,
            runtime.retention_batch_size,
        )
        .await
    };
    match swept.await {
        Ok(result) if result != retention::RetentionResult::default() => {
            tracing::info!(
                schedules = result.schedules,
                deleted_reminders_logged = result.deleted_reminders_logged,
                deleted_reminders_trimmed = result.deleted_reminders_trimmed,
                idempotency_records = result.idempotency_records,
                hook_destinations = result.hook_destinations,
                destinations_rewrapped = result.destinations_rewrapped,
                "retention sweep processed expired records"
            );
        }
        Ok(_) => {}
        Err(error) => {
            runtime.metrics.worker_errors.inc();
            tracing::error!(error = %error, "retention sweep failed");
        }
    }
}

async fn run_work_cycle(
    repository: &PostgresRepository,
    delivery: &delivery::DeliveryProcessor,
    batch_size: u32,
    metrics: &Metrics,
    left_out: &scheduler::LeftOut,
) {
    let now = match repository.now().await {
        Ok(now) => now,
        Err(error) => {
            metrics.worker_errors.inc();
            tracing::error!(error = %error, "the database did not answer; the work cycle is tried again");
            return;
        }
    };

    match scheduler::materialize_due(repository, now, batch_size, metrics, left_out).await {
        Ok(count) if count > 0 => {
            tracing::debug!(count, "materialized due reminder executions");
        }
        Ok(_) => {}
        Err(error) => {
            metrics.worker_errors.inc();
            tracing::error!(error = %error, "schedule materialization failed");
        }
    }

    match delivery.run_once().await {
        Ok(count) if count > 0 => tracing::debug!(count, "processed webhook delivery batch"),
        Ok(_) => {}
        Err(error) => {
            metrics.worker_errors.inc();
            tracing::error!(error = %error, "webhook delivery batch had failures");
        }
    }
}

async fn run_test_cycles(
    runtime: &WorkerRuntime,
    tests: &crate::infrastructure::testing::TestEnvironments,
    cursor: &mut Option<Uuid>,
) -> Result<(), crate::error::AppError> {
    let ids = tests.active_ids(*cursor).await?;
    if ids.is_empty() {
        *cursor = None;
        return Ok(());
    }
    // Rotate through bounded pages, keeping production work between pages.
    for id in ids.into_iter().take(8) {
        if runtime.stopping.is_stopping() {
            return Ok(());
        }
        *cursor = Some(id);
        if let Some(lease) = tests
            .enter_worker_if_pending(id, None, runtime.encryption.current_version())
            .await?
        {
            let repository = PostgresRepository::new(lease.pool.clone());
            let delivery = runtime.delivery.with_repository(repository.clone());
            run_work_cycle(
                &repository,
                &delivery,
                runtime.batch_size,
                &runtime.metrics,
                &runtime.left_out,
            )
            .await;
            retention::sweep(
                &repository,
                &runtime.encryption,
                repository.now().await?,
                runtime.retention_batch_size,
            )
            .await
            .map_err(|e| crate::error::AppError::internal("test_retention", e))?;
            lease.finish(false).await?;
        }
    }
    Ok(())
}

async fn sweep_test_environments(runtime: &WorkerRuntime) {
    if let Some(tests) = &runtime.tests
        && let Err(error) = tests.sweep().await
    {
        runtime.metrics.worker_errors.inc();
        tracing::error!(error = %error, "test environment lifecycle sweep failed");
    }
}
