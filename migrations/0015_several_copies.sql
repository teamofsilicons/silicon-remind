-- What several running copies of the API and the worker have to share.
-- Only adds things: 0.7.2 keeps working next to this and simply does not use it.

-- What one webhook answered for one occurrence, saved as soon as it answered. A retry goes
-- only to webhooks without a row here. An occurrence from before this table has no rows, so
-- its next try goes to all of its webhooks once more, as it always did.
-- No reference to hook_destinations: what was already answered stays true after a webhook is removed.
CREATE TABLE execution_webhook_deliveries (
    execution_id uuid NOT NULL REFERENCES executions (id) ON DELETE CASCADE,
    destination_id uuid NOT NULL,
    status text NOT NULL CHECK (status IN ('accepted', 'rejected')),
    reason text CHECK (reason IS NULL OR octet_length(reason) <= 4096),
    answered_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    PRIMARY KEY (execution_id, destination_id)
);

-- Requests counted for all copies together: one row per limited account (or per total), with the
-- counts of the last seven slots of ten seconds, newest first. UNLOGGED: a database crash empties
-- it, which only forgives the requests of the last minute.
CREATE UNLOGGED TABLE request_counts (
    bucket text PRIMARY KEY CHECK (length(bucket) BETWEEN 1 AND 128),
    slot bigint NOT NULL,
    used integer[] NOT NULL CHECK (array_length(used, 1) = 7)
) WITH (fillfactor = 50);

-- One copy at a time asks Silicon Accounts again about a stale account.
ALTER TABLE accounts ADD COLUMN refresh_claimed_until timestamptz;
