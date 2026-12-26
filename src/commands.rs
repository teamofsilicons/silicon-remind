//! What the programs in `src/bin` do, so that `remind-server` and the programs the live server
//! starts today (`remind-api`, `remind-migrate`) stay one and the same.

use std::{net::Ipv4Addr, time::Duration};

use crate::{
    api,
    config::{self, MigrationSettings, Settings},
    infrastructure::{postgres, testing::TestEnvironments},
    logging,
};

/// How long a stopping pod still takes new requests.
const DRAIN: Duration = Duration::from_secs(3);

/// Loads the settings of the API or the worker and starts logging.
///
/// # Errors
///
/// Returns a missing or malformed setting.
pub fn start() -> anyhow::Result<Settings> {
    let _ = dotenvy::dotenv();
    let settings = Settings::from_env()?;
    logging::init(&settings)?;
    for name in config::retired_variables_present() {
        tracing::warn!(
            variable = name,
            "ignoring a retired variable; Remind signs in with Silicon Accounts now"
        );
    }
    Ok(settings)
}

/// Serves the HTTP API as today's server starts it, behind its own web server on the same machine.
///
/// # Errors
///
/// Returns settings, startup, server or shutdown-deadline errors.
pub async fn serve() -> anyhow::Result<()> {
    api::serve(start()?, Duration::ZERO).await
}

/// Serves the HTTP API in a pod: on every network interface unless `REMIND_BIND_ADDR` says
/// otherwise, and with a few seconds after `SIGTERM` in which new requests are still answered,
/// until all traffic goes to the other copies.
///
/// # Errors
///
/// Returns settings, startup, server or shutdown-deadline errors.
pub async fn serve_in_pod() -> anyhow::Result<()> {
    let mut settings = start()?;
    if std::env::var_os("REMIND_BIND_ADDR").is_none() {
        settings.server.bind_addr = (Ipv4Addr::UNSPECIFIED, 8080).into();
    }
    api::serve(settings, DRAIN).await
}

/// Loads the settings of the migrator and logs to standard error: standard output carries a
/// command's result.
///
/// # Errors
///
/// Returns a missing or malformed setting.
pub fn start_migration() -> anyhow::Result<MigrationSettings> {
    let _ = dotenvy::dotenv();
    let settings = MigrationSettings::from_env()?;
    logging::init_command(settings.environment, &settings.log_filter)?;
    Ok(settings)
}

/// Applies the embedded migrations to the production database and, when one is set, to the test
/// database and every test environment in it.
///
/// # Errors
///
/// Returns connection or migration errors.
pub async fn migrate(settings: &MigrationSettings) -> anyhow::Result<()> {
    let pool = postgres::connect(&settings.database).await?;
    postgres::migrate(&pool).await?;
    pool.close().await;
    if let Some(database) = &settings.testing_database {
        let pool = postgres::connect(database).await?;
        TestEnvironments::migrate(&pool).await?;
        pool.close().await;
    }
    tracing::info!("the database is up to date");
    Ok(())
}
