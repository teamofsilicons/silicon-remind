//! Durable scheduler, delivery, and retention worker loops.

use std::{future::IntoFuture as _, sync::Arc, time::Duration};

use anyhow::Context as _;
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;

use crate::{
    application::ports::{Clock, SystemClock},
    config::{RuntimeEnvironment, Settings},
    infrastructure::{
        accounts::AccountsGateway,
        crypto::SecretCipherKeyring,
        identity::IdentityStore,
        postgres::{self, PostgresRepository},
        webhook::WebhookClient,
    },
    metrics::Metrics,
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
    clock: Arc<dyn Clock>,
    metrics: Metrics,
}

/// Publishes the bundled reminder type using a short-lived, type-management proof.
///
/// # Errors
/// Returns an error if Ting is unconfigured or refuses the registration.
pub async fn register_ting(settings: &Settings) -> anyhow::Result<()> {
    let gateway = AccountsGateway::new(&settings.accounts)?;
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
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let metrics = Metrics::new();
    let identity = IdentityStore::new(
        pool.clone(),
        AccountsGateway::new(&settings.accounts)?,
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
        clock.clone(),
        metrics.clone(),
    )
    .with_ting(ting)
    .with_test_destinations(settings.test_webhook_urls.clone());
    let operational_listener =
        tokio::net::TcpListener::bind(settings.worker.operational_bind_addr).await?;
    let tests = match &settings.testing_database {
        Some(database) => Some(
            crate::infrastructure::testing::TestEnvironments::connect(database, encryption.clone())
                .await?,
        ),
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
        clock,
        metrics,
    };
    let reports = async {
        match settings.postmark_server_token.clone() {
            Some(token) => crate::infrastructure::reports::run(pool.clone(), token).await,
            None => std::future::pending::<anyhow::Result<()>>().await,
        }
    };
    let serving = serve_worker(
        &runtime,
        operational_listener,
        settings.worker.operational_bind_addr,
        settings.server.shutdown_timeout,
    );
    let run_result = tokio::select! {
        result = serving => result,
        result = reports => result,
    };
    let close_result = tokio::time::timeout(settings.server.shutdown_timeout, pool.close()).await;
    run_result?;
    if close_result.is_err() {
        anyhow::bail!("worker database shutdown deadline exceeded");
    }
    Ok(())
}

fn operational_router(runtime: &WorkerRuntime) -> axum::Router {
    health::router(
        runtime.repository.pool().clone(),
        runtime.metrics.clone(),
        runtime.tests.clone(),
    )
}

