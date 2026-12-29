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
        scheduler::{LeftOut, materialize_due},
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
        materialize_due(
            &state.repository,
            now,
            4,
            &Metrics::new(),
            &LeftOut::default(),
        )
        .await?;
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
    // 9 hooks with 4 in parallel take 3 waves (~2.7 s), longer than the 2 s lease.
    let hooks = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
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
    assert_eq!(due.asked(&hooks).await?, [1; 9]);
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
    // 6 hooks with 4 in parallel leave 2 unsent when the worker stops during the first wave.
    let hooks = ["a", "b", "c", "d", "e", "f"];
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
    assert_eq!(due.asked(&hooks).await?.iter().sum::<usize>(), 4);
    assert_eq!(first.run_once().await?, 0, "a stopping worker claims more");

    // At once, without waiting for the claim to run out, and the try does not count.
    assert_eq!(
        due.worker("second", Stopping::default())?
            .run_once()
            .await?,
        1
    );
    assert_eq!(due.asked(&hooks).await?, [1; 6]);
    assert_eq!(due.status().await?, "delivered");
    let tries: i32 = sqlx::query_scalar("SELECT attempt_count FROM executions")
        .fetch_one(&due.harness.pool)
        .await?;
    assert_eq!(tries, 1);
    Ok(())
}

#[tokio::test]
async fn a_worker_that_lost_its_claim_sends_nothing_more() -> anyhow::Result<()> {
    let hooks = ["a", "b", "c", "d", "e", "f"];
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
    assert_eq!(due.asked(&hooks).await?.iter().sum::<usize>(), 4);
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

/// The first in the row cannot be worked out, the second one the database refuses. Each fills a
/// whole batch alone. The good one behind them goes out, and the broken ones stay as they were.
#[tokio::test]
async fn a_broken_reminder_stops_nobody_else() -> anyhow::Result<()> {
    let harness = Harness::new().await?;
    harness
        .seed("One", ActorKind::Silicon, "si:one", None)
        .await?;
    let token = harness.bearer("One", ActorKind::Silicon, "si:one")?;
    let settings = Settings::for_tests(&harness.accounts.uri(), &harness.database.url)?;
    let state = ApiState::new(&settings, harness.pool.clone())?;
    let mut ids = Vec::new();
    for name in ["zone", "refused", "good"] {
        let history = create_due(&harness, &token, &format!("broken-{name}-key")).await?;
        let id = history.split('/').nth(4).context("the reminder's id")?;
        ids.push(uuid::Uuid::parse_str(id)?);
    }
    let [zone, refused, good] = ids[..] else {
        anyhow::bail!("three reminders");
    };
    let mut change = harness.pool.begin().await?;
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *change)
        .await?;
    sqlx::query(
        "UPDATE schedules SET schedule_kind = 'recurring', timezone = 'Mars/Olympus', \
             next_run_at = next_run_at - interval '2 hours' WHERE id = $1",
    )
    .bind(zone)
    .execute(&mut *change)
    .await?;
    sqlx::query("UPDATE schedules SET next_run_at = next_run_at - interval '1 hour' WHERE id = $1")
        .bind(refused)
        .execute(&mut *change)
        .await?;
    change.commit().await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "ALTER TABLE executions ADD CONSTRAINT refused CHECK (schedule_id <> '{refused}')"
    )))
    .execute(&harness.pool)
    .await?;
    let rows = async || -> anyhow::Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT to_jsonb(s)::text FROM schedules s WHERE id = ANY($1) ORDER BY id",
        )
        .bind([zone, refused])
        .fetch_all(&harness.pool)
        .await?)
    };
    let before = rows().await?;
    let left_out = LeftOut::default();
    let metrics = Metrics::new();
    let mut created = Vec::new();
    for _ in 0..4 {
        let now = state.repository.now().await?;
        created.push(materialize_due(&state.repository, now, 1, &metrics, &left_out).await?);
    }
    assert_eq!(
        created,
        [0, 0, 1, 0],
        "the broken ones fill no more batches"
    );
    assert_eq!(metrics.reminders_left_out.get(), 2);
    assert_eq!(rows().await?, before);
    let made: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT schedule_id FROM executions")
        .fetch_all(&harness.pool)
        .await?;
    assert_eq!(made, [good]);

    // A new worker tries them again, also all in one batch.
    let now = state.repository.now().await?;
    let again = LeftOut::default();
    materialize_due(&state.repository, now, 100, &metrics, &again).await?;
    assert_eq!(metrics.reminders_left_out.get(), 4);
    Ok(())
}

