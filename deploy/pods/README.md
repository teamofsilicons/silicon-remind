# Remind in pods

Last updated: 2026-12-26

## What this is

A pod is one running copy of a program in its own small box. Kubernetes starts and stops pods as needed, so no copy may
keep anything for itself. This folder holds the proof that Remind works like that.
[../pod.yaml](../pod.yaml) says what Remind needs to run, and `docker build .` in the root makes the image. Nothing of
this is live yet: today's server is described in [../README.md](../README.md).

One image, two programs:

| program | what it does | copies |
| --- | --- | --- |
| `/server serve` | the API on port 8080 | 1 to 6 |
| `/remind-worker` | sends the reminders, and cleans up | 2 or 3 |

There are always two workers, so that reminders keep going out while one of them restarts or its machine fails.
`/server migrate` updates the databases once before an update; the programs never do that themselves. Only this command
gets the addresses of the database's owner (`migrate_secrets`). `/remind-worker --register-ting` tells Ting about Remind's
kind of message, once per release that changes it.

## Run the tests

They need `docker`, `bash`, `openssl` and a finished image, which GitHub builds (`.github/workflows/pod.yml`). Everything
runs in containers of its own network with PostgreSQL 18, against small stand-ins for Accounts, Ting and webhooks, and is
removed at the end. A test only passes when every one of its steps ran.

```sh
deploy/pods/test.sh IMAGE           # everything: this is what has to pass before anything goes live
deploy/pods/two-copies.sh IMAGE     # only the two APIs and two workers together
deploy/pods/backend-test.sh IMAGE   # only every API call of openapi.yaml in four ways, and the timed work
```

With `OLD_IMAGE=silicon-remind:old` in front, the version before also runs next to the new tables.

What `two-copies.sh` checks:

| step | what must be true |
| --- | --- |
| before the copies start | a database with an unknown certificate is refused; `migrate` works on PostgreSQL 17 and 18, and a second time |
| `shared` | what one API saves, the other reads at once; the same for a sign-out and for an event that comes twice |
| `zones` | a reminder at 9 o'clock in New York and Kolkata gets the right time from the image's time zone files |
| `many` | 300 reminders due at once: Ting and each of two webhooks get every one exactly once, from both workers |
| `crowd` | 50 requests at once with 5 database connections, some in test environments: all are answered |
| `slow` | ten webhooks that need longer together than a claim lasts are still called once each |
| `retry` | one of three webhooks fails: only that one is called again |
| `limits` | 300 requests of one account pass at both APIs together, the next one gets 429 at either |
| `stop_begin`, `stop_end` | a worker is stopped while it sends: the other one sends the rest, nothing twice |
| `stop_api` | an API is stopped in the middle of requests: none fails |
| `restarted` | all copies are new: everything is still there |

Remind has no live connections, so that point of the standard is left out.

## What surprises people

- **Database connections.** Each copy opens at most 5 to the main database (`REMIND_DATABASE_MAX_CONNECTIONS`) and, only
  when test environments are used, at most 9 to the test database: 3 that watch over the environments and 2 for each of
  up to 3 open ones. That makes 14 for one copy at most. The numbers are in
  [testing.rs](../../src/infrastructure/testing.rs).
- **The certificate of the database.** Every pod has Amazon's certificates at `/certificates/rds.pem`, so the image has
  none of its own. All four database addresses end with `?sslmode=verify-full&sslrootcert=/certificates/rds.pem`. In
  production Remind does not start with an address that leaves the certificate unchecked.
- **Database users.** The programs use `remind_runtime`, which cannot change tables, and `remind_testing` for the test
  database, which it owns. The migrator owns the main tables. [runtime-grants.sql](../runtime-grants.sql) gives
  `remind_runtime` its rights, for tables that come later too.
- **The encryption keys must move unchanged.** Without the same `REMIND_ENCRYPTION_KEYRING`, saved webhook addresses and
  the keys of test environments cannot be read any more.
- **Practice with a copy of live data runs with 0 workers.** As soon as a worker starts, it sends what is due to Ting and
  webhooks: real people and Silicons would get their reminders a second time. The harmless value for
  `REMIND_POSTMARK_SERVER_TOKEN` (`practice_stand_ins`) only stops the mails with bug reports.
- **`silicon-accounts-client` comes from a fixed commit** until version 0.10.0 is published. Put the normal version back
  into `Cargo.toml` and `crates/client/Cargo.toml` before anything goes to crates.io, which refuses a git address.
- **The worker needs `REMIND_WORKER_OPERATIONAL_BIND_ADDR=0.0.0.0:8080`** in a pod. Without it, it answers its health
  checks only on its own machine, as on today's server.