#[allow(
    clippy::too_many_lines,
    reason = "One select loop owns worker shutdown and independent timer lifecycles"
)]
async fn serve_worker(
    runtime: &WorkerRuntime,
    operational_listener: tokio::net::TcpListener,
    operational_bind_addr: std::net::SocketAddr,
    shutdown_timeout: Duration,
) -> anyhow::Result<()> {
    let mut work_interval = tokio::time::interval(runtime.poll_interval);
    work_interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut retention = tokio::time::interval_at(
        Instant::now() + runtime.retention_interval,
        runtime.retention_interval,
    );
    retention.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let shutdown = crate::shutdown::signal();
    tokio::pin!(shutdown);

    let operational_app = operational_router(runtime);
    let (operational_shutdown_sender, operational_shutdown_receiver) =
        tokio::sync::oneshot::channel::<()>();
    let mut operational_server = tokio::spawn(
        axum::serve(operational_listener, operational_app)
            .with_graceful_shutdown(async {
                let _ = operational_shutdown_receiver.await;
            })
            .into_future(),
    );

    tracing::info!(
        worker.id = %runtime.worker_id,
        operational.address = %operational_bind_addr,
        delivery.max_concurrency = runtime.delivery.max_concurrency(),
        "Silicon Remind worker started"
    );
    let mut operational_failure = None;
    let mut test_cursor = None;
    let mut sweep = sweep_interval();
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            result = &mut operational_server => {
                operational_failure = Some(match result {
                    Ok(Ok(())) => anyhow::anyhow!(
                        "worker operational HTTP server stopped unexpectedly"
                    ),
                    Ok(Err(error)) => anyhow::Error::new(error)
                        .context("worker operational HTTP server failed"),
                    Err(error) => anyhow::Error::new(error)
                        .context("worker operational HTTP task failed"),
                });
                break;
            }
            _ = sweep.tick() => {
                if let Err(error) = runtime.identity.refresh_due_accounts(100).await {
                    tracing::warn!(%error, "account refresh sweep failed");
                }
                if let Some(tests) = &runtime.tests {
                    match sqlx::query_scalar::<_, String>("SELECT uuid FROM accounts WHERE status = 'deleted'")
                        .fetch_all(runtime.repository.pool()).await {
                        Ok(deleted) => for uuid in deleted {
                            if let Err(error) = tests.retire_owned_by(&uuid).await {
                                tracing::warn!(%error, "deleted account environment cleanup will be retried");
                            }
                        },
                        Err(error) => tracing::warn!(%error, "deleted account sweep will be retried"),
                    }
                }
            }
            _ = work_interval.tick() => {
                run_work_cycle(
                    &runtime.repository,
                    &runtime.delivery,
                    &runtime.worker_id,
                    runtime.batch_size,
                    runtime.clock.as_ref(),
                    &runtime.metrics,
                ).await;
                work_test_environments(runtime, &mut test_cursor).await;
            }
            _ = retention.tick() => {
                sweep_test_environments(runtime).await;
                if let Err(error) = crate::api::contracts::sweep(runtime.repository.pool()).await { tracing::error!(error=%error,"contract lifecycle sweep failed"); }
                match retention::sweep(
                    &runtime.repository,
                    &runtime.encryption,
                    &runtime.worker_id,
                    runtime.clock.now(),
                    runtime.retention_batch_size,
                ).await {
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
        }
    }

    if operational_failure.is_none() {
        let _ = operational_shutdown_sender.send(());
        let server_result = tokio::time::timeout(shutdown_timeout, &mut operational_server)
            .await
            .map_err(|_| anyhow::anyhow!("worker HTTP graceful shutdown deadline exceeded"))?
            .map_err(|error| {
                anyhow::Error::new(error).context("worker operational HTTP task failed")
            })?;
        server_result.context("worker operational HTTP server failed")?;
    }
    match operational_failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

async fn run_work_cycle(
    repository: &PostgresRepository,
    delivery: &delivery::DeliveryProcessor,
    worker_id: &str,
    batch_size: u32,
    clock: &dyn Clock,
    metrics: &Metrics,
) {
    match repository
        .cleanup_revoked_resources(clock.now(), batch_size, worker_id)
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

    match scheduler::materialize_due(repository, worker_id, clock.now(), batch_size, metrics).await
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
        *cursor = Some(id);
        if let Some(lease) = tests
            .enter_worker_if_pending(
                id,
                runtime.clock.now(),
                runtime.encryption.current_version(),
            )
            .await?
        {
            let repository = PostgresRepository::new(lease.pool.clone());
            let delivery = runtime.delivery.with_repository(repository.clone());
            run_work_cycle(
                &repository,
                &delivery,
                &runtime.worker_id,
                runtime.batch_size,
                runtime.clock.as_ref(),
                &runtime.metrics,
            )
            .await;
            retention::sweep(
                &repository,
                &runtime.encryption,
                &runtime.worker_id,
                runtime.clock.now(),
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

async fn work_test_environments(runtime: &WorkerRuntime, test_cursor: &mut Option<Uuid>) {
    if let Some(tests) = &runtime.tests
        && let Err(error) = run_test_cycles(runtime, tests, test_cursor).await
    {
        runtime.metrics.worker_errors.inc();
        tracing::error!(error = %error, "test environment work cycle failed");
    }
}

fn sweep_interval() -> tokio::time::Interval {
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    interval
}
