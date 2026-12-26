# Remind documentation site

Last updated: 2026-12-26

## What this is

The program that turns the guides in [docs/](../docs) into the website
[docs.remind.teamofsilicons.com](https://docs.remind.teamofsilicons.com). The result is plain files; nothing runs behind
the site. To change a page, edit `docs/`, not this folder.

## How it works

[build.mjs](build.mjs) writes everything into `dist/`:

1. Every Markdown file in `docs/` becomes a page, except `docs/history/` and `docs/migration/`, which stay in the
   repository. Links between guides become links between pages, and links to code go to GitHub.
2. It adds the search index ([search.js](search.js) uses it), `openapi.yaml`, `install.sh`, the sitemap and the styles.
3. It calls [scripts/package-public-source.py](../scripts/package-public-source.py), which packs the source of the two
   public crates. The backend's source is never included.

[check.mjs](check.mjs) then opens every page and fails when a link inside the site leads nowhere.

## Run and test it

With Node 22.13 or newer and Python 3:

```sh
cd docs-site
npm ci
npm run build
npm run check
python3 -m http.server --directory dist 8000     # look at it on http://127.0.0.1:8000
```

GitHub runs the same build and check on every push.

## Settings and addresses

The addresses are in [endpoints.mjs](endpoints.mjs). `SILICON_REMIND_DOCS_URL` (where the docs are) and
`SILICON_REMIND_URL` (the "Open Remind" link) replace them when the site is built. There are no secrets. The version shown
comes from `crates/cli/Cargo.toml` and `openapi.yaml`.

[vercel.json](vercel.json) builds the site on Vercel, with the root directory `docs-site` and "Include source files
outside of the Root Directory" on.

## Where data is kept

Only in `dist/`, which is made new each time and is not in Git.

## Things that surprise people

- Until the [move to Vercel](../docs/migration/backend-address.md), merging does not update the live site: the files are
  put on the [current server](../deploy/aws/live/README.md) by hand, in `/opt/remind/docs`.
- A new guide is published by itself, but it shows in the menu only after you add it to `navigation` in `build.mjs`.
- The CLI and the client carry copies of the guides. Run `python3 scripts/sync-package-docs.py` after editing `docs/`.
