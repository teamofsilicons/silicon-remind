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
  410 there. The host's current Caddyfile is not in this repository.

To refresh a file:

```sh
aws cloudformation get-template --region us-east-1 --stack-name silicon-remind-production \
  --query TemplateBody --output text > deploy/aws/live/silicon-remind-production.yaml
```
