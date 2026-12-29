//! Due-schedule materialization and lease-based webhook delivery state.

use std::time::Duration;

use chrono::{DateTime, Utc};
use sqlx::{AssertSqlSafe, Postgres, Transaction};
use uuid::Uuid;

use super::{
    EXECUTION_COLUMNS, OWNER_IS_LIVE, PostgresRepository, SCHEDULE_COLUMNS, milliseconds,
    row_count, validate_failure_reason, validate_worker_id, validate_worker_limit,
};
use crate::infrastructure::postgres::{
    error::RepositoryError,
    models::{ExecutionRow, ScheduleRow},
};

/// A claim that was still this worker's, and now lasts one full lease longer.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct RenewedLease {
    /// The database's time of this check. Attempts are signed with it.
    pub now: DateTime<Utc>,
    /// What this webhook already answered for the occurrence (`accepted` or `rejected`).
    pub answered: Option<String>,
}

/// One webhook's final answer for one occurrence.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct WebhookAnswer {
    /// The webhook.
    pub destination_id: Uuid,
    /// `accepted` or `rejected`.
    pub status: String,
    /// Why it was rejected.
    pub reason: Option<String>,
}

/// A claimed occurrence and what the worker has to know about its owner.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Claim {
    /// The occurrence, as claimed.
    #[sqlx(flatten)]
    pub execution: ExecutionRow,
    /// The storage key of the reminder's owner.
    pub owner_key: Uuid,
    /// Whether webhooks have to be asked. Without them only Ting is left, which is quick.
    pub webhooks: bool,
}

/// How much a worker can start right now.
#[derive(Clone, Debug, Default)]
pub struct Room {
    /// Occurrences that only go to Ting.
    pub quick: u32,
    /// Occurrences that also go to webhooks.
    pub webhooks: u32,
    /// Most occurrences with webhooks under way for one owner, so that somebody whose webhooks
    /// never answer cannot take every place.
    pub each_owner: u32,
    /// The owners of those under way, one entry for each.
    pub busy: Vec<Uuid>,
}

/// When the next schedule or claimable delivery comes due, relative to PostgreSQL's clock.
#[derive(Clone, Copy, Debug)]
pub struct NextDue {
    /// PostgreSQL's clock at the moment of the check, in seconds since 1970.
    pub now_epoch: f64,
    /// How long until the earliest active schedule is due (`Some(ZERO)` if due now).
    pub schedule: Option<Duration>,
    /// How long until the earliest claimable delivery is due (`Some(ZERO)` if due now).
    pub delivery: Option<Duration>,
}

/// How a round of tries ended.
#[derive(Clone, Debug)]
pub struct Settled {
    /// The occurrence.
    pub execution_id: Uuid,
    /// Ting's status.
    pub ting: &'static str,
    /// The webhooks' status.
    pub webhooks: &'static str,
    /// What becomes of the occurrence.
    pub outcome: Outcome,
}

/// What becomes of an occurrence after a round of tries.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// Done. `true` when a webhook took it: then the receipt column is set.
    Delivered(bool),
    /// Tried again after this long.
    Again(Duration, String),
    /// Given up.
    Failed(String),
}

/// The occurrence has to be tried now, or still, by somebody. `$1` is the time.
const CLAIMABLE: &str = "e.status IN ('pending', 'retrying') AND s.deleted_at IS NULL \
    AND (s.purge_after IS NULL OR s.purge_after > COALESCE($1, statement_timestamp()))";

/// Webhooks of the owner `s` have to be asked about `e`, or gave an answer already.
const HAS_WEBHOOKS: &str = "(e.webhook_status IN ('pending', 'untracked') AND (\
    EXISTS (SELECT 1 FROM execution_webhook_deliveries w WHERE w.execution_id = e.id) \
    OR EXISTS (SELECT 1 FROM hook_destinations d WHERE d.disabled_at IS NULL \
        AND d.owner_principal_id IN (SELECT s.owner_principal_id \
            UNION ALL SELECT sibling.storage_id FROM account_keys own \
            JOIN account_keys sibling ON sibling.account_uuid = own.account_uuid \
            WHERE own.storage_id = s.owner_principal_id))))";

/// Whether the worker has room for `e`: `$2` for quick ones, `$3` with webhooks, `$4` for each
/// owner, whose running ones are `$5`.
const HAS_ROOM: &str = "CASE WHEN h.webhooks \
    THEN $3 > 0 AND (SELECT count(*) FROM unnest($5::uuid[]) b(owner) WHERE b.owner = s.owner_principal_id) < $4 \
    ELSE $2 > 0 END";

