# Moving to backend.remind, with the pages on Vercel

Remind's backend answers on `backend.remind.teamofsilicons.com` (AWS) and nowhere else. Its pages,
`remind.teamofsilicons.com` and `docs.remind.teamofsilicons.com`, run on Vercel. The backend serves no pages and never
calls Vercel; the website's own server code on Vercel calls the backend, so the browser still never holds a token.

It is a clean break: `api.remind.teamofsilicons.com` and the earlier setting names are not kept. Saved sign-ins, test
environment keys, reminders and subscriptions are. This page lists what the switch needs. Nothing here has been done yet.

## Before the switch

1. `backend.accounts.teamofsilicons.com` must answer first. The server, the website, the client and the CLI all default
   to it, so release none of them earlier. The website shows profile photos from `backend.accounts` (uploaded ones) and
   `iris` (default ones) only.
2. **DNS.** `remind` and `docs.remind` are CNAMEs of `backend.remind` today. They must get their own records for Vercel;
   changing or removing `backend.remind` before that would take both pages down.
3. **DynamoDB.** The website keeps sign-ins in a SQLite file on the server, and Vercel has no lasting disk. It needs a
   DynamoDB table with the string partition key `pk` and TTL on `expires`, and a role that this Vercel project alone can
   take through Vercel's OIDC provider, with `dynamodb:GetItem` and `dynamodb:PutItem` on that table.
4. **Vercel, website.** A project with the root directory `frontend` and Node 24. [vercel.json](../../frontend/vercel.json)
   holds the build. Its settings:

   | setting | value |
   | --- | --- |
   | `SILICON_REMIND_URL` | `https://remind.teamofsilicons.com` |
   | `APP_SECRET` | Remind's app secret, as in `/etc/remind/web.env` |
   | `SESSION_SECRET` | exactly the one in `/etc/remind/web.env`: another one signs everybody out |
   | `REFRESH_STATE_TABLE`, `REFRESH_STATE_REGION`, `REFRESH_STATE_ROLE_ARN` | the table, its region and the role |

   The other addresses default to the hosted services.
5. **Vercel, docs.** A project with the root directory `docs-site`, Node 22.13 or newer, and "Include source files
   outside of the Root Directory" on, because it renders `docs/` and `openapi.yaml`. It needs no settings and no Rust.

## The switch

1. Back up the database, the encryption keyring and `/var/lib/remind-browser-sessions/state.sqlite`.
2. In the settings files of the API and the worker, set
   `SILICON_REMIND_BACKEND_URL=https://backend.remind.teamofsilicons.com` and remove `REMIND_PUBLIC_BASE_URL`,
   `ACCOUNTS_URL`, `ACCOUNTS_API_URL` and `REMIND_TING_URL`. The new programs do not start while one of the four is set.
   Then install the new API and worker.
3. In Caddy, replace the `api.remind` and `backend.remind` blocks with
   [Caddyfile.remind-backend](../../deploy/aws/Caddyfile.remind-backend). Keep the two page blocks for now. Check
   `https://backend.remind.teamofsilicons.com/health/ready`.
4. At Silicon Accounts, change the webhook of the app `remind` to `https://backend.remind.teamofsilicons.com/webhook/`
   and keep its secret. Send a test; Remind answers `ignored`. Until this is done, Remind hears nothing of sign-outs,
   removed access and deleted accounts.
5. Stop `remind-web`, then copy the saved sign-ins. Count first, then write:

   ```sh
   cd frontend
   node scripts/copy-refresh-state.mjs --from state.sqlite --table TABLE --region REGION
   node scripts/copy-refresh-state.mjs --from state.sqlite --table TABLE --region REGION --write
   ```

   The rows stay encrypted on the way and the file is not changed.
6. Point `remind` and `docs.remind` at Vercel. Keep the A record `backend.remind`.
7. Release the client and the CLI, and update whatever else calls `api.remind.teamofsilicons.com`.
8. Check the website with a browser that was signed in before (it must still be), a new sign-in, `remind login`, an
   updated CLI that was signed in before (it must still be), and a reminder being delivered.
9. Remind's `accounts` table keeps full links to profile photos. Silicon Accounts moves the uploaded ones to its backend
   address and tells Remind (`account.updated`), which then reads them again. Check that none is left:

   ```sql
   SELECT count(*) FROM accounts WHERE starts_with(pfp_url, 'https://accounts.teamofsilicons.com/v1/photos/');
   ```

   Move any that are:

   ```sql
   UPDATE accounts
   SET pfp_url = 'https://backend.accounts.teamofsilicons.com' || substr(pfp_url, length('https://accounts.teamofsilicons.com') + 1)
   WHERE starts_with(pfp_url, 'https://accounts.teamofsilicons.com/v1/photos/');
   ```
10. Only then remove the page blocks from Caddy, disable `remind-web` and remove the DNS record `api.remind`. Keep the
   backup of `state.sqlite`.

## What does not change

- Silicon Accounts keeps the redirect URI `https://remind.teamofsilicons.com/auth/callback` and the origin
  `https://remind.teamofsilicons.com`. Remind registers nothing with Google or Apple itself.
- `/api/*` on `remind.teamofsilicons.com` belongs to the website: it adds the signed-in account's token on the server.
  That address never served Remind's own API.
