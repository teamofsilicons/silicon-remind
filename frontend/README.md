# Remind website

Last updated: 2026-12-26

## What this is

The site at [remind.teamofsilicons.com](https://remind.teamofsilicons.com): a public front page, and a workspace where
Carbons (people) see the reminders of their Silicons, follow deliveries and share a view. It is a Next.js 16 app with
React 19 and Silicon UI. It has no data of its own: its server calls [Remind's backend](../src/README.md) and Silicon
Accounts. [DESIGN.md](DESIGN.md) describes how it should look.

## How it works

The browser talks only to this site's own server, and never holds a token.

1. **Signing in.** [app/auth/sign-in](app/auth/sign-in/route.ts) sends the visitor to Silicon Accounts.
   [app/auth/callback](app/auth/callback/route.ts) exchanges the returned code for tokens and seals them in a cookie that
   scripts on the page cannot read ([lib/server/session.ts](lib/server/session.ts)).
2. **Opening a page.** [proxy.ts](proxy.ts) runs first: it refreshes the sign-in when it is about to end, sends
   signed-out visitors to sign in, and sets the security headers. The page's first data is read on the server
   ([lib/server/prefetch.ts](lib/server/prefetch.ts)).
3. **Working in it.** The components in [components/remind/](components/remind) call `/api/*` on this site.
   [app/api/[...path]/route.ts](app/api/%5B...path%5D/route.ts) checks that the call comes from this site, adds the token
   and the API version, and passes it on to the backend.
4. **Signing out** also cancels this site's tokens at Silicon Accounts. The person stays signed in to Silicon Accounts
   itself.

A sign-in can be refreshed only once per token, so its latest state is kept on the server and updated in one step
([lib/server/refresh-state.ts](lib/server/refresh-state.ts), [refresh-store.ts](lib/server/refresh-store.ts)). A late
answer or a second tab can then never bring back an older token, or a sign-in that was ended.

The name, menu, links and front page text are in [lib/app.config.ts](lib/app.config.ts). It reaches the browser, so it
never holds a secret.

## Run and test it

With Node 24 and pnpm 10.33.0, in this folder:

```sh
cp .env.example .env.local        # then fill in APP_SECRET and SESSION_SECRET
pnpm install --frozen-lockfile
pnpm dev                          # http://127.0.0.1:4180
pnpm typecheck && pnpm lint && pnpm test && pnpm build
```

To sign in locally you need the rest of Remind: `REMIND_TEST_STACK=/path/to/test-stack.json scripts/dev-accounts.sh
--build` from the root ([scripts](../scripts/README.md)), and `http://127.0.0.1:4180/auth/callback` registered for the
app `remind` in that local Silicon Accounts. The browser tests need the same:

```sh
TEST_STACK_JSON=/path/to/test-stack.json REMIND_E2E_MINT=/path/to/mint.mts pnpm test:e2e
```

`pnpm screens`, with the same two settings, takes screenshots and checks accessibility. GitHub runs the four quick
checks, not the browser tests.

## Settings and addresses

Read by the server when it runs, so one build works anywhere. [lib/server/env.ts](lib/server/env.ts) checks them, and a
production server stops at once when one is wrong. The default addresses are in [lib/endpoints.ts](lib/endpoints.ts), and
nowhere else.

| setting | what it does |
| --- | --- |
| `SILICON_REMIND_URL` | this site's own address. Required |
| `SILICON_REMIND_BACKEND_URL` | Remind's backend |
| `SILICON_ACCOUNTS_BACKEND_URL` | where the server calls Silicon Accounts. The only one to set for your own Accounts |
| `SILICON_ACCOUNTS_URL` | the sign-in page and the name in tokens. Otherwise read from that backend |
| `SILICON_IRIS_URL` | where default profile photos come from. Uploaded ones come from the Accounts backend |
| `SILICON_REMIND_DOCS_URL`, `SILICON_APPS_URL`, `SILICON_TING_URL` | pages this site links to |
| `APP_ID`, `APP_SECRET` | this app at Silicon Accounts. The second is a secret |
| `SESSION_SECRET` | secret: seals the cookies and the saved sign-ins |
| `REFRESH_STATE_PATH` | file for saved sign-ins, on a server with its own disk |
| `REFRESH_STATE_TABLE`, `REFRESH_STATE_REGION`, `REFRESH_STATE_ROLE_ARN` | the same in DynamoDB. Vercel needs this one |
| `EXTRA_IMG_ORIGINS`, `EXTRA_ORIGINS` | more addresses allowed for images, and for changes |

## Where data is kept

Only sign-ins, encrypted: in the visitor's cookie, and in the file or table above. In development the file is
`.dev/refresh-state.sqlite`. Reminders are in the backend. The site records no telemetry.

## Things that surprise people

- The site does not start while an old setting name (`PUBLIC_URL`, `APP_API_URL`, `ACCOUNTS_URL`, `ACCOUNTS_API_URL`) is
  set.
- A sign-in belongs to the Silicon Accounts that issued it. After that address changes, people sign in again, and old
  tokens are never sent to the new address.
- Changing `SESSION_SECRET` signs everybody out. All copies of the server must use the same one and the same store.
- Production needs one of the two stores; it never falls back to memory.
- When Silicon Accounts or the store is down for a moment, people stay signed in and see an error they can retry.
- A chosen test environment stays in a second sealed cookie. Sharing and managing environments always act on the real
  data, whatever is chosen.
- On Vercel the site needs the DynamoDB store; [vercel.json](vercel.json) holds the build, with the root directory
  `frontend`. Elsewhere, [Dockerfile](Dockerfile) packs a standalone server on port 3000. `scripts/copy-refresh-state.mjs`
  moves saved sign-ins from a file to DynamoDB.
