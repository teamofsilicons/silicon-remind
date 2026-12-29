//! Worker liveness, schema readiness, and process metrics endpoints.

use axum::{
    Router,
    extract::State,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse as _, Response},
    routing::get,
};
use sqlx::PgPool;

use crate::{infrastructure::postgres, metrics::Metrics, shutdown::Stopping};

#[derive(Clone, Debug)]
struct OperationalState {
    pool: PgPool,
    metrics: Metrics,
    stopping: Stopping,
}

/// Builds the worker's unauthenticated, operational-only HTTP surface.
pub(crate) fn router(
    pool: PgPool,
    metrics: Metrics,
    _tests: Option<crate::infrastructure::testing::TestEnvironments>,
    stopping: Stopping,
) -> Router {
    Router::new()
        .route("/healthz", get(live))
        .route("/health", get(live))
        .route("/readyz", get(can_work))
        .route("/metrics", get(metrics_response))
        .with_state(OperationalState {
            pool,
            metrics,
            stopping,
        })
}

async fn live() -> &'static str {
    "ok"
}

/// For a pod: asks only Remind's own database, so that a neighbour or a missing test database
/// never takes a worker out, and says no as soon as the worker is stopping.
async fn can_work(State(state): State<OperationalState>) -> Response {
    if state.stopping.is_stopping() {
        return unavailable();
    }
    match postgres::health_check(&state.pool).await {
        Ok(()) => (StatusCode::OK, "ok").into_response(),
        Err(error) => {
            tracing::warn!(error = %error, "worker readiness check failed");
            unavailable()
        }
    }
}

fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, "unavailable").into_response()
}

async fn metrics_response(State(state): State<OperationalState>) -> Response {
    match state.metrics.encode() {
        Ok(body) => {
            let mut response = (StatusCode::OK, body).into_response();
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
            );
            response
        }
        Err(error) => {
            tracing::error!(error = %error, "worker metric encoding failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sqlx::postgres::PgPoolOptions;

    use crate::metrics::Metrics;

    use super::router;

    #[tokio::test]
    async fn operational_server_exposes_live_metrics_and_shuts_down() -> anyhow::Result<()> {
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy("postgres://remind:remind@127.0.0.1:9/remind")?;
        let metrics = Metrics::new();
        metrics.executions_materialized.inc();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let (shutdown_sender, shutdown_receiver) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                router(pool, metrics, None, crate::shutdown::Stopping::default()),
            )
            .with_graceful_shutdown(async {
                let _ = shutdown_receiver.await;
            })
            .await
        });

        let client = reqwest::Client::new();
        for path in ["/healthz", "/health"] {
            let live = client.get(format!("http://{address}{path}")).send().await?;
            assert_eq!(live.status(), reqwest::StatusCode::OK);
            assert_eq!(live.text().await?, "ok");
        }
        let removed = client
            .get(format!("http://{address}/health/live"))
            .send()
            .await?;
        assert_eq!(removed.status(), reqwest::StatusCode::NOT_FOUND);

        let response = client
            .get(format!("http://{address}/metrics"))
            .send()
            .await?;
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/plain; version=0.0.4; charset=utf-8")
        );
        assert!(
            response
                .text()
                .await?
                .contains("remind_executions_materialized_total 1")
        );

        let _ = shutdown_sender.send(());
        let joined = tokio::time::timeout(Duration::from_secs(2), server).await?;
        joined??;
        Ok(())
    }
}
