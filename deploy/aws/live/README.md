# Live stack templates

These are the CloudFormation templates AWS holds for Remind's two stacks, read with
`aws cloudformation get-template` on 2026-12-26 (account `ACCOUNT`, `us-east-1`).
Neither matched any version of
[production.yaml](../production.yaml) or [standalone.yaml](../standalone.yaml) in this repository.

| file | stack | last updated |
| --- | --- | --- |
| [silicon-remind-production.yaml](silicon-remind-production.yaml) | `silicon-remind-production`: the RDS database, its secrets and roles, the ECS cluster and task definitions | 2026-10-30 |
| [silicon-remind-standalone.yaml](silicon-remind-standalone.yaml) | `silicon-remind-standalone`: the EC2 host that ran the API, worker, web and docs until 2026-12-25 | 2026-10-28 |

Words in capitals, such as `ACCOUNT`, `VPC_ID` or `DATABASE_HOST`, stand in place of the real values, here and in the
other files of `deploy/aws` and in the old records in `docs`. AWS shows the real ones.

**The host has moved.** The EC2 instance of `silicon-remind-standalone` was terminated on 2026-12-25. The stack still
exists in AWS, without its instance. Remind's public names now point to another server, which it shares with other
apps. The standalone template and the rollout scripts below describe the old host.

[Caddyfile.remind](Caddyfile.remind) is Remind's part of `/etc/caddy/Caddyfile` on the shared server, read on
2026-12-26. It sends the website to local port 8141 and the API to 8140, serves the docs from `/opt/remind/docs`, and
answers 410 for the retired `backend.remind.teamofsilicons.com`. The file on the
server also has server-wide options and the other apps' sites. They are left out here on purpose: each app that shares
the server keeps its own part in its own repository.

At the [move to backend.remind](../../../docs/migration/backend-address.md),
[Caddyfile.remind-backend](../Caddyfile.remind-backend) takes its place: the API on `backend.remind` alone, and no pages.

## Current server

Read on 2026-12-26. Ubuntu 24.04 on ARM64, without Docker. Remind runs as three systemd services, each limited to
384 MiB of memory:

| service | runs | user | settings file |
| --- | --- | --- | --- |
| `remind-api` | `/opt/remind/bin/remind-api` | `remind` | `/etc/remind/api.env` |
| `remind-worker` | `/opt/remind/bin/remind-worker` | `remind` | `/etc/remind/worker.env` |
| `remind-web` | `/opt/remind/bin/node server.js` in `/opt/remind/web` | `remind-web` | `/etc/remind/web.env` |

The API and worker binaries are the ones GitHub Actions built from commit `3eb6c89`
([run 44219028748](https://github.com/teamofsilicons/silicon-remind/actions/runs/44219028748)); their SHA-256 sums match.

[systemd](systemd) holds the definitions of these services, laid out as in `/etc/systemd/system` and copied with
`systemctl cat` on 2026-12-26. The API and worker keep their state in `/var/lib/remind`, and the website keeps its
sessions in `/var/lib/remind-browser-sessions`.

Not in this repository: the values in the settings files, and the steps that install a release on this server. Which
database the settings files name was not checked.

## Before you update either stack

- Compare these files with `production.yaml` and `standalone.yaml`. In October 2026 the load balancer, its firewall,
  the ECS services and the testing database were removed from the production stack. `production.yaml` still
  defines them, so deploying it would create them again.
- Parameter values are not in these files. Read them from the stack.

To refresh a file:

```sh
aws cloudformation get-template --region us-east-1 --stack-name silicon-remind-production \
  --query TemplateBody --output text > deploy/aws/live/silicon-remind-production.yaml
```

## Rollout scripts, 2026-10-10

[rollout-2026-10-10](rollout-2026-10-10) holds three scripts from the move to Silicon Accounts, unchanged. They are a
record of how the old host was set up, not tools to run again: each was written for one release.

| script | what it did |
| --- | --- |
| [stage-remind-ingress.sh](rollout-2026-10-10/stage-remind-ingress.sh) | added `api.remind.teamofsilicons.com` to Caddy, answering 503 |
| [open-remind-api.sh](rollout-2026-10-10/open-remind-api.sh) | pointed that name at the `remind-accounts-api` container |
| [stage-remind-docs.py](rollout-2026-10-10/stage-remind-docs.py) | published one docs build to the host. It needs an `ssm.py` helper that is not here |

The website's route on that host came from [install-web.sh](../install-web.sh).
