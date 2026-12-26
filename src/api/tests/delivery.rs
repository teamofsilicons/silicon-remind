//! Several workers deliver the same reminders: every webhook gets each one once.
use std::time::Duration;

use anyhow::Context as _;
use http::StatusCode;
use serde_json::json;
use wiremock::{
    Mock, ResponseTemplate,
    matchers::{method, path},
};

use super::{Harness, interfaces::create_due};
use crate::{
    api::ApiState,
    config::Settings,
    domain::ActorKind,
    infrastructure::webhook::WebhookClient,
    metrics::Metrics,
    shutdown::Stopping,
    worker::{
        delivery::{DeliveryProcessor, DeliveryProcessorConfig},
        scheduler::materialize_due,
    },
};

/// Longer than one webhook here takes, shorter than all of them together.
const LEASE: Duration = Duration::from_secs(2);

/// One reminder that is due, for a Silicon with these webhooks.
struct Due {
    harness: Harness,
    state: ApiState,
    settings: Settings,
    history: String,
    token: String,
}

impl Due {
    async fn new(hooks: &[&str]) -> anyhow::Result<Self> {
        let harness = Harness::new().await?;
        harness
            .seed("One", ActorKind::Silicon, "si:one", None)
            .await?;
        let token = harness.bearer("One", ActorKind::Silicon, "si:one")?;
        for hook in hooks {
            let endpoint = format!("{}/{hook}", harness.accounts.uri());
            let (status, body) = harness
                .send(
                    "POST",
                    "/api/v2/webhooks",
                    Some(&token),
                    Some(json!({"endpoint_url": endpoint})),
                    &[],
                )
                .await?;
            assert_eq!(status, StatusCode::CREATED, "{body}");
        }
        let settings = Settings::for_tests(&harness.accounts.uri(), &harness.database.url)?;
        let state = ApiState::new(&settings, harness.pool.clone())?;
        let history = create_due(&harness, &token, "due-once-key").await?;
        let now = state.repository.now().await?;
        materialize_due(&state.repository, "test", now, 4, &state.metrics).await?;
        Ok(Self {
            harness,
            state,
            settings,
            history,
            token,
        })
    }

    async fn answers(&self, hook: &str, answer: ResponseTemplate) {
        Mock::given(method("POST"))
            .and(path(format!("/{hook}")))
            .respond_with(answer)
            .mount(&self.harness.accounts)
            .await;
    }

    fn worker(&self, id: &str, stopping: Stopping) -> anyhow::Result<DeliveryProcessor> {
        Ok(DeliveryProcessor::new(
            self.state.repository.clone(),
            self.state.identity.clone(),
            WebhookClient::new(Duration::from_secs(1), Duration::from_secs(2), 1024)?,
            self.state.encryption.clone(),
            DeliveryProcessorConfig {
                production: false,
                worker_id: id.to_owned(),
                lease_duration: LEASE,
                max_concurrency: 4,
                retry: self.settings.retry.clone(),
            },
            Metrics::new(),
        )
        .with_stopping(stopping))
    }

    /// How often each webhook was asked, in the given order.
    async fn asked(&self, hooks: &[&str]) -> anyhow::Result<Vec<usize>> {
        let requests = self
            .harness
            .accounts
            .received_requests()
            .await
            .context("the receiver keeps its requests")?;
        Ok(hooks
            .iter()
            .map(|hook| {
                requests
                    .iter()
                    .filter(|request| request.url.path() == format!("/{hook}"))
                    .count()
            })
            .collect())
    }

