//! Silicon Remind durable scheduling and webhook delivery process.

use clap::Parser;
use silicon_remind::{commands, worker};

#[derive(Parser)]
struct Options {
    /// Register the Remind notification type at Ting, then exit.
    #[arg(long)]
    register_ting: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let options = Options::parse();
    let settings = commands::start()?;
    if options.register_ting {
        return worker::register_ting(&settings).await;
    }
    worker::run(settings).await
}
