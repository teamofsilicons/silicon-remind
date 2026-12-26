-- One test environment of 0.7.2, made up. Its records are in its own schema (records-0.7.2.sql).
INSERT INTO testing_environments (id, creator_id, name, description, key_hash, secrets, owner_uuid, created_at, last_activity_at)
VALUES (:'environment', 'Silicon21', 'Trying things', 'Größe 🙂', decode(repeat(md5('key'), 2), 'hex'), '{"key": "made up"}', 'Silicon21', now() - interval '3 days', now() - interval '1 hour');
INSERT INTO honeycomb_environments (environment_id, org_id, app_id, environment_revision, generation, key_version, state, operation_id, root_secret, root_digest)
VALUES (:'environment', 'acme', 'remind', 1, 1, 1, 'active', md5('operation')::uuid, '{"made": "up"}', 'digest');
INSERT INTO honeycomb_operations VALUES (md5('operation')::uuid, :'environment', 'acme', decode(repeat(md5('o'), 2), 'hex'), '{"done": true}');
