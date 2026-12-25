# Live stack templates

These are the CloudFormation templates AWS holds for Remind's two stacks, read with
`aws cloudformation get-template` on 2026-12-26 (account `234951665042`, `us-east-1`).
They are a record of what is deployed. Neither matched any version of
[production.yaml](../production.yaml) or [standalone.yaml](../standalone.yaml) in this repository.

| file | stack | last updated |
| --- | --- | --- |
| [silicon-remind-production.yaml](silicon-remind-production.yaml) | `silicon-remind-production`: the RDS database, its secrets and roles, the ECS cluster and task definitions | 2026-10-30 |
| [silicon-remind-standalone.yaml](silicon-remind-standalone.yaml) | `silicon-remind-standalone`: the EC2 host that runs the API, worker, web and docs | 2026-10-28 |

Before you update either stack:

- Compare these files with `production.yaml` and `standalone.yaml`. In October 2026 the load balancer, its firewall,
  the ECS services and the testing database were removed from the production stack. `production.yaml` still
  defines them, so deploying it would create them again.
- Parameter values are not in these files. Read them from the stack.
- The host has changed since its template was written. The Accounts containers, the web, the docs site and Caddy's
  routes were set up on the host itself, and the old `backend.remind.teamofsilicons.com` API was switched to answer
  410 there on 2026-10-29. The host's current Caddyfile is not in this repository.

To refresh a file:

```sh
aws cloudformation get-template --region us-east-1 --stack-name silicon-remind-production \
  --query TemplateBody --output text > deploy/aws/live/silicon-remind-production.yaml
```

## Rollout scripts, 2026-10-10

[rollout-2026-10-10](rollout-2026-10-10) holds three scripts from the move to Silicon Accounts, unchanged. They are a
record of how the host was set up, not tools to run again: each was written for one release.

| script | what it did |
| --- | --- |
| [stage-remind-ingress.sh](rollout-2026-10-10/stage-remind-ingress.sh) | added `api.remind.teamofsilicons.com` to Caddy, answering 503 |
| [open-remind-api.sh](rollout-2026-10-10/open-remind-api.sh) | pointed that name at the `remind-accounts-api` container |
| [stage-remind-docs.py](rollout-2026-10-10/stage-remind-docs.py) | published one docs build to the host. It needs an `ssm.py` helper that is not here |

The website's route comes from [install-web.sh](../install-web.sh).
