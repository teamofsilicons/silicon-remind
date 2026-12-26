//! What the programs in `src/bin` do, so that `remind-server` and the programs the live server
//! starts today (`remind-api`, `remind-migrate`) stay one and the same.

use std::time::Duration;

use crate::{
    api,
    config::{self, MigrationSettings, Settings},
    infrastructure::{postgres, testing::TestEnvironments},
    logging,
};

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

/// Serves the HTTP API until the process is stopped. `drain` is how long new requests are still
/// answered after that, while traffic moves to another copy.
///
/// # Errors
///
/// Returns settings, startup, server or shutdown-deadline errors.
pub async fn serve(drain: Duration) -> anyhow::Result<()> {
    api::serve(start()?, drain).await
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
