# Live stack templates

These are the CloudFormation templates AWS holds for Remind's two stacks, read with
`aws cloudformation get-template` on 2026-12-26 (account `234951665042`, `us-east-1`).
Neither matched any version of
[production.yaml](../production.yaml) or [standalone.yaml](../standalone.yaml) in this repository.

| file | stack | last updated |
| --- | --- | --- |
| [silicon-remind-production.yaml](silicon-remind-production.yaml) | `silicon-remind-production`: the RDS database, its secrets and roles, the ECS cluster and task definitions | 2026-10-30 |
| [silicon-remind-standalone.yaml](silicon-remind-standalone.yaml) | `silicon-remind-standalone`: the EC2 host that ran the API, worker, web and docs until 2026-12-25 | 2026-10-28 |

**The host has moved.** The EC2 instance of `silicon-remind-standalone` was terminated on 2026-12-25. The stack still
exists in AWS, without its instance. Remind's public names now point to another server, which it shares with other
apps. The standalone template and the rollout scripts below describe the old host.

[Caddyfile.remind](Caddyfile.remind) is Remind's part of `/etc/caddy/Caddyfile` on the shared server, read on
2026-12-26. It sends the website to local port 8141 and the API to 8140, serves the docs from `/opt/remind/docs`, and
answers 410 for the retired `backend.remind.teamofsilicons.com`. The file's server-wide options and the other apps'
sites are left out. The rest of that server's setup is not in this repository.

Before you update either stack:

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
