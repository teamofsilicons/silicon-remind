//! Cross-platform graceful-shutdown coordination.

use std::sync::Arc;

use tokio::sync::watch;

/// Says to every part of the process at once that it is stopping.
#[derive(Clone, Debug)]
pub struct Stopping(Arc<watch::Sender<bool>>);

impl Default for Stopping {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(false)))
    }
}

impl Stopping {
    /// Stops on `SIGTERM` or `SIGINT`.
    #[must_use]
    pub fn on_signal() -> Self {
        let stopping = Self::default();
        let stop = stopping.clone();
        tokio::spawn(async move {
            signal().await;
            stop.stop();
        });
        stopping
    }

    /// Stops the process from inside.
    pub fn stop(&self) {
        self.0.send_replace(true);
    }

    /// Whether the process is stopping: nothing new should be started.
    #[must_use]
    pub fn is_stopping(&self) -> bool {
        *self.0.borrow()
    }

    /// Resolves once the process is stopping.
    pub async fn wait(&self) {
        // Fails only without a sender, and `self` is one.
        let _ = self.0.subscribe().wait_for(|stopping| *stopping).await;
    }
}

/// Waits for an interrupt or termination request and then resolves.
///
/// Unix processes observe both `SIGINT` and `SIGTERM`. Other platforms observe
/// the runtime's cross-platform Ctrl+C notification. Signal-handler
/// installation failures are logged and resolve the future so the process does
/// not continue running without a functioning shutdown path.
pub async fn signal() {
    let interrupt = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %error, "failed to install interrupt signal handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(error = %error, "failed to install termination signal handler");
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = interrupt => {},
        () = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
