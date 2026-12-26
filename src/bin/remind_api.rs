//! Silicon Remind HTTP API process, as today's server starts it. Pods use `remind-server serve`.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    silicon_remind::commands::serve().await
}
