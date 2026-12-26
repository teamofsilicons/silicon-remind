//! Durable due-occurrence materialization.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use sqlx::{Acquire as _, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    domain::{CronExpression, ScheduleValidationError},
    infrastructure::postgres::{
        ActorType, AuditContext, PostgresRepository, RepositoryError, ScheduleRow,
    },
    metrics::Metrics,
};

/// How long a reminder that could not be worked out is left out at first, and at most.
const FIRST_PAUSE: Duration = Duration::from_secs(10);
const LONGEST_PAUSE: Duration = Duration::from_secs(300);

/// Due reminders that could not be worked out, for example because their zone is unknown here.
/// This worker leaves them out for a while, so that they never take the places of others in a
/// batch. That is only in its memory: the reminders themselves stay as they are, and a new worker
/// tries them again.
#[derive(Clone, Debug, Default)]
pub struct LeftOut(Arc<Mutex<HashMap<Uuid, Pause>>>);

#[derive(Clone, Copy, Debug)]
struct Pause {
    until: Instant,
    length: Duration,
}

impl LeftOut {
    fn reminders(&self) -> MutexGuard<'_, HashMap<Uuid, Pause>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The ones to leave out now. Forgets those nobody asked for in a long time.
    fn now(&self) -> Vec<Uuid> {
        let now = Instant::now();
        let mut reminders = self.reminders();
        reminders.retain(|_, pause| now < pause.until + 2 * LONGEST_PAUSE);
        reminders
            .iter()
            .filter(|(_, pause)| now < pause.until)
            .map(|(id, _)| *id)
            .collect()
    }

    /// Leaves one out, each time in a row for twice as long.
    fn add(&self, id: Uuid) -> Duration {
        let mut reminders = self.reminders();
        let length = reminders
            .get(&id)
            .map_or(FIRST_PAUSE, |pause| (pause.length * 2).min(LONGEST_PAUSE));
        let until = Instant::now() + length;
        reminders.insert(id, Pause { until, length });
        length
    }

    fn remove(&self, id: Uuid) {
        self.reminders().remove(&id);
    }
}

/// Turns a bounded batch of due reminders into occurrences to deliver, and moves each reminder on
/// to its next time. However many times a repeating one missed, it gets one occurrence.
///
/// A reminder that cannot be worked out is logged, counted and left out for a while. It never
/// stops the others.
///
/// # Errors
///
/// Returns an error when PostgreSQL cannot complete the transaction. Then nothing of the batch
/// is saved.
pub async fn materialize_due(
    repository: &PostgresRepository,
    worker_id: &str,
    now: DateTime<Utc>,
    limit: u32,
    metrics: &Metrics,
    left_out: &LeftOut,
) -> anyhow::Result<u64> {
    let mut transaction = repository.begin().await?;
    let schedules = repository
        .lock_due_schedules(&mut transaction, now, limit, &left_out.now())
        .await?;
    let audit = AuditContext {
        actor_type: ActorType::System,
        actor_id: worker_id.to_owned(),
        request_id: None,
    };
    let mut inserted = 0_u64;

    for schedule in schedules {
        // A savepoint for each: what fails is taken back alone.
        let mut one = transaction.begin().await.map_err(RepositoryError::from)?;
        match materialize_one(repository, &mut one, &schedule, now, &audit).await {
            Ok(new) => {
                one.commit().await.map_err(RepositoryError::from)?;
                left_out.remove(schedule.id);
                inserted += u64::from(new);
            }
            Err(error) => {
                // This fails when the database itself is away. Then it is not the reminder's fault.
                one.rollback().await.map_err(RepositoryError::from)?;
                let pause = left_out.add(schedule.id);
                metrics.reminders_left_out.inc();
                tracing::error!(
                    schedule.id = %schedule.id,
                    error = %error,
                    again_in_seconds = pause.as_secs(),
                    "a due reminder could not be worked out; the others go on, and it is tried again later"
                );
            }
        }
    }
    transaction.commit().await.map_err(RepositoryError::from)?;
    metrics.executions_materialized.inc_by(inserted);
    Ok(inserted)
}

async fn materialize_one(
    repository: &PostgresRepository,
    transaction: &mut Transaction<'_, Postgres>,
    schedule: &ScheduleRow,
    now: DateTime<Utc>,
    audit: &AuditContext,
) -> anyhow::Result<bool> {
    let next_run_at = next_after_materialization(
        &schedule.timezone,
        &schedule.schedule_kind,
        &schedule.cron,
        now,
    )?;
    let occurrence = repository
        .materialize_locked_occurrence(
            transaction,
            schedule,
            Uuid::now_v7(),
            now,
            next_run_at,
            audit,
        )
        .await?;
    Ok(occurrence.inserted)
}

fn next_after_materialization(
    timezone: &str,
    schedule_kind: &str,
    cron: &str,
    now: DateTime<Utc>,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    if schedule_kind == "one_time" {
        return Ok(None);
    }
    anyhow::ensure!(
        schedule_kind == "recurring",
        "stored schedule has an invalid kind"
    );
    let timezone = timezone
        .parse::<Tz>()
        .map_err(|_| anyhow::anyhow!("stored schedule has an invalid timezone"))?;
    let expression = CronExpression::parse(cron)
        .map_err(|_| anyhow::anyhow!("stored schedule has an invalid cron expression"))?;
    match expression.next_after(timezone, now) {
        Ok(next) => Ok(Some(next)),
        // This was the last time. The reminder goes out, and is paused afterwards.
        Err(ScheduleValidationError::NoFutureOccurrence) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};

    use uuid::Uuid;

    use super::{FIRST_PAUSE, LONGEST_PAUSE, LeftOut, next_after_materialization};

    #[test]
    fn a_reminder_is_left_out_longer_each_time_until_it_works() {
        let left_out = LeftOut::default();
        let id = Uuid::now_v7();
        assert_eq!(left_out.add(id), FIRST_PAUSE);
        assert_eq!(left_out.now(), [id]);
        assert_eq!(left_out.add(id), 2 * FIRST_PAUSE);
        for _ in 0..10 {
            left_out.add(id);
        }
        assert_eq!(left_out.add(id), LONGEST_PAUSE);
        left_out.remove(id);
        assert!(left_out.now().is_empty());
        assert_eq!(left_out.add(id), FIRST_PAUSE);
    }

    #[test]
    fn one_time_has_no_next_occurrence() -> anyhow::Result<()> {
        let now = "2026-08-31T09:00:00Z".parse::<DateTime<Utc>>()?;
        assert_eq!(
            next_after_materialization("UTC", "one_time", "0 9 * * *", now)?,
            None
        );
        Ok(())
    }

    #[test]
    fn recurring_next_is_strictly_after_worker_time() -> anyhow::Result<()> {
        let now = "2026-08-31T09:00:00Z".parse::<DateTime<Utc>>()?;
        let next = next_after_materialization("UTC", "recurring", "0 9 * * *", now)?;
        assert!(next.is_some_and(|next| next > now));
        Ok(())
    }
}
