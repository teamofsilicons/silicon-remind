-- Tells the workers when a reminder or a delivery is due, so that they can sleep until then instead of looking twice a
-- second. The message is that time in seconds since 1970. A worker that misses one still looks once a minute.
-- Only adds things: the version before keeps working next to this and simply does not listen.
CREATE FUNCTION remind_wake_worker()
RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    IF TG_TABLE_NAME = 'schedules' THEN
        PERFORM pg_notify('remind_due', extract(epoch FROM NEW.next_run_at)::text);
    ELSE
        PERFORM pg_notify('remind_due', extract(epoch FROM NEW.next_attempt_at)::text);
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER schedules_wake_on_insert
AFTER INSERT ON schedules
FOR EACH ROW
WHEN (NEW.status = 'active' AND NEW.deleted_at IS NULL AND NEW.next_run_at IS NOT NULL)
EXECUTE FUNCTION remind_wake_worker();

CREATE TRIGGER schedules_wake_on_change
AFTER UPDATE OF next_run_at, status, deleted_at ON schedules
FOR EACH ROW
WHEN (NEW.status = 'active' AND NEW.deleted_at IS NULL AND NEW.next_run_at IS NOT NULL
      AND (OLD.next_run_at, OLD.status, OLD.deleted_at) IS DISTINCT FROM (NEW.next_run_at, NEW.status, NEW.deleted_at))
EXECUTE FUNCTION remind_wake_worker();

CREATE TRIGGER executions_wake_on_insert
AFTER INSERT ON executions
FOR EACH ROW
WHEN (NEW.next_attempt_at IS NOT NULL)
EXECUTE FUNCTION remind_wake_worker();

-- A claim that ended without a result, or a retry moved forward: the next try may be anybody's.
CREATE TRIGGER executions_wake_on_release
AFTER UPDATE OF lease_owner, next_attempt_at ON executions
FOR EACH ROW
WHEN (NEW.lease_owner IS NULL AND NEW.next_attempt_at IS NOT NULL
      AND (OLD.lease_owner IS NOT NULL OR NEW.next_attempt_at IS DISTINCT FROM OLD.next_attempt_at))
EXECUTE FUNCTION remind_wake_worker();

-- When the first claim runs out. There are only as many claims as deliveries under way.
CREATE INDEX executions_claims_idx ON executions (lease_expires_at) WHERE lease_expires_at IS NOT NULL;
