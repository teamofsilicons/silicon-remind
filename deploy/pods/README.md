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
| `/remind-worker` | sends the reminders, and cleans up | 1 to 3 |

One copy of each is enough: after an update or a crash the next copy goes on where the last one stopped, and nothing is
lost. Only after a crash, what was being sent in that very moment can arrive twice, with the same id. More copies can
run next to each other when there is much to do.
`/server migrate` updates the databases once before an update; the programs never do that themselves. Only this command
gets the addresses of the database's owner (`migrate_secrets`). `/remind-worker --register-ting` tells Ting about Remind's
kind of message, once per release that changes it.

## Run the tests

They need `docker`, `bash`, `openssl` and a finished image, which GitHub builds (`.github/workflows/pod.yml`). Everything
runs in containers of its own network with PostgreSQL 18, against small stand-ins for Accounts, Ting and webhooks, and is
removed at the end. A test only passes when every one of its steps ran.

```sh
deploy/pods/test.sh IMAGE           # all five at the same time: this has to pass before anything goes live
deploy/pods/restart.sh IMAGE        # one API and one worker: stopped, killed, and started with nothing kept
deploy/pods/break.sh IMAGE          # one API and one worker: nothing ran for six hours
deploy/pods/migrate-test.sh IMAGE   # an empty database, and a full one of version 0.7.2
deploy/pods/backend-test.sh IMAGE   # every API call of openapi.yaml in four ways, every time zone, the timed work
deploy/pods/two-copies.sh IMAGE     # two APIs and two workers together
```

What `restart.sh` checks, with 40 reminders of three slow sends each:

| step | what must be true |
| --- | --- |
| `begin stop`, `end stop` | the worker is told to stop in the middle of a round: it ends by itself within 25 seconds, and a new one sends the rest. Everything arrives once |
| `begin kill`, `end kill` | the worker is killed in the middle of a round. Everything arrives; only what was being sent in that moment may come a second time, with the same id |
| `alone`, `late` | reminders become due while there is no worker: they go out once after the start. One that repeats and was missed several times goes out once, not once for each time |
| `save` | the API is killed while eight Silicons save reminders and ask again with the same key: each reminder is there once |

After a kill, reminders that nobody had begun go out as soon as a worker runs. One that was being sent waits until its
claim ends, at most 60 seconds (`REMIND_WORKER_LEASE_SECONDS`).

`break.sh` sets the stored times back by six hours while no worker runs, and then starts one:

| step | what must be true |
| --- | --- |
| `waiting`, `missed`, `after` | what was missed goes out once: one for once, one of every 15 minutes, one of every hour, a daily one, and one with the old zone name `Asia/Calcutta`. It says that it is late, and goes on with its next normal time. A paused one and a daily one of later do not go out. One that Ting already had goes on with the webhook that failed, without a note |
| the broken ones | 120 reminders that cannot be worked out come first, more than one batch. The others go out all the same, and the broken ones stay as they were |
| `crowd`, `all` | 500 missed at once: each comes once at Ting and once at the webhook |

A reminder is late when the worker got to it more than 10 minutes after its time. The Ting then says so in front of its
text, and a webhook gets `late: true` ([docs/webhook-delivery.md](../../docs/webhook-delivery.md)).

`migrate-test.sh` fills every table of 0.7.2 with made-up records, on PostgreSQL 18 and on 17, where the live records
still are. After `migrate`, every row must be exactly as before, in the test environments too.

What `two-copies.sh` checks:

| step | what must be true |
| --- | --- |
| before the copies start | a database with an unknown certificate is refused, and `migrate` works a second time |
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

With `OLD_IMAGE=silicon-remind:old` in front, version 0.7.2 also runs next to the new tables, and must send the slow
webhooks more than once: that is the fault this version fixes. Remind has no live connections, so that point of the
standard is left out.

## What was measured

On GitHub's ARM machines, 26 December 2026. The sizes in [../pod.yaml](../pod.yaml) come from these numbers, with room above.

| what | result |
| --- | --- |
| image | 60 MB |
| memory of one copy when idle | 4 MB, API and worker |
| highest memory of the API | 62 MB, with 50 requests at once in test environments and outside |
| highest memory of the worker | 8 MB, while 300 reminders went out |
| database connections of one copy | 14 at most |
| 500 missed reminders with one worker | all out 16 seconds after its start |
| after a hard kill, a reminder nobody had begun | goes out within 5 seconds after the new worker starts |
| after a hard kill, one that was being sent | goes on after 60 to 62 seconds, when its claim ends |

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
- **Time zones come from files in the image.** Remind accepts every name that `chrono-tz` knows, also old ones like
  `Asia/Calcutta`, which many browsers send for India. The times come from `/usr/share/zoneinfo`. Without a file for a
  name, saved reminders with it would fail, so the backend test asks for all of them (`test/zones.txt`).
- **The encryption keys must move unchanged.** Without the same `REMIND_ENCRYPTION_KEYRING`, saved webhook addresses and
  the keys of test environments cannot be read any more.
- **A practice copy gets no real secrets and no way out.** The closed network is what protects people: a worker sends what
  is due as soon as it starts. It can run there, but its sends fail, and failed reminders in a practice copy mean
  nothing. Every secret is made up in the right format, also the encryption keys, so saved webhook addresses cannot be
  read there.
- **`silicon-accounts-client` comes from a fixed commit** until version 0.10.0 is published. Put the normal version back
  into `Cargo.toml` and `crates/client/Cargo.toml` before anything goes to crates.io, which refuses a git address.
- **The worker needs `REMIND_WORKER_OPERATIONAL_BIND_ADDR=0.0.0.0:8080`** in a pod. Without it, it answers its health
  checks only on its own machine, as on today's server.
