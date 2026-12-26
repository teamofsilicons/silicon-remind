//! Limits that hold for all running copies together, counted in PostgreSQL.
//!
//! One row per limited account keeps the requests of the last minute in slots of ten seconds.
//! One statement counts and decides, and locks only that row, so copies cannot slip past each
//! other. The time is the database's. A request that cannot be counted fails like any other
//! database problem; it is never let through.

use sqlx::PgPool;

/// Counts one request in a bucket unless the last 60 seconds already hold the limit. Slots
/// older than the current one move back by the time that passed; the oldest slot, which is
/// only partly inside the 60 seconds, counts by that part. A refused request is not counted.
const ADMIT: &str = "\
    INSERT INTO request_counts AS r (bucket, slot, used) \
    VALUES ($1, floor(extract(epoch FROM statement_timestamp()) / 10)::bigint, '{1,0,0,0,0,0,0}') \
    ON CONFLICT (bucket) DO UPDATE SET \
        slot = GREATEST(r.slot, EXCLUDED.slot), \
        used = (SELECT array_agg(CASE WHEN c.n = 1 THEN c.used + 1 ELSE c.used END ORDER BY c.n) \
                FROM unnest(('{0,0,0,0,0,0,0}'::integer[] || r.used)\
                    [8 - LEAST(GREATEST(EXCLUDED.slot - r.slot, 0), 7)::integer \
                     : 14 - LEAST(GREATEST(EXCLUDED.slot - r.slot, 0), 7)::integer]\
                ) WITH ORDINALITY AS c(used, n)) \
    WHERE (SELECT sum(CASE WHEN c.n = 7 \
                      THEN ceil(c.used * (1 - extract(epoch FROM statement_timestamp()) / 10 % 1)) \
                      ELSE c.used END) \
           FROM unnest(('{0,0,0,0,0,0,0}'::integer[] || r.used)\
               [8 - LEAST(GREATEST(EXCLUDED.slot - r.slot, 0), 7)::integer \
                : 14 - LEAST(GREATEST(EXCLUDED.slot - r.slot, 0), 7)::integer]\
           ) WITH ORDINALITY AS c(used, n)) < $2";

/// Shared request counts over Remind's own database.
#[derive(Clone, Debug)]
pub struct SharedLimits {
    pool: PgPool,
}

impl SharedLimits {
    /// Counts in the database behind `pool`, which every copy has to share.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Counts one request of `bucket` and returns whether it stays within `limit` a minute.
    ///
    /// # Errors
    ///
    /// Returns a database error; the request is then neither counted nor allowed.
    pub async fn admit(&self, bucket: &str, limit: u32) -> Result<bool, sqlx::Error> {
        let counted = sqlx::query(ADMIT)
            .bind(bucket)
            .bind(i64::from(limit))
            .execute(&self.pool)
            .await?;
        Ok(counted.rows_affected() == 1)
    }
}

/// Removes counts that no limit looks at any more.
///
/// # Errors
///
/// Returns a database error.
pub async fn sweep(pool: &PgPool) -> Result<u64, sqlx::Error> {
    let removed = sqlx::query(
        "DELETE FROM request_counts \
         WHERE slot < floor(extract(epoch FROM statement_timestamp()) / 10)::bigint - 7",
    )
    .execute(pool)
    .await?;
    Ok(removed.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn copies() -> anyhow::Result<(crate::test_support::TestPostgres, PgPool, PgPool)> {
        let database = crate::test_support::TestPostgres::start().await?;
        let first = database.pool(5).await?;
        crate::infrastructure::postgres::migrate(&first).await?;
        let second = database.pool(5).await?;
        Ok((database, first, second))
    }

    /// Makes the counts of a bucket look `seconds` older.
    async fn age(pool: &PgPool, seconds: i64) -> anyhow::Result<()> {
        sqlx::query("UPDATE request_counts SET slot = slot - $1 / 10")
            .bind(seconds)
            .execute(pool)
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn two_copies_share_one_limit_without_blocking_another_account() -> anyhow::Result<()> {
        let (_database, first, second) = copies().await?;
        let copies = [
            SharedLimits::new(first.clone()),
            SharedLimits::new(second.clone()),
        ];
        let mut requests = tokio::task::JoinSet::new();
        for number in 0..320 {
            let copy = copies[number % 2].clone();
            requests.spawn(async move { copy.admit("account:Ada", 300).await });
        }
        let mut allowed = 0;
        while let Some(result) = requests.join_next().await {
            allowed += i32::from(result??);
        }
        assert_eq!(
            allowed, 300,
            "exactly the limit, at the same time, over two copies"
        );
        for copy in &copies {
            assert!(!copy.admit("account:Ada", 300).await?);
            assert!(copy.admit("account:Ian", 300).await?);
        }
        Ok(())
    }

    #[tokio::test]
    async fn the_minute_slides_and_old_counts_are_removed() -> anyhow::Result<()> {
        let (_database, pool, _) = copies().await?;
        let limits = SharedLimits::new(pool.clone());
        for _ in 0..10 {
            assert!(limits.admit("proofs", 10).await?);
        }
        age(&pool, 50).await?;
        assert!(
            !limits.admit("proofs", 10).await?,
            "still inside the minute"
        );
        assert_eq!(sweep(&pool).await?, 0);
        age(&pool, 20).await?;
        for _ in 0..10 {
            assert!(
                limits.admit("proofs", 10).await?,
                "a minute later all is free"
            );
        }
        assert!(!limits.admit("proofs", 10).await?);
        age(&pool, 100).await?;
        assert_eq!(sweep(&pool).await?, 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_request_that_cannot_be_counted_is_an_error() -> anyhow::Result<()> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(200))
            .connect_lazy("postgres://remind@127.0.0.1:9/remind")?;
        assert!(
            SharedLimits::new(pool)
                .admit("account:Ada", 300)
                .await
                .is_err()
        );
        Ok(())
    }
}