impl PostgresRepository {
    /// The database's time. Copies on different machines agree on it, unlike on their own clocks.
    ///
    /// # Errors
    ///
    /// Returns a database error.
    pub async fn now(&self) -> Result<DateTime<Utc>, RepositoryError> {
        sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&self.pool)
            .await
            .map_err(RepositoryError::from)
    }

    /// Locks a bounded batch of due schedules whose owner may receive reminders, without the
    /// ones in `left_out`.
    ///
    /// The caller computes each recurring schedule's next occurrence, calls
    /// [`Self::materialize_locked_occurrences`] for the batch, then commits the
    /// same transaction. Rolling back releases every claim unchanged.
    ///
    /// # Errors
    ///
    /// Returns an input error for an invalid batch size or a database error.
    pub async fn lock_due_schedules(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        now: DateTime<Utc>,
        limit: u32,
        left_out: &[Uuid],
    ) -> Result<Vec<ScheduleRow>, RepositoryError> {
        validate_worker_limit(limit)?;
        let sql = format!(
            "SELECT {SCHEDULE_COLUMNS} FROM schedules s \
             WHERE s.status = 'active' AND s.deleted_at IS NULL \
               AND s.next_run_at IS NOT NULL AND s.next_run_at <= $1 \
               AND s.id <> ALL($3) \
               AND {OWNER_IS_LIVE} \
             ORDER BY s.next_run_at, s.id \
             FOR UPDATE OF s SKIP LOCKED \
             LIMIT $2"
        );
        sqlx::query_as::<_, ScheduleRow>(AssertSqlSafe(sql))
            .bind(now)
            .bind(i64::from(limit))
            .bind(left_out)
            .fetch_all(&mut **transaction)
            .await
            .map_err(RepositoryError::from)
    }

    /// Turns schedules locked by [`Self::lock_due_schedules`] into occurrences, and moves each on
    /// to its next time, in the same transaction. Returns how many occurrences are new.
    ///
    /// For recurring schedules the next time must be the first one strictly after `worker_now`, or
    /// `None` when there is none: then the schedule is paused. For one-time schedules it must be
    /// `None`.
    ///
    /// An occurrence that exists already is not created again. That happens when its schedule was
    /// edited in the same moment in which it came due.
    ///
    /// # Errors
    ///
    /// Returns invalid input/state when a row is no longer due or the
    /// advancement violates the schedule kind, and a database error otherwise.
    pub async fn materialize_locked_occurrences(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        schedules: &[(&ScheduleRow, Option<DateTime<Utc>>)],
        worker_now: DateTime<Utc>,
    ) -> Result<u64, RepositoryError> {
        if schedules.is_empty() {
            return Ok(0);
        }
        for (schedule, next) in schedules {
            validate_materialization(schedule, worker_now, *next)?;
        }
        let executions: Vec<Uuid> = schedules.iter().map(|_| Uuid::now_v7()).collect();
        let ids: Vec<Uuid> = schedules.iter().map(|(schedule, _)| schedule.id).collect();
        let versions: Vec<i64> = schedules.iter().map(|(row, _)| row.version).collect();
        let next: Vec<Option<DateTime<Utc>>> = schedules.iter().map(|(_, next)| *next).collect();
        let inserted = sqlx::query(
            "INSERT INTO executions (\
                 id, schedule_id, org_id, silicon_id, schedule_version, \
                 schedule_kind, scheduled_for, reminder_text, timezone, status, next_attempt_at\
             ) \
             SELECT d.execution, s.id, s.org_id, s.silicon_id, s.version + 1, \
                 s.schedule_kind, s.next_run_at, s.reminder_text, s.timezone, 'pending', $3 \
             FROM unnest($1::uuid[], $2::uuid[]) AS d(execution, schedule) \
             JOIN schedules s ON s.id = d.schedule \
             ON CONFLICT (schedule_id, scheduled_for) DO NOTHING",
        )
        .bind(executions)
        .bind(&ids)
        .bind(worker_now)
        .execute(&mut **transaction)
        .await?
        .rows_affected();
        let advanced = sqlx::query(
            "UPDATE schedules s SET \
                 next_run_at = d.next, \
                 status = CASE WHEN s.schedule_kind = 'one_time' THEN 'completed' \
                               WHEN d.next IS NULL THEN 'paused' ELSE s.status END, \
                 completed_at = CASE WHEN s.schedule_kind = 'one_time' THEN $4 \
                                     ELSE s.completed_at END, \
                 version = s.version + 1 \
             FROM unnest($1::uuid[], $2::bigint[], $3::timestamptz[]) AS d(schedule, version, next) \
             WHERE s.id = d.schedule AND s.version = d.version \
               AND s.status = 'active' AND s.deleted_at IS NULL AND s.next_run_at <= $4",
        )
        .bind(&ids)
        .bind(versions)
        .bind(next)
        .bind(worker_now)
        .execute(&mut **transaction)
        .await?
        .rows_affected();
        if advanced != row_count(schedules.len())? {
            return Err(RepositoryError::InvalidState);
        }
        Ok(inserted)
    }

    /// How long until the first reminder comes due, without the ones in `left_out`, and until the
    /// first delivery can be claimed for which there is room. Zero when that is now or was
    /// before, `None` when there is nothing.
    ///
    /// # Errors
    ///
    /// Returns a database error.
    pub async fn next_due(
        &self,
        left_out: &[Uuid],
        room: &Room,
    ) -> Result<NextDue, RepositoryError> {
        let sql = format!(
            "WITH deliveries AS (\
                 (SELECT e.next_attempt_at AS due \
                  FROM executions e JOIN schedules s ON s.id = e.schedule_id \
                  CROSS JOIN LATERAL (SELECT {HAS_WEBHOOKS} AS webhooks) h \
                  WHERE {CLAIMABLE} AND {OWNER_IS_LIVE} AND {HAS_ROOM} AND e.lease_expires_at IS NULL \
                  ORDER BY e.next_attempt_at LIMIT 1) \
                 UNION ALL \
                 (SELECT GREATEST(e.lease_expires_at, e.next_attempt_at) \
                  FROM executions e JOIN schedules s ON s.id = e.schedule_id \
                  CROSS JOIN LATERAL (SELECT {HAS_WEBHOOKS} AS webhooks) h \
                  WHERE {CLAIMABLE} AND {OWNER_IS_LIVE} AND {HAS_ROOM} AND e.lease_expires_at IS NOT NULL \
                  ORDER BY e.lease_expires_at LIMIT 1)\
             ) \
             SELECT \
                 extract(epoch FROM clock_timestamp())::float8, \
                 (SELECT extract(epoch FROM s.next_run_at - clock_timestamp())::float8 FROM schedules s \
                  WHERE s.status = 'active' AND s.deleted_at IS NULL AND s.next_run_at IS NOT NULL \
                    AND s.id <> ALL($6) AND {OWNER_IS_LIVE} \
                  ORDER BY s.next_run_at LIMIT 1), \
                 (SELECT extract(epoch FROM min(due) - clock_timestamp())::float8 FROM deliveries)"
        );
        let (now_epoch, schedule, delivery): (f64, Option<f64>, Option<f64>) =
            sqlx::query_as(AssertSqlSafe(sql))
                .bind(None::<DateTime<Utc>>)
                .bind(i64::from(room.quick))
                .bind(i64::from(room.webhooks))
                .bind(i64::from(room.each_owner))
                .bind(&room.busy)
                .bind(left_out)
                .fetch_one(&self.pool)
                .await?;
        let wait = |seconds: f64| {
            // A date further away than a duration can hold is as good as never.
            Duration::try_from_secs_f64(seconds.max(0.0)).unwrap_or(Duration::MAX)
        };
        Ok(NextDue {
            now_epoch,
            schedule: schedule.map(wait),
            delivery: delivery.map(wait),
        })
    }

    /// Claims deliveries that are due with `FOR UPDATE SKIP LOCKED`, as many as there is `room`
    /// for. Expired claims can be taken over; archived schedules and owners who may no longer
    /// receive reminders are excluded.
    ///
    /// It looks at a bounded number of rows. When it returned something, there may be more.
    ///
    /// Here and below, `now` is `None` in the running service: the time then comes from the
    /// database, so copies whose clocks differ still agree on when a lease ends. Tests pass a time.
    ///
    /// # Errors
    ///
    /// Returns an input error for invalid worker settings or a database error.
    pub async fn claim_deliveries(
        &self,
        worker_id: &str,
        now: impl Into<Option<DateTime<Utc>>>,
        lease_duration: Duration,
        room: &Room,
    ) -> Result<Vec<Claim>, RepositoryError> {
        validate_worker_id(worker_id)?;
        if room.quick == 0 && room.webhooks == 0 {
            return Ok(Vec::new());
        }
        let sql = format!(
            "WITH due AS (\
                 SELECT e.id, e.next_attempt_at, s.owner_principal_id AS owner, h.webhooks \
                 FROM executions e JOIN schedules s ON s.id = e.schedule_id \
                 CROSS JOIN LATERAL (SELECT {HAS_WEBHOOKS} AS webhooks) h \
                 WHERE {CLAIMABLE} AND {OWNER_IS_LIVE} AND {HAS_ROOM} \
                   AND e.next_attempt_at <= COALESCE($1, statement_timestamp()) \
                   AND (e.lease_expires_at IS NULL OR e.lease_expires_at <= COALESCE($1, statement_timestamp())) \
                 ORDER BY e.next_attempt_at, e.id \
                 FOR UPDATE OF e SKIP LOCKED \
                 LIMIT $2 + $3\
             ), shared AS (\
                 SELECT due.*, row_number() OVER (PARTITION BY webhooks, owner ORDER BY next_attempt_at, id) \
                     + (SELECT count(*) FROM unnest($5::uuid[]) b(owner) WHERE b.owner = due.owner) AS place \
                 FROM due\
             ), chosen AS (\
                 SELECT id, owner, webhooks, \
                     row_number() OVER (PARTITION BY webhooks ORDER BY next_attempt_at, id) AS place \
                 FROM shared WHERE NOT webhooks OR place <= $4\
             ) \
             UPDATE executions e SET \
                 status = CASE WHEN e.attempt_count = 0 THEN 'pending' ELSE 'retrying' END, \
                 ting_status = CASE WHEN e.ting_status = 'untracked' THEN 'pending' ELSE e.ting_status END, \
                 webhook_status = CASE WHEN e.webhook_status = 'untracked' THEN 'pending' ELSE e.webhook_status END, \
                 attempt_count = e.attempt_count + 1, \
                 attempted_at = COALESCE($1, statement_timestamp()), lease_owner = $6, \
                 lease_expires_at = COALESCE($1, statement_timestamp()) + $7 * interval '1 millisecond' \
             FROM chosen c \
             WHERE e.id = c.id AND c.place <= CASE WHEN c.webhooks THEN $3 ELSE $2 END \
             RETURNING {EXECUTION_COLUMNS}, c.owner AS owner_key, c.webhooks"
        );
        sqlx::query_as::<_, Claim>(AssertSqlSafe(sql))
            .bind(now.into())
            .bind(i64::from(room.quick))
            .bind(i64::from(room.webhooks))
            .bind(i64::from(room.each_owner))
            .bind(&room.busy)
            .bind(worker_id)
            .bind(milliseconds(lease_duration)?)
            .fetch_all(&self.pool)
            .await
            .map_err(RepositoryError::from)
    }

    /// Checks claims right before their reminders are sent together and, in the same statement,
    /// makes them last one full lease from now. Returns the ones that may still be sent.
    ///
    /// # Errors
    ///
    /// Returns an input error for an invalid worker id or a database error.
    pub async fn renew_delivery_leases(
        &self,
        execution_ids: &[Uuid],
        worker_id: &str,
        lease_duration: Duration,
    ) -> Result<Vec<Uuid>, RepositoryError> {
        validate_worker_id(worker_id)?;
        if execution_ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "UPDATE executions e SET \
                 lease_expires_at = statement_timestamp() + $4 * interval '1 millisecond' \
             FROM schedules s \
             WHERE e.id = ANY($2) AND s.id = e.schedule_id AND {CLAIMABLE} AND {OWNER_IS_LIVE} \
               AND e.lease_owner = $3 AND e.lease_expires_at > statement_timestamp() \
             RETURNING e.id"
        );
        sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(None::<DateTime<Utc>>)
            .bind(execution_ids)
            .bind(worker_id)
            .bind(milliseconds(lease_duration)?)
            .fetch_all(&self.pool)
            .await
            .map_err(RepositoryError::from)
    }

    /// Checks a claim right before one single send and, in the same statement, makes it last
    /// one full lease from now. `None` means nothing may be sent: another worker has the
    /// claim, or the schedule, its owner or its retention window ended meanwhile.
    ///
    /// # Errors
    ///
    /// Returns an input error for an invalid worker id or a database error.
    pub async fn renew_delivery_lease(
        &self,
        execution_id: Uuid,
        worker_id: &str,
        now: impl Into<Option<DateTime<Utc>>>,
        lease_duration: Duration,
        destination_id: Option<Uuid>,
    ) -> Result<Option<RenewedLease>, RepositoryError> {
        validate_worker_id(worker_id)?;
        let sql = format!(
            "UPDATE executions e SET \
                 lease_expires_at = COALESCE($3, statement_timestamp()) + $4 * interval '1 millisecond' \
             FROM schedules s \
             WHERE e.id = $1 AND s.id = e.schedule_id AND e.status IN ('pending', 'retrying') \
               AND e.lease_owner = $2 AND e.lease_expires_at > COALESCE($3, statement_timestamp()) \
               AND s.deleted_at IS NULL \
               AND (s.purge_after IS NULL OR s.purge_after > COALESCE($3, statement_timestamp())) \
               AND {OWNER_IS_LIVE} \
             RETURNING COALESCE($3, clock_timestamp()) AS now, \
                 (SELECT w.status FROM execution_webhook_deliveries w \
                  WHERE w.execution_id = e.id AND w.destination_id = $5) AS answered"
        );
        sqlx::query_as::<_, RenewedLease>(AssertSqlSafe(sql))
            .bind(execution_id)
            .bind(worker_id)
            .bind(now.into())
            .bind(milliseconds(lease_duration)?)
            .bind(destination_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(RepositoryError::from)
    }

    /// The webhooks that already gave a final answer for this occurrence.
    ///
    /// # Errors
    ///
    /// Returns a database error.
    pub async fn webhook_answers(
        &self,
        execution_id: Uuid,
    ) -> Result<Vec<WebhookAnswer>, RepositoryError> {
        sqlx::query_as(
            "SELECT destination_id, status, reason FROM execution_webhook_deliveries \
             WHERE execution_id = $1 ORDER BY answered_at, destination_id",
        )
        .bind(execution_id)
        .fetch_all(&self.pool)
        .await
        .map_err(RepositoryError::from)
    }

    /// Saves one webhook's final answer the moment it is known. It does not ask who has the
    /// claim: the answer is a fact, and whoever tries again next must know it.
    ///
    /// # Errors
    ///
    /// Returns an input error for an unbounded reason or a database error.
    pub async fn record_webhook_answer(
        &self,
        execution_id: Uuid,
        destination_id: Uuid,
        rejected: Option<&str>,
    ) -> Result<(), RepositoryError> {
        validate_failure_reason(rejected.unwrap_or_default())?;
        sqlx::query(
            "INSERT INTO execution_webhook_deliveries (execution_id, destination_id, status, reason) \
             SELECT id, $2, $3, $4 FROM executions WHERE id = $1 \
             ON CONFLICT (execution_id, destination_id) DO UPDATE \
                 SET status = EXCLUDED.status, reason = EXCLUDED.reason, \
                     answered_at = EXCLUDED.answered_at \
                 WHERE execution_webhook_deliveries.status = 'rejected'",
        )
        .bind(execution_id)
        .bind(destination_id)
        .bind(if rejected.is_some() { "rejected" } else { "accepted" })
        .bind(rejected)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Saves Ting's answers the moment they are known, also without asking who has the claim.
    ///
    /// # Errors
    ///
    /// Returns a database error.
    pub async fn record_ting_answers(
        &self,
        answers: &[(Uuid, &str)],
    ) -> Result<(), RepositoryError> {
        if answers.is_empty() {
            return Ok(());
        }
        let (ids, statuses): (Vec<Uuid>, Vec<&str>) = answers.iter().copied().unzip();
        sqlx::query(
            "UPDATE executions e SET ting_status = a.status \
             FROM unnest($1::uuid[], $2::text[]) AS a(id, status) \
             WHERE e.id = a.id AND e.ting_status = 'pending'",
        )
        .bind(ids)
        .bind(statuses)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Gives a claim back at once, for another copy to take. A stopping worker uses this for
    /// what it has not sent; the try that did not finish is not counted.
    ///
    /// # Errors
    ///
    /// Returns an input error for an invalid worker id or a database error.
    pub async fn release_delivery(
        &self,
        execution_id: Uuid,
        worker_id: &str,
        now: impl Into<Option<DateTime<Utc>>>,
    ) -> Result<bool, RepositoryError> {
        validate_worker_id(worker_id)?;
        let result = sqlx::query(
            "UPDATE executions SET \
                 status = CASE WHEN attempt_count <= 1 THEN 'pending' ELSE 'retrying' END, \
                 attempted_at = CASE WHEN attempt_count <= 1 THEN NULL ELSE attempted_at END, \
                 attempt_count = GREATEST(attempt_count - 1, 0), \
                 next_attempt_at = COALESCE($3, statement_timestamp()), \
                 lease_owner = NULL, lease_expires_at = NULL \
             WHERE id = $1 AND lease_owner = $2 AND status IN ('pending', 'retrying')",
        )
        .bind(execution_id)
        .bind(worker_id)
        .bind(now.into())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Ends rounds of tries: saves what both channels answered, and whether the occurrence is done,
    /// tried again or given up. Returns the ones that were still this worker's; nothing is
    /// changed about the others.
    ///
    /// # Errors
    ///
    /// Returns invalid input for an unbounded reason or a zero wait, or a database error.
    pub async fn settle_deliveries(
        &self,
        worker_id: &str,
        now: impl Into<Option<DateTime<Utc>>>,
        settled: &[Settled],
    ) -> Result<Vec<Uuid>, RepositoryError> {
        validate_worker_id(worker_id)?;
        if settled.is_empty() {
            return Ok(Vec::new());
        }
        let mut statuses = Vec::with_capacity(settled.len());
        let mut receipts = Vec::with_capacity(settled.len());
        let mut waits = Vec::with_capacity(settled.len());
        let mut reasons = Vec::with_capacity(settled.len());
        for one in settled {
            let (status, receipt, wait, reason) = match &one.outcome {
                Outcome::Delivered(by_webhook) => (
                    "delivered",
                    by_webhook.then_some(one.execution_id),
                    None,
                    None,
                ),
                Outcome::Again(wait, reason) => {
                    ("retrying", None, Some(milliseconds(*wait)?), Some(reason))
                }
                Outcome::Failed(reason) => ("failed", None, None, Some(reason)),
            };
            if let Some(reason) = reason {
                validate_failure_reason(reason)?;
            }
            statuses.push(status);
            receipts.push(receipt);
            waits.push(wait);
            reasons.push(reason);
        }
        let sql = format!(
            "UPDATE executions e SET \
                 ting_status = o.ting, webhook_status = o.webhooks, status = o.status, \
                 delivered_at = CASE WHEN o.status = 'delivered' \
                     THEN COALESCE($1, statement_timestamp()) END, \
                 hook_event_id = o.receipt, failure_reason = o.reason, \
                 next_attempt_at = COALESCE($1, statement_timestamp()) + o.wait * interval '1 millisecond', \
                 lease_owner = NULL, lease_expires_at = NULL \
             FROM unnest($3::uuid[], $4::text[], $5::text[], $6::text[], $7::uuid[], $8::bigint[], $9::text[]) \
                 AS o(id, ting, webhooks, status, receipt, wait, reason), schedules s \
             WHERE e.id = o.id AND s.id = e.schedule_id AND {CLAIMABLE} AND {OWNER_IS_LIVE} \
               AND e.lease_owner = $2 AND e.lease_expires_at > COALESCE($1, statement_timestamp()) \
             RETURNING e.id"
        );
        let each =
            |field: fn(&Settled) -> &'static str| settled.iter().map(field).collect::<Vec<_>>();
        sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(now.into())
            .bind(worker_id)
            .bind(
                settled
                    .iter()
                    .map(|one| one.execution_id)
                    .collect::<Vec<_>>(),
            )
            .bind(each(|one| one.ting))
            .bind(each(|one| one.webhooks))
            .bind(statuses)
            .bind(receipts)
            .bind(waits)
            .bind(reasons)
            .fetch_all(&self.pool)
            .await
            .map_err(RepositoryError::from)
    }
}

fn validate_materialization(
    schedule: &ScheduleRow,
    worker_now: DateTime<Utc>,
    next_run_at: Option<DateTime<Utc>>,
) -> Result<(), RepositoryError> {
    if schedule.status != "active" || schedule.deleted_at.is_some() {
        return Err(RepositoryError::InvalidState);
    }
    if schedule.next_run_at.ok_or(RepositoryError::InvalidState)? > worker_now {
        return Err(RepositoryError::InvalidInput(
            "a future schedule cannot be materialized",
        ));
    }
    match schedule.schedule_kind.as_str() {
        "recurring" if next_run_at.is_none_or(|next| next > worker_now) => Ok(()),
        "recurring" => Err(RepositoryError::InvalidInput(
            "the next recurring occurrence must be after worker time",
        )),
        "one_time" if next_run_at.is_none() => Ok(()),
        "one_time" => Err(RepositoryError::InvalidInput(
            "a one-time materialization must clear next_run_at",
        )),
        _ => Err(RepositoryError::InvalidState),
    }
}
