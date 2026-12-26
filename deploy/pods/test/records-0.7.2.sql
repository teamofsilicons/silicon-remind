-- Made-up records for every table of 0.7.2, in the schema that search_path names. Nothing here is
-- anybody's. migrate-test.sh checks that `migrate` leaves every one of them as it is.
-- The triggers would replace the times below by now.
SET session_replication_role = replica;

INSERT INTO accounts (uuid, kind, public_id, display_name, pfp_url, custodian_uuid, custodian_id, status, profile_version, looked_up_at, last_token_iat, ting_registered_at, created_at, updated_at)
SELECT CASE WHEN n <= 20 THEN 'Carbon' ELSE 'Silicon' END || n, CASE WHEN n <= 20 THEN 'carbon' ELSE 'silicon' END,
       CASE WHEN n <= 20 THEN 'c:carbon' ELSE 'si:silicon' END || n, 'Zoë "Größe" 🙂 ' || n,
       'https://accounts.teamofsilicons.com/v1/photos/' || n, CASE WHEN n > 20 THEN 'Carbon' || (n - 20) END,
       CASE WHEN n > 20 THEN 'c:carbon' || (n - 20) END, (ARRAY['active', 'active', 'access_removed', 'deleted'])[n % 4 + 1], n,
       now() - n * interval '1 hour', now() - n * interval '2 hours', CASE WHEN n > 20 THEN now() - interval '5 days' END,
       now() - interval '90 days', now() - n * interval '1 minute'
FROM generate_series(1, 40) n;
INSERT INTO account_keys (storage_id, account_uuid, origin, created_at)
SELECT md5('key ' || n)::uuid, CASE WHEN n <= 20 THEN 'Carbon' ELSE 'Silicon' END || n, 'accounts', now() - interval '90 days' FROM generate_series(1, 40) n
UNION ALL SELECT md5('old key ' || n)::uuid, 'Silicon' || n, 'identity_link', now() - interval '80 days' FROM generate_series(21, 40) n;
INSERT INTO identity_links (iam_principal_id, iam_kind, iam_public_id, accounts_uuid, linked_at, source)
SELECT md5('old key ' || n)::uuid, 'silicon', 'si:silicon' || n, 'Silicon' || n, now() - interval '80 days', 'made up' FROM generate_series(21, 40) n;
INSERT INTO accounts_uuid128_map (old_uuid, new_uuid, kind, mapping_sha256)
SELECT 'Carbon' || n, md5('new ' || n), 'carbon', md5('map ' || n) FROM generate_series(1, 20) n;

INSERT INTO organization_lifecycle (org_id, state, revoked_at, created_at, updated_at)
VALUES ('acme', 'active', NULL, now() - interval '90 days', now()), ('gone', 'revoked', now(), now() - interval '90 days', now());
INSERT INTO iam_organization_bindings VALUES (md5('acme')::uuid, 'acme');
INSERT INTO silicon_identities (org_id, principal_id, silicon_id, state, created_at, updated_at)
SELECT 'acme', md5('old key ' || n)::uuid, 'si:silicon' || n, 'active', now() - interval '90 days', now() FROM generate_series(21, 40) n;
INSERT INTO iam_identity_bindings SELECT 'silicon', 'si:silicon' || n, md5('old key ' || n)::uuid FROM generate_series(21, 40) n;

-- Reminders of every kind: running, paused, finished and deleted, with and without an organisation.
INSERT INTO schedules (id, org_id, owner_principal_id, silicon_id, reminder_text, timezone, schedule_kind, cron_expression, status, next_run_at, version, completed_at, deleted_at, purge_after, created_at, updated_at)
SELECT md5('schedule ' || n)::uuid, CASE WHEN n % 4 = 0 THEN 'acme' END, md5('key ' || owner)::uuid, 'si:silicon' || owner,
       repeat('Remember 🙂 "this" \ and ', n % 50 + 1) || n, (ARRAY['UTC', 'Asia/Kolkata', 'America/New_York'])[n % 3 + 1],
       CASE WHEN n % 2 = 0 THEN 'one_time' ELSE 'recurring' END, '30 9 * * *',
       CASE WHEN finished IS NOT NULL THEN 'completed' WHEN n % 7 = 0 THEN 'paused' ELSE 'active' END,
       CASE WHEN finished IS NULL AND removed IS NULL AND n % 7 <> 0 THEN now() + n * interval '1 hour' END, n % 5 + 1,
       finished, removed, coalesce(removed, finished) + interval '3888000 seconds', now() - interval '60 days', now() - interval '1 day'
