//! Due-schedule materialization and lease-based webhook delivery state.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Postgres, Transaction};
use uuid::Uuid;

use crate::domain::ARCHIVE_RETENTION_DAYS;

use super::{
    EXECUTION_COLUMNS, EXECUTION_RETURNING_COLUMNS, OWNER_IS_LIVE, PostgresRepository,
    SCHEDULE_COLUMNS, append_audit, milliseconds, validate_failure_reason, validate_worker_id,
    validate_worker_limit,
};
use crate::infrastructure::postgres::{
    error::RepositoryError,
    models::{ActorType, AuditContext, DueMaterialization, ExecutionRow, ScheduleRow},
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

#[derive(Clone, Copy, Debug)]
struct MaterializationGeneration {
    scheduled_for: DateTime<Utc>,
    schedule_version: i64,
    schedule_kind: &'static str,
    last_of_recurring: bool,
}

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
    /// [`Self::materialize_locked_occurrence`] for every row, then commits the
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

    /// Materializes one occurrence of a schedule locked by
    /// [`Self::lock_due_schedules`] and advances the schedule atomically.
    ///
    /// For recurring schedules `next_run_at` must be the first occurrence
    /// strictly after `worker_now`, or `None` when there is none: then the schedule is paused. For
    /// one-time schedules it must be `None`.
    ///
    /// An occurrence that exists already is not created again. That happens when its schedule was
    /// edited in the same moment in which it came due.
    ///
    /// # Errors
    ///
    /// Returns invalid input/state when the row is no longer due or the
    /// advancement violates the schedule kind, and a database error otherwise.
    pub async fn materialize_locked_occurrence(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        schedule: &ScheduleRow,
        execution_id: Uuid,
        worker_now: DateTime<Utc>,
        next_run_at: Option<DateTime<Utc>>,
        audit: &AuditContext,
    ) -> Result<DueMaterialization, RepositoryError> {
        let generation = materialization_generation(schedule, worker_now, next_run_at)?;
        let insert_sql = format!(
            "INSERT INTO executions (\
                 id, schedule_id, org_id, silicon_id, schedule_version, \
                 schedule_kind, scheduled_for, reminder_text, timezone, \
                 status, next_attempt_at\
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'pending', $10) \
             ON CONFLICT (schedule_id, scheduled_for) DO NOTHING \
             RETURNING {EXECUTION_RETURNING_COLUMNS}"
        );
        let inserted_row = sqlx::query_as::<_, ExecutionRow>(AssertSqlSafe(insert_sql))
            .bind(execution_id)
            .bind(schedule.id)
            .bind(&schedule.org_id)
            .bind(&schedule.silicon_id)
            .bind(generation.schedule_version)
            .bind(generation.schedule_kind)
            .bind(generation.scheduled_for)
            .bind(&schedule.text)
            .bind(&schedule.timezone)
            .bind(worker_now)
            .fetch_optional(&mut **transaction)
            .await?;
        let inserted = inserted_row.is_some();
        let execution = if let Some(row) = inserted_row {
            row
        } else {
            let select_sql = format!(
                "SELECT {EXECUTION_COLUMNS} FROM executions e \
                 WHERE e.schedule_id = $1 AND e.scheduled_for = $2"
            );
            sqlx::query_as::<_, ExecutionRow>(AssertSqlSafe(select_sql))
                .bind(schedule.id)
                .bind(generation.scheduled_for)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(RepositoryError::InvalidState)?
        };
        let advanced_version = sqlx::query_scalar::<_, i64>(
            "UPDATE schedules SET \
                 next_run_at = $1, \
                 status = CASE WHEN schedule_kind = 'one_time' THEN 'completed' \
                               WHEN $1::timestamptz IS NULL THEN 'paused' ELSE status END, \
                 completed_at = CASE WHEN schedule_kind = 'one_time' THEN $2 \
                                     ELSE completed_at END, \
                 version = version + 1 \
             WHERE id = $3 AND owner_principal_id = $4 \
               AND status = 'active' AND deleted_at IS NULL \
               AND next_run_at IS NOT DISTINCT FROM $5 AND version = $6 \
             RETURNING version",
        )
        .bind(next_run_at)
        .bind(worker_now)
        .bind(schedule.id)
        .bind(schedule.owner_principal_id)
        .bind(generation.scheduled_for)
        .bind(schedule.version)
        .fetch_optional(&mut **transaction)
        .await?;
        if advanced_version != Some(generation.schedule_version) {
            return Err(RepositoryError::InvalidState);
        }
        append_materialization_audits(
            transaction,
            schedule,
            &execution,
            generation,
            worker_now,
            inserted,
            audit,
        )
        .await?;
        Ok(DueMaterialization {
            execution,
            inserted,
        })
    }

    /// Acquires bounded delivery leases with `FOR UPDATE SKIP LOCKED`. Expired
    /// leases are reclaimable; archived schedules and owners who may no longer
    /// receive reminders are excluded.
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
        limit: u32,
    ) -> Result<Vec<ExecutionRow>, RepositoryError> {
        validate_worker_id(worker_id)?;
        validate_worker_limit(limit)?;
        let lease = milliseconds(lease_duration)?;
        let mut transaction = self.pool.begin().await?;
        let sql = format!(
            "WITH candidates AS (\
                 SELECT e.id FROM executions e \
                 JOIN schedules s ON s.id = e.schedule_id \
                 WHERE e.status IN ('pending', 'retrying') \
                   AND e.next_attempt_at <= COALESCE($1, statement_timestamp()) \
                   AND (e.lease_expires_at IS NULL OR e.lease_expires_at <= COALESCE($1, statement_timestamp())) \
                   AND s.deleted_at IS NULL \
                   AND (s.purge_after IS NULL OR s.purge_after > COALESCE($1, statement_timestamp())) \
                   AND {OWNER_IS_LIVE} \
                 ORDER BY e.next_attempt_at, e.id \
                 FOR UPDATE OF e SKIP LOCKED \
                 LIMIT $2\
             ) \
             UPDATE executions e SET \
                 status = CASE WHEN e.attempt_count = 0 THEN 'pending' ELSE 'retrying' END, \
                 ting_status = CASE WHEN e.ting_status = 'untracked' THEN 'pending' ELSE e.ting_status END, \
                 webhook_status = CASE WHEN e.webhook_status = 'untracked' THEN 'pending' ELSE e.webhook_status END, \
                 attempt_count = e.attempt_count + 1, \
                 attempted_at = COALESCE($1, statement_timestamp()), lease_owner = $3, \
                 lease_expires_at = COALESCE($1, statement_timestamp()) + $4 * interval '1 millisecond' \
             FROM candidates c WHERE e.id = c.id \
             RETURNING {EXECUTION_COLUMNS}"
        );
        let rows = sqlx::query_as::<_, ExecutionRow>(AssertSqlSafe(sql))
            .bind(now.into())
            .bind(i64::from(limit))
            .bind(worker_id)
            .bind(lease)
            .fetch_all(&mut *transaction)
            .await?;
        let audit = system_audit(worker_id);
        for row in &rows {
            append_audit(
                &mut transaction,
                row.org_id.as_deref(),
                &audit,
                "execution.delivery_claimed",
                "execution",
                Some(row.id.to_string()),
                json!({
                    "attempt_count": row.attempt_count,
                    "lease_expires_at": row.lease_expires_at,
                }),
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(rows)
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

    /// Saves Ting's answer the moment it is known, also without asking who has the claim.
    ///
    /// # Errors
    ///
    /// Returns a database error.
    pub async fn record_ting_answer(
        &self,
        execution_id: Uuid,
        status: &str,
    ) -> Result<(), RepositoryError> {
        sqlx::query(
            "UPDATE executions SET ting_status = $2 WHERE id = $1 AND ting_status = 'pending'",
        )
        .bind(execution_id)
        .bind(status)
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

    /// The owner storage key of the schedule behind an execution.
    ///
    /// # Errors
    ///
    /// Returns not found for an unknown execution or a database error.
    pub async fn execution_owner_key(&self, execution_id: Uuid) -> Result<Uuid, RepositoryError> {
        sqlx::query_scalar(
            "SELECT s.owner_principal_id FROM executions e \
             JOIN schedules s ON s.id = e.schedule_id WHERE e.id = $1",
        )
        .bind(execution_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(RepositoryError::NotFound)
    }

    /// Save both channel outcomes before scheduling another attempt. The execution's lease
    /// fences stale workers, and each receiver also gets a stable occurrence key.
    pub(crate) async fn record_channels(
        &self,
        execution_id: Uuid,
        worker: &str,
        ting: &str,
        hooks: &str,
        now: impl Into<Option<DateTime<Utc>>>,
    ) -> Result<(), RepositoryError> {
        let result = sqlx::query("UPDATE executions SET ting_status=$3, webhook_status=$4 WHERE id=$1 AND lease_owner=$2 AND lease_expires_at>COALESCE($5, statement_timestamp()) AND status IN ('pending','retrying')")
            .bind(execution_id).bind(worker).bind(ting).bind(hooks).bind(now.into()).execute(&self.pool).await?;
        if result.rows_affected() != 1 {
            return Err(RepositoryError::LeaseLost);
        }
        Ok(())
    }

    /// Marks a leased execution delivered after a validated `2xx`. The historical
    /// `hook_event_id` column stores the receipt.
    ///
    /// # Errors
    ///
    /// Returns lease lost when this worker no longer owns a live claim, or a
    /// database error.
    pub async fn mark_delivery_succeeded(
        &self,
        execution_id: Uuid,
        worker_id: &str,
        hook_event_id: Option<Uuid>,
        accepted_at: impl Into<Option<DateTime<Utc>>>,
    ) -> Result<ExecutionRow, RepositoryError> {
        validate_worker_id(worker_id)?;
        let accepted_at = accepted_at.into();
        let mut transaction = self.pool.begin().await?;
        lock_live_delivery_schedule(&mut transaction, execution_id, accepted_at).await?;
        let sql = format!(
            "UPDATE executions e SET \
                 status = 'delivered', delivered_at = COALESCE($1, statement_timestamp()), hook_event_id = $2, \
                 next_attempt_at = NULL, failure_reason = NULL, \
                 lease_owner = NULL, lease_expires_at = NULL \
             WHERE e.id = $3 AND e.status IN ('pending', 'retrying') \
               AND e.lease_owner = $4 AND e.lease_expires_at > COALESCE($1, statement_timestamp()) \
               AND EXISTS (SELECT 1 FROM schedules s WHERE s.id = e.schedule_id \
                   AND s.deleted_at IS NULL AND (s.purge_after IS NULL OR s.purge_after > COALESCE($1, statement_timestamp()))) \
             RETURNING {EXECUTION_COLUMNS}"
        );
        let execution = sqlx::query_as::<_, ExecutionRow>(AssertSqlSafe(sql))
            .bind(accepted_at)
            .bind(hook_event_id)
            .bind(execution_id)
            .bind(worker_id)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(RepositoryError::LeaseLost)?;
        append_worker_execution_audit(
            &mut transaction,
            &execution,
            worker_id,
            "execution.delivered",
            json!({
                "attempt_count": execution.attempt_count,
                "hook_event_id": hook_event_id,
            }),
        )
        .await?;
        transaction.commit().await?;
        Ok(execution)
    }

    /// Releases a live delivery lease into the retry queue.
    ///
    /// # Errors
    ///
    /// Returns invalid input for an unbounded reason or a zero wait,
    /// lease lost for a stale owner, or a database error.
    pub async fn mark_delivery_retrying(
        &self,
        execution_id: Uuid,
        worker_id: &str,
        failed_at: impl Into<Option<DateTime<Utc>>>,
        retry_after: Duration,
        failure_reason: &str,
    ) -> Result<ExecutionRow, RepositoryError> {
        validate_worker_id(worker_id)?;
        validate_failure_reason(failure_reason)?;
        let retry_after = milliseconds(retry_after)?;
        let failed_at = failed_at.into();
        let mut transaction = self.pool.begin().await?;
        lock_live_delivery_schedule(&mut transaction, execution_id, failed_at).await?;
        let sql = format!(
            "UPDATE executions e SET \
                 status = 'retrying', failure_reason = $2, \
                 next_attempt_at = COALESCE($5, statement_timestamp()) + $1 * interval '1 millisecond', \
                 lease_owner = NULL, lease_expires_at = NULL \
             WHERE e.id = $3 AND e.status IN ('pending', 'retrying') \
               AND e.lease_owner = $4 AND e.lease_expires_at > COALESCE($5, statement_timestamp()) \
               AND EXISTS (SELECT 1 FROM schedules s WHERE s.id = e.schedule_id \
                   AND s.deleted_at IS NULL AND (s.purge_after IS NULL OR s.purge_after > COALESCE($5, statement_timestamp()))) \
             RETURNING {EXECUTION_COLUMNS}"
        );
        let execution = sqlx::query_as::<_, ExecutionRow>(AssertSqlSafe(sql))
            .bind(retry_after)
            .bind(failure_reason)
            .bind(execution_id)
            .bind(worker_id)
            .bind(failed_at)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(RepositoryError::LeaseLost)?;
        append_worker_execution_audit(
            &mut transaction,
            &execution,
            worker_id,
            "execution.delivery_retry_scheduled",
            json!({
                "attempt_count": execution.attempt_count,
                "next_attempt_at": execution.next_attempt_at,
            }),
        )
        .await?;
        transaction.commit().await?;
        Ok(execution)
    }

    /// Marks a live delivery lease terminally failed.
    ///
    /// # Errors
    ///
    /// Returns invalid input for an unbounded reason, lease lost for a stale
    /// owner, or a database error.
    pub async fn mark_delivery_failed(
        &self,
        execution_id: Uuid,
        worker_id: &str,
        failed_at: impl Into<Option<DateTime<Utc>>>,
        failure_reason: &str,
    ) -> Result<ExecutionRow, RepositoryError> {
        validate_worker_id(worker_id)?;
        validate_failure_reason(failure_reason)?;
        let failed_at = failed_at.into();
        let mut transaction = self.pool.begin().await?;
        lock_live_delivery_schedule(&mut transaction, execution_id, failed_at).await?;
        let sql = format!(
            "UPDATE executions e SET \
                 status = 'failed', next_attempt_at = NULL, failure_reason = $1, \
                 lease_owner = NULL, lease_expires_at = NULL \
             WHERE e.id = $2 AND e.status IN ('pending', 'retrying') \
               AND e.lease_owner = $3 AND e.lease_expires_at > COALESCE($4, statement_timestamp()) \
               AND EXISTS (SELECT 1 FROM schedules s WHERE s.id = e.schedule_id \
                   AND s.deleted_at IS NULL AND (s.purge_after IS NULL OR s.purge_after > COALESCE($4, statement_timestamp()))) \
             RETURNING {EXECUTION_COLUMNS}"
        );
        let execution = sqlx::query_as::<_, ExecutionRow>(AssertSqlSafe(sql))
            .bind(failure_reason)
            .bind(execution_id)
            .bind(worker_id)
            .bind(failed_at)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(RepositoryError::LeaseLost)?;
        append_worker_execution_audit(
            &mut transaction,
            &execution,
            worker_id,
            "execution.delivery_failed",
            json!({ "attempt_count": execution.attempt_count }),
        )
        .await?;
        transaction.commit().await?;
        Ok(execution)
    }
}

fn system_audit(worker_id: &str) -> AuditContext {
    AuditContext {
        actor_type: ActorType::System,
        actor_id: worker_id.to_owned(),
        request_id: None,
    }
}

async fn append_materialization_audits(
    transaction: &mut Transaction<'_, Postgres>,
    schedule: &ScheduleRow,
    execution: &ExecutionRow,
    generation: MaterializationGeneration,
    worker_now: DateTime<Utc>,
    inserted: bool,
    audit: &AuditContext,
) -> Result<(), RepositoryError> {
    if inserted {
        append_audit(
            transaction,
            schedule.org_id.as_deref(),
            audit,
            "execution.materialized",
            "execution",
            Some(execution.id.to_string()),
            json!({
                "schedule_id": schedule.id,
                "schedule_version": generation.schedule_version,
                "schedule_kind": generation.schedule_kind,
                "scheduled_for": generation.scheduled_for,
                "coalesced": schedule.schedule_kind == "recurring"
                    && generation.scheduled_for < worker_now,
            }),
        )
        .await?;
    }
    if generation.last_of_recurring {
        append_audit(
            transaction,
            schedule.org_id.as_deref(),
            audit,
            "schedule.status_changed",
            "schedule",
            Some(schedule.id.to_string()),
            json!({"status": "paused", "reason": "no_next_time", "execution_id": execution.id}),
        )
        .await?;
    }
    if generation.schedule_kind == "one_time" {
        append_audit(
            transaction,
            schedule.org_id.as_deref(),
            audit,
            "schedule.archived",
            "schedule",
            Some(schedule.id.to_string()),
            json!({
                "execution_id": execution.id,
                "reason": "one_time_triggered",
                "retention_days": ARCHIVE_RETENTION_DAYS,
                "scheduled_for": generation.scheduled_for,
            }),
        )
        .await?;
    }
    Ok(())
}

fn materialization_generation(
    schedule: &ScheduleRow,
    worker_now: DateTime<Utc>,
    next_run_at: Option<DateTime<Utc>>,
) -> Result<MaterializationGeneration, RepositoryError> {
    if schedule.status != "active" || schedule.deleted_at.is_some() {
        return Err(RepositoryError::InvalidState);
    }
    let scheduled_for = schedule.next_run_at.ok_or(RepositoryError::InvalidState)?;
    if scheduled_for > worker_now {
        return Err(RepositoryError::InvalidInput(
            "a future schedule cannot be materialized",
        ));
    }
    let schedule_kind = match schedule.schedule_kind.as_str() {
        "recurring" => {
            if next_run_at.is_some_and(|next| next <= worker_now) {
                return Err(RepositoryError::InvalidInput(
                    "the next recurring occurrence must be after worker time",
                ));
            }
            "recurring"
        }
        "one_time" if next_run_at.is_none() => "one_time",
        "one_time" => {
            return Err(RepositoryError::InvalidInput(
                "a one-time materialization must clear next_run_at",
            ));
        }
        _ => return Err(RepositoryError::InvalidState),
    };
    let schedule_version = schedule
        .version
        .checked_add(1)
        .ok_or(RepositoryError::InvalidState)?;
    Ok(MaterializationGeneration {
        scheduled_for,
        schedule_version,
        schedule_kind,
        last_of_recurring: schedule_kind == "recurring" && next_run_at.is_none(),
    })
}

async fn lock_live_delivery_schedule(
    transaction: &mut Transaction<'_, Postgres>,
    execution_id: Uuid,
    now: Option<DateTime<Utc>>,
) -> Result<(), RepositoryError> {
    let sql = format!(
        "SELECT s.id FROM schedules s JOIN executions e ON e.schedule_id = s.id \
         WHERE e.id = $1 AND s.deleted_at IS NULL \
           AND (s.purge_after IS NULL OR s.purge_after > COALESCE($2, statement_timestamp())) \
           AND {OWNER_IS_LIVE} \
         FOR UPDATE OF s"
    );
    let schedule_id = sqlx::query_scalar::<_, Uuid>(AssertSqlSafe(sql))
        .bind(execution_id)
        .bind(now)
        .fetch_optional(&mut **transaction)
        .await?;
    if schedule_id.is_none() {
        return Err(RepositoryError::LeaseLost);
    }
    Ok(())
}

async fn append_worker_execution_audit(
    transaction: &mut Transaction<'_, Postgres>,
    execution: &ExecutionRow,
    worker_id: &str,
    action: &str,
    metadata: Value,
) -> Result<(), RepositoryError> {
    append_audit(
        transaction,
        execution.org_id.as_deref(),
        &system_audit(worker_id),
        action,
        "execution",
        Some(execution.id.to_string()),
        metadata,
    )
    .await
}
