# Deploying Remind

Last updated: 2026-12-29

## What this is

What Remind needs to run in the cluster, and the tests of its image. The infrastructure project
([silicon-infrastructure](https://github.com/teamofsilicons/silicon-infrastructure)) turns it into Kubernetes files.

| path | what it is |
| --- | --- |
| [pod.yaml](pod.yaml) | what the programs need: addresses, settings, secrets, sizes |
| [pods/](pods/README.md) | the tests of the image, with several copies, stops and crashes |
| [runtime-grants.sql](runtime-grants.sql) | gives the running programs their database rights without letting them change the tables |
| `verification-*.json` | what was checked after a release: a record |

## How a release goes live

1. A merge into `staging` tests everything and stores the image. Nothing goes live.
2. A merge of `staging` into `main` puts exactly that image live. `migrate` updates the databases first, then new copies
   start next to the old ones. The website follows when they are ready.
3. Both are watched for 15 minutes, and go back together when the server fails.

The workflow is [backend.yml](../.github/workflows/backend.yml). How it works and what to do when it is stuck is in
`DEPLOYS.md` of the infrastructure project. The CLI, the crates and the documentation have steps of their own:
[docs/deployment.md](../docs/deployment.md).

## Where data is kept

Reminders are in PostgreSQL. Back it up together with the encryption keys: without the keys, saved webhooks cannot be read.

## Things that surprise people

- Migrations only go forward. An older image that comes back runs with the newer tables, so a column goes one release
  after nothing uses it.