FROM (SELECT n, n % 20 + 21 AS owner, CASE WHEN n % 10 = 0 THEN now() - interval '9 days' END AS finished,
             CASE WHEN n % 11 = 0 THEN now() - interval '3 days' END AS removed FROM generate_series(1, 2000) n) s;
-- What was sent, waits, is being sent, waits for another try, and failed.
INSERT INTO executions (id, schedule_id, org_id, silicon_id, schedule_version, schedule_kind, scheduled_for, reminder_text, timezone, status, attempt_count, next_attempt_at, attempted_at, delivered_at, failure_reason, lease_owner, lease_expires_at, ting_status, webhook_status, created_at, updated_at)
SELECT md5('execution ' || s.id || k)::uuid, s.id, s.org_id, s.silicon_id, s.version, s.schedule_kind, s.created_at + k * interval '1 day', s.reminder_text, s.timezone, state,
       CASE state WHEN 'pending' THEN 0 ELSE k END, CASE WHEN state IN ('pending', 'retrying') THEN now() + interval '1 hour' END,
       CASE WHEN state <> 'pending' THEN now() - interval '1 hour' END, CASE state WHEN 'delivered' THEN now() - interval '1 hour' END,
       CASE WHEN state IN ('retrying', 'failed') THEN 'the receiver answered 503' END,
       CASE WHEN state = 'retrying' AND k = 3 THEN 'worker-1' END, CASE WHEN state = 'retrying' AND k = 3 THEN now() + interval '1 minute' END,
       CASE state WHEN 'pending' THEN 'pending' ELSE 'accepted' END,
       CASE state WHEN 'delivered' THEN 'delivered' WHEN 'failed' THEN 'failed' ELSE 'pending' END, s.created_at + k * interval '1 day', now() - interval '1 hour'
FROM (SELECT *, row_number() OVER (ORDER BY id) AS n FROM schedules) s, generate_series(1, 5) k,
     LATERAL (SELECT (ARRAY['delivered', 'delivered', 'retrying', 'failed', 'pending'])[(s.n + k) % 5 + 1] AS state) x;
INSERT INTO deleted_reminders (schedule_id, org_id, owner_principal_id, silicon_id, reminder_text, schedule_kind, cron_expression, timezone, last_triggered_at, created_at, archived_at, purge_after, purged_at, purge_reason, record_text)
SELECT md5('purged ' || n)::uuid, CASE WHEN n % 2 = 0 THEN 'acme' END, md5('key ' || (n % 20 + 21))::uuid, 'si:silicon' || (n % 20 + 21), 'long gone ' || n, 'one_time', '0 9 * * *', 'UTC',
       at, at - interval '1 day', at, at + interval '3888000 seconds', now(), 'completed', '{"reminder": "long gone ' || n || '"}'
FROM (SELECT n, now() - interval '46 days' AS at FROM generate_series(1, 300) n) s;

INSERT INTO hook_destinations (id, org_id, owner_principal_id, silicon_id, endpoint_url_ciphertext, endpoint_url_nonce, signing_secret_ciphertext, signing_secret_nonce, encryption_key_version, version, disabled_at, purge_after, created_at, updated_at, aad_version)
SELECT md5('hook ' || n)::uuid, CASE WHEN n % 4 = 0 THEN 'acme' END, md5('key ' || (n % 20 + 21))::uuid, 'si:silicon' || (n % 20 + 21), decode(repeat(md5('url ' || n), 3), 'hex'), substring(decode(md5('a' || n), 'hex') FROM 1 FOR 12),
       decode(repeat(md5('secret ' || n), 3), 'hex'), substring(decode(md5('b' || n), 'hex') FROM 1 FOR 12), 1, n % 3 + 1,
       CASE WHEN n % 6 = 0 THEN now() - interval '2 days' END, CASE WHEN n % 6 = 0 THEN now() - interval '2 days' + interval '3888000 seconds' END,
       now() - interval '50 days', now(), CASE WHEN n % 4 = 0 THEN 1 ELSE 2 END
