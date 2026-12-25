# Remind documentation site

Run `npm ci`, `npm run build` and `npm run check`. The build renders the manuals in `docs/` (except
`docs/history/` and `docs/migration/`, which stay in the repository), `openapi.yaml`, the search index, the installer
(`install.sh`, which installs Remind with Silicon Apps) and the public client and CLI source bundle into `dist/`; the
check verifies every page's canonical host and every local link and anchor. No application credentials are needed.

`dist/` is served with directory indexes at https://docs.remind.teamofsilicons.com: Caddy on the
[current server](../deploy/aws/live/README.md) serves `/opt/remind/docs`. There is no checked-in publishing script for
that server. The host used until 2026-12-25 kept each build in its own folder behind a symlink; the 0.3.0
[deployment record](../docs/history/deploy/timezone-2026-09-20.md) shows how that worked.
