# Deploying Remind

Last updated: 2026-12-26

## What this is

Everything about running Remind on AWS: what is live, templates, and scripts. The people who release Remind use it. No
program reads this folder while it runs, and merging to `main` deploys nothing.

**There is no script here that installs a release on the current server.** The scripts were written for an earlier
server that no longer exists. Read [docs/deployment.md](../docs/deployment.md) first.

## What is in it

| path | what it is | in use |
| --- | --- | --- |
| [aws/live/](aws/live/README.md) | a copy of what runs today: Remind's part of the Caddy file, the systemd services, and the two CloudFormation templates AWS holds | yes, as a record |
| [aws/Caddyfile.remind-backend](aws/Caddyfile.remind-backend) | the Caddy part for `backend.remind`, for the [move to one backend address](../docs/migration/backend-address.md) | not yet |
| [pod.yaml](pod.yaml), [pods/](pods/README.md) | what Remind needs to run as pods, and the tests with several copies | not yet |
| [runtime-grants.sql](runtime-grants.sql) | gives the running programs their database rights without letting them change the schema | yes, after each migration |
| [aws/Dockerfile.runtime](aws/Dockerfile.runtime), [aws/Dockerfile.bootstrap](aws/Dockerfile.bootstrap) | images made on top of the main [Dockerfile](../Dockerfile): one adds the database's certificates, the other sets up the databases | the first, for builds |
| [aws/production.yaml](aws/production.yaml), [aws/bootstrap-task.py](aws/bootstrap-task.py) | another way to run Remind, on Fargate behind a load balancer | no |
| [aws/standalone.yaml](aws/standalone.yaml), `aws/deploy-standalone.sh`, `aws/deploy-web.py`, `aws/install-web.sh`, `aws/install-accounts-runtime.sh`, [aws/README-standalone.md](aws/README-standalone.md) | the server used until 2026-12-25 | no, kept as a record |
| [aws/inspect-webhook-receipts.py](aws/inspect-webhook-receipts.py) | reads which webhook events arrived, without their contents | when needed |
| `verification-*.json` | what was checked after a release | record |

## How a release reaches the server

1. The workflow [deployment-builds.yml](../.github/workflows/deployment-builds.yml), started by hand, builds the backend
   and website images for ARM64 from one exact commit.
2. The `remind-api` and `remind-worker` programs are taken out of the image. The server has no Docker.
3. `remind-migrate` updates the database, then `runtime-grants.sql` is run again.
4. The programs are replaced and their systemd services restarted. Caddy sends the public names to them.

The whole order, with the website, the docs and the CLI, is in [docs/deployment.md](../docs/deployment.md).

## Check

```sh
python3 deploy/aws/test_bootstrap_grants.py      # the database rights, without AWS or a database
python3 -m py_compile deploy/aws/*.py
bash -n deploy/aws/deploy-standalone.sh && bash -n deploy/aws/install-web.sh
```

After a release, `/health/ready` on the API must answer 200, and `/api/versions` must say `"current": 2`.

## Settings and addresses

Each service reads its own settings file on the server; the names are in
[aws/live/README.md](aws/live/README.md), and what each setting does is in [.env.example](../.env.example) and the
[website's README](../frontend/README.md). The values are secrets and are not in this repository. The public addresses
are in [aws/live/Caddyfile.remind](aws/live/Caddyfile.remind).

## Where data is kept

Reminders are in PostgreSQL. The website keeps its sign-ins in a folder on the server,
`/var/lib/remind-browser-sessions`. Back up both, and the encryption keys: without the keys, saved webhooks cannot be
read.

## Things that surprise people

- **Do not deploy `production.yaml` over the live stack.** It would create parts again that were removed in October 2026.
- `remind` and `docs.remind` are DNS aliases of `backend.remind` until they move to Vercel. Removing that name takes the
  website and the docs offline.
- Migrations only go forward. Putting an older program back does not undo one.
- The server is shared with other apps. Remind's repository holds only Remind's part of its settings.
