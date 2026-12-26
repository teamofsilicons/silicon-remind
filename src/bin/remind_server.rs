//! Silicon Remind's server for pods: the HTTP API and the migration command in one program.

use clap::{Parser, Subcommand};
use silicon_remind::commands;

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
        Command::Serve => commands::serve_in_pod().await,
        Command::Migrate => commands::migrate(&commands::start_migration()?).await,
    }
}
