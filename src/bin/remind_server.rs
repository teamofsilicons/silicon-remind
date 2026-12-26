//! Silicon Remind's server for pods: the HTTP API and the migration command in one program.

use std::time::Duration;

use clap::{Parser, Subcommand};
use silicon_remind::commands;

/// New requests are still answered this long after `SIGTERM`, until nobody sends them here.
const DRAIN: Duration = Duration::from_secs(3);

#[derive(Parser)]
#[command(name = "server", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serves the HTTP API on `REMIND_BIND_ADDR`, by default 0.0.0.0:8080.
    Serve,
    /// Updates the databases once, before an update. The other programs never do this.
    Migrate,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Serve => commands::serve(DRAIN).await,
        Command::Migrate => commands::migrate(&commands::start_migration()?).await,
    }
}
