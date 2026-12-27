//! The worker's counters, in Prometheus format. The API has none, so nothing of them is public.

use std::sync::Arc;

use prometheus_client::{encoding::text::encode, metrics::counter::Counter, registry::Registry};

/// Process metrics with cloned handles registered in one immutable registry.
#[derive(Clone, Debug)]
pub struct Metrics {
    registry: Arc<Registry>,
    /// Durable occurrences created by the scheduler.
    pub executions_materialized: Counter,
    /// Tries to work out a due reminder that failed. The reminder is left out for a while.
    pub reminders_left_out: Counter,
    /// webhook events durably accepted.
    pub deliveries_succeeded: Counter,
    /// webhook attempts scheduled for retry.
    pub deliveries_retried: Counter,
    /// webhook executions reaching terminal failure.
    pub deliveries_failed: Counter,
    /// Worker iterations that failed before completing their stage.
    pub worker_errors: Counter,
}

impl Metrics {
    /// Creates and registers one independent process metric set.
    #[must_use]
    pub fn new() -> Self {
        let mut registry = Registry::default();
        let executions_materialized = Counter::default();
        let reminders_left_out = Counter::default();
        let deliveries_succeeded = Counter::default();
        let deliveries_retried = Counter::default();
        let deliveries_failed = Counter::default();
        let worker_errors = Counter::default();

        registry.register(
            "remind_executions_materialized",
            "Total durable schedule occurrences materialized.",
            executions_materialized.clone(),
        );
        registry.register(
            "remind_reminders_left_out",
            "Total failed tries to work out a due reminder, which is then left out for a while.",
            reminders_left_out.clone(),
        );
        registry.register(
            "remind_deliveries_succeeded",
            "Total reminders durably accepted by configured webhook receiver.",
            deliveries_succeeded.clone(),
        );
        registry.register(
            "remind_deliveries_retried",
            "Total webhook delivery attempts scheduled for retry.",
            deliveries_retried.clone(),
        );
        registry.register(
            "remind_deliveries_failed",
            "Total webhook executions reaching terminal failure.",
            deliveries_failed.clone(),
        );
        registry.register(
            "remind_worker_errors",
            "Total worker stage iterations that failed.",
            worker_errors.clone(),
        );

        Self {
            registry: Arc::new(registry),
            executions_materialized,
            reminders_left_out,
            deliveries_succeeded,
            deliveries_retried,
            deliveries_failed,
            worker_errors,
        }
    }

    /// Encodes the current metric snapshot in Prometheus text format.
    ///
    /// # Errors
    ///
    /// Returns an error only when the formatter rejects output.
    pub fn encode(&self) -> anyhow::Result<String> {
        let mut output = String::new();
        encode(&mut output, &self.registry)?;
        Ok(output)
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::Metrics;

    #[test]
    fn encodes_registered_metrics() -> anyhow::Result<()> {
        let metrics = Metrics::new();
        metrics.executions_materialized.inc();
        let encoded = metrics.encode()?;
        assert!(encoded.contains("remind_executions_materialized_total 1"));
        Ok(())
    }
}