    async fn status(&self) -> anyhow::Result<String> {
        let (_, page) = self
            .harness
            .send("GET", &self.history, Some(&self.token), None, &[])
            .await?;
        Ok(page["items"][0]["status"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    async fn retry_now(&self) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE executions SET next_attempt_at = clock_timestamp() WHERE status = 'retrying'",
        )
        .execute(&self.harness.pool)
        .await?;
        Ok(())
    }
}

fn slow(milliseconds: u64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_delay(Duration::from_millis(milliseconds))
}

#[tokio::test]
async fn webhooks_that_take_longer_than_a_claim_are_asked_once() -> anyhow::Result<()> {
    let hooks = ["a", "b", "c", "d"];
    let due = Due::new(&hooks).await?;
    for hook in hooks {
        due.answers(hook, slow(900)).await;
    }
    let first = due.worker("first", Stopping::default())?;
    let second = due.worker("second", Stopping::default())?;
    let sending = tokio::spawn(async move { first.run_once().await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    while !sending.is_finished() {
        assert_eq!(second.run_once().await?, 0, "the claim ran out");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(sending.await??, 1);
    assert_eq!(due.asked(&hooks).await?, [1, 1, 1, 1]);
    assert_eq!(due.status().await?, "delivered");
    Ok(())
}

#[tokio::test]
async fn only_the_webhook_that_failed_is_asked_again() -> anyhow::Result<()> {
    let hooks = ["a", "b", "c"];
    let due = Due::new(&hooks).await?;
    due.answers("a", slow(0)).await;
    due.answers("c", slow(0)).await;
    Mock::given(method("POST"))
        .and(path("/b"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&due.harness.accounts)
        .await;
    due.answers("b", slow(0)).await;

    assert_eq!(
        due.worker("first", Stopping::default())?.run_once().await?,
        1
    );
    assert_eq!(due.status().await?, "retrying");
    due.retry_now().await?;
    assert_eq!(
        due.worker("second", Stopping::default())?
            .run_once()
            .await?,
        1
    );
    assert_eq!(due.asked(&hooks).await?, [1, 2, 1]);
    assert_eq!(due.status().await?, "delivered");
    Ok(())
}

#[tokio::test]
async fn a_stopping_worker_finishes_its_send_and_gives_back_the_rest() -> anyhow::Result<()> {
    let hooks = ["a", "b", "c"];
    let due = Due::new(&hooks).await?;
    for hook in hooks {
        due.answers(hook, slow(700)).await;
    }
    let stopping = Stopping::default();
    let first = due.worker("first", stopping.clone())?;
    let sending = tokio::spawn(async move {
        let result = first.run_once().await;
        (first, result)
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    stopping.stop();
    let (first, result) = tokio::time::timeout(Duration::from_secs(2), sending).await??;
    result?;
    assert_eq!(due.asked(&hooks).await?.iter().sum::<usize>(), 1);
    assert_eq!(first.run_once().await?, 0, "a stopping worker claims more");

    // At once, without waiting for the claim to run out, and the try does not count.
    assert_eq!(
        due.worker("second", Stopping::default())?
            .run_once()
            .await?,
        1
    );
    assert_eq!(due.asked(&hooks).await?, [1, 1, 1]);
    assert_eq!(due.status().await?, "delivered");
    let tries: i32 = sqlx::query_scalar("SELECT attempt_count FROM executions")
        .fetch_one(&due.harness.pool)
        .await?;
    assert_eq!(tries, 1);
    Ok(())
}

#[tokio::test]
async fn a_worker_that_lost_its_claim_sends_nothing_more() -> anyhow::Result<()> {
    let hooks = ["a", "b", "c"];
    let due = Due::new(&hooks).await?;
    for hook in hooks {
        due.answers(hook, slow(700)).await;
    }
    let first = due.worker("first", Stopping::default())?;
    let sending = tokio::spawn(async move { first.run_once().await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    sqlx::query("UPDATE executions SET lease_owner = 'second'")
        .execute(&due.harness.pool)
        .await?;
    sending.await??;
    assert_eq!(due.asked(&hooks).await?.iter().sum::<usize>(), 1);
    Ok(())
}

/// Rows from before the table of answers have none: their next try goes to every webhook, as it
/// always did.
#[tokio::test]
async fn a_half_finished_delivery_of_the_version_before_goes_on() -> anyhow::Result<()> {
    let hooks = ["a", "b"];
    let due = Due::new(&hooks).await?;
    for hook in hooks {
        due.answers(hook, slow(0)).await;
    }
    sqlx::query(
        "UPDATE executions SET status = 'retrying', attempt_count = 1, ting_status = 'disabled', \
             failure_reason = 'webhook returned 503', attempted_at = clock_timestamp()",
    )
    .execute(&due.harness.pool)
    .await?;
    assert_eq!(due.worker("new", Stopping::default())?.run_once().await?, 1);
    assert_eq!(due.asked(&hooks).await?, [1, 1]);
    assert_eq!(due.status().await?, "delivered");
    Ok(())
}

/// Two workers look for stale accounts at the same moment: Silicon Accounts is asked once each.
#[tokio::test]
async fn stale_accounts_are_asked_about_by_one_worker() -> anyhow::Result<()> {
    let harness = Harness::new().await?;
    let names = ["Aaa", "Bbb", "Ccc", "Ddd"];
    for name in names {
        let id = format!("c:{}", name.to_lowercase());
        harness.seed(name, ActorKind::Carbon, &id, None).await?;
        harness.lookup(name, ActorKind::Carbon, &id, None).await;
        harness.member(name, ActorKind::Carbon, &id, name).await;
    }
    sqlx::query("UPDATE accounts SET looked_up_at = clock_timestamp() - interval '1 day'")
        .execute(&harness.pool)
        .await?;
    let settings = Settings::for_tests(&harness.accounts.uri(), &harness.database.url)?;
    let one = ApiState::new(&settings, harness.pool.clone())?;
    let two = ApiState::new(&settings, harness.pool.clone())?;
    let (first, second) = tokio::join!(
        one.identity.refresh_due_accounts(100),
        two.identity.refresh_due_accounts(100)
    );
    first?;
    second?;
    let requests = harness
        .accounts
        .received_requests()
        .await
        .context("Silicon Accounts keeps its requests")?;
    for name in names {
        let route = format!("/v1/accounts/{name}");
        let asked = requests.iter().filter(|r| r.url.path() == route).count();
        assert_eq!(asked, 1, "{name}");
    }
    Ok(())
}