/// The note depends on stored times only: a second try hours later sends the same.
#[tokio::test]
async fn a_late_reminder_is_the_same_at_every_try() -> anyhow::Result<()> {
    let due = Due::new(&["a"]).await?;
    Mock::given(method("POST"))
        .and(path("/a"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&due.harness.accounts)
        .await;
    due.answers("a", slow(0)).await;
    let mut change = due.harness.pool.begin().await?;
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *change)
        .await?;
    sqlx::query(
        "UPDATE executions SET scheduled_for = created_at - interval '10 minutes 1 second'",
    )
    .execute(&mut *change)
    .await?;
    change.commit().await?;
    let worker = due.worker("late", Stopping::default())?;
    worker.run_once().await?;
    due.retry_now().await?;
    worker.run_once().await?;
    let requests = due
        .harness
        .accounts
        .received_requests()
        .await
        .context("the receiver keeps its requests")?;
    let bodies: Vec<&Vec<u8>> = requests
        .iter()
        .filter(|request| request.url.path() == "/a")
        .map(|request| &request.body)
        .collect();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0], bodies[1]);
    let body: serde_json::Value = serde_json::from_slice(bodies[0])?;
    assert_eq!(body["payload"]["late"], true, "{body}");
    assert_eq!(body["payload"]["text"], "Check the build", "{body}");
    Ok(())
}

/// Ten minutes and less is normal work, for example a retry or a short restart.
#[tokio::test]
async fn a_reminder_on_time_has_no_note() -> anyhow::Result<()> {
    let due = Due::new(&["a"]).await?;
    due.answers("a", slow(0)).await;
    due.worker("on-time", Stopping::default())?
        .run_once()
        .await?;
    let requests = due
        .harness
        .accounts
        .received_requests()
        .await
        .context("the receiver keeps its requests")?;
    let request = requests
        .iter()
        .find(|request| request.url.path() == "/a")
        .context("the webhook was asked")?;
    let body: serde_json::Value = serde_json::from_slice(&request.body)?;
    assert_eq!(body["payload"].get("late"), None, "{body}");
    Ok(())
}

/// The state of a repeating reminder that came due at `due`, after the worker took it at `now`.
async fn after_materializing(
    cron: &str,
    due: chrono::DateTime<chrono::Utc>,
    now: chrono::DateTime<chrono::Utc>,
    times: usize,
) -> anyhow::Result<(
    i64,
    String,
    Option<chrono::DateTime<chrono::Utc>>,
    Metrics,
    Harness,
)> {
    let harness = Harness::new().await?;
    harness
        .seed("One", ActorKind::Silicon, "si:one", None)
        .await?;
    let token = harness.bearer("One", ActorKind::Silicon, "si:one")?;
    let settings = Settings::for_tests(&harness.accounts.uri(), &harness.database.url)?;
    let state = ApiState::new(&settings, harness.pool.clone())?;
    create_due(&harness, &token, "repeating-reminder-key").await?;
    let metrics = Metrics::new();
    for _ in 0..times {
        // As an edit leaves it: a new version, due at `due`.
        sqlx::query(
            "UPDATE schedules SET schedule_kind = 'recurring', cron_expression = $1, \
                 next_run_at = $2, version = version + 1",
        )
        .bind(cron)
        .bind(due)
        .execute(&harness.pool)
        .await?;
        let left_out = LeftOut::default();
        materialize_due(&state.repository, now, 1, &metrics, &left_out).await?;
    }
    let made = sqlx::query_scalar("SELECT count(*) FROM executions")
        .fetch_one(&harness.pool)
        .await?;
    let (status, next) = sqlx::query_as("SELECT status, next_run_at FROM schedules")
        .fetch_one(&harness.pool)
        .await?;
    Ok((made, status, next, metrics, harness))
}

/// 1 January on a Friday: 2027, and then 2038.
#[tokio::test]
async fn a_repeating_reminder_goes_out_although_its_next_time_is_years_away() -> anyhow::Result<()>
{
    let due = "2027-01-01T09:00:00Z".parse()?;
    let now = "2027-01-01T09:00:01Z".parse()?;
    let (made, status, next, metrics, _harness) =
        after_materializing("0 9 */31 1 5", due, now, 1).await?;
    assert_eq!((made, status.as_str()), (1, "active"));
    assert_eq!(next, Some("2038-01-01T09:00:00Z".parse()?));
    assert_eq!(metrics.reminders_left_out.get(), 0);
    Ok(())
}

/// With no next time at all it still goes out this time, and then it is paused.
#[tokio::test]
async fn the_last_time_of_a_repeating_reminder_goes_out() -> anyhow::Result<()> {
    let due = "2027-01-01T09:00:00Z".parse()?;
    let now = "2027-01-01T09:00:01Z".parse()?;
    let (made, status, next, metrics, _harness) =
        after_materializing("0 9 30 2 *", due, now, 1).await?;
    assert_eq!((made, status.as_str(), next), (1, "paused", None));
    assert_eq!(metrics.reminders_left_out.get(), 0);
    Ok(())
}

/// An edit in the moment a reminder came due can set the same time again. It went out already, so
/// it goes on with the next time.
#[tokio::test]
async fn the_same_time_again_after_an_edit_goes_on_without_a_second_send() -> anyhow::Result<()> {
    let due = "2027-01-01T09:00:00Z".parse()?;
    let now = "2027-01-01T09:00:01Z".parse()?;
    let (made, status, next, metrics, _harness) =
        after_materializing("0 9 * * *", due, now, 2).await?;
    assert_eq!((made, status.as_str()), (1, "active"));
    assert_eq!(next, Some("2027-01-02T09:00:00Z".parse()?));
    assert_eq!(metrics.reminders_left_out.get(), 0);
    Ok(())
}
