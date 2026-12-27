//! Durable scheduler, delivery, and retention worker loops.
//!
//! Any number of workers may run at the same time: due reminders, deliveries, account refreshes
//! and bug reports are claimed row by row, and the clean-up sweeps lock what they remove. Time
//! comes from the database, so workers whose clocks differ still agree.

use std::{future::IntoFuture as _, time::Duration};

use anyhow::Context as _;
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;

use crate::{
    config::{RuntimeEnvironment, Settings},
    infrastructure::{
        accounts::AccountsGateway,
        crypto::SecretCipherKeyring,
        identity::IdentityStore,
        limits::SharedLimits,
        postgres::{self, PostgresRepository},
        webhook::WebhookClient,
    },
    metrics::Metrics,
    shutdown::Stopping,
};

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
        let ((), (), (), (), reported) = tokio::join!(
            deliver_reminders(runtime),
            deliver_test_reminders(runtime),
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

/// Reminders of real accounts. A running round always finishes: a send is never cut off.
async fn deliver_reminders(runtime: &WorkerRuntime) {
    let mut interval = every(runtime.poll_interval, Instant::now());
    while next_round(&mut interval, &runtime.stopping).await {
        run_work_cycle(
            &runtime.repository,
            &runtime.delivery,
            &runtime.worker_id,
            runtime.batch_size,
            &runtime.metrics,
            &runtime.left_out,
        )
        .await;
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

/// Asks Silicon Accounts again about accounts nobody asked about for a while. Stopping may cut
/// this off: what was not refreshed is found again.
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
    if let Err(error) = runtime.identity.refresh_due_accounts(100).await {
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
    if let Err(error) = crate::api::contracts::sweep(runtime.repository.pool()).await {
        tracing::error!(error = %error, "contract lifecycle sweep failed");
    }
    if let Err(error) = crate::infrastructure::limits::sweep(runtime.repository.pool()).await {
        tracing::error!(error = %error, "request count sweep failed");
    }
    let swept = async {
        retention::sweep(
            &runtime.repository,
            &runtime.encryption,
            &runtime.worker_id,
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
    worker_id: &str,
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
    match repository
        .cleanup_revoked_resources(now, batch_size, worker_id)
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
            metrics.worker_errors.inc();
            tracing::error!(error = %error, "revoked-resource cleanup failed");
        }
    }

    match scheduler::materialize_due(repository, worker_id, now, batch_size, metrics, left_out)
        .await
    {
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
                &runtime.worker_id,
                runtime.batch_size,
                &runtime.metrics,
                &runtime.left_out,
            )
            .await;
            retention::sweep(
                &repository,
                &runtime.encryption,
                &runtime.worker_id,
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