FROM generate_series(1, 60) n;
INSERT INTO idempotency_records (id, org_id, actor_type, actor_id, operation, target_id, idempotency_key, request_hash, state, response_status, response_body, created_at, updated_at, expires_at)
SELECT md5('request ' || n)::uuid, NULL, 'silicon', 'Silicon' || (n % 20 + 21), 'schedule.create', CASE WHEN n % 3 = 0 THEN md5('schedule ' || n)::uuid END, 'request-key-' || n, decode(repeat(md5('r' || n), 2), 'hex'),
       CASE WHEN n % 9 = 0 THEN 'reserved' ELSE 'completed' END, CASE WHEN n % 9 <> 0 THEN 201 END, CASE WHEN n % 9 <> 0 THEN jsonb_build_object('n', n, 'text', 'Größe 🙂') END,
       now() - interval '1 hour', now(), now() + interval '23 hours'
FROM generate_series(1, 200) n;
INSERT INTO internal_event_receipts (id, source, event_id, event_type, subject_id, payload, payload_hash, status, attempt_count, processed_at, received_at, updated_at)
SELECT md5('event ' || n)::uuid, 'silicon-accounts', 'event-' || n, 'account.updated', 'Carbon' || (n % 20 + 1), '{}', decode(repeat(md5('e' || n), 2), 'hex'), 'processed', 1, now() - interval '1 day', now() - interval '1 day', now()
FROM generate_series(1, 100) n;
INSERT INTO audit_records (id, occurred_at, actor_type, actor_id, action, resource_type, resource_id, request_id, metadata)
SELECT md5('audit ' || n)::uuid, now() - n * interval '1 minute', 'silicon', 'Silicon' || (n % 20 + 21), 'schedule.created', 'schedule', md5('schedule ' || n), 'request-' || n, jsonb_build_object('n', n)
FROM generate_series(1, 2000) n;

INSERT INTO reminder_viewers (id, owner_uuid, viewer_uuid, granted_by_uuid, created_at, revoked_at, revoked_by_uuid)
SELECT md5('viewer ' || n)::uuid, 'Silicon' || n, 'Carbon' || (n % 20 + 1), 'Silicon' || n, now() - interval '9 days', CASE WHEN n % 5 = 0 THEN now() END, CASE WHEN n % 5 = 0 THEN 'Silicon' || n END FROM generate_series(21, 40) n;
INSERT INTO silicon_allowances (id, silicon_uuid, allowed_uuid, created_by_uuid, created_at, revoked_at, revoked_by_uuid)
SELECT md5('allowed ' || n)::uuid, 'Silicon' || n, 'Carbon' || (n % 20 + 1), 'Silicon' || n, now() - interval '9 days', CASE WHEN n % 5 = 0 THEN now() END, CASE WHEN n % 5 = 0 THEN 'Silicon' || n END FROM generate_series(21, 40) n;
INSERT INTO bug_reports (id, actor_id, idempotency_key, request_hash, message, status, attempts, failure_reason, created_at, next_attempt_at)
SELECT md5('report ' || n)::uuid, 'Silicon' || (n % 20 + 21), 'report-key-' || n, md5('h' || n), 'It says "nothing" 🙂 ' || n, (ARRAY['queued', 'sending', 'sent', 'simulated', 'failed'])[n % 5 + 1], n % 5, CASE WHEN n % 5 = 4 THEN 'postmark_http_422' END, now() - interval '3 days', now()
FROM generate_series(1, 50) n;
INSERT INTO telemetry_events (id, recorded_at, event) SELECT md5('telemetry ' || n)::uuid, now(), jsonb_build_object('n', n) FROM generate_series(1, 50) n;
UPDATE api_contract_versions SET request_count = 123456, last_requested_at = now() - interval '1 minute' WHERE version = 2;
