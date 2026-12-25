# Silicon Remind web

The Silicon Remind frontend: Next.js 16 App Router, React 19, TypeScript strict, pnpm, Silicon
UI from `@teamofsilicons/silicon-ui`, TanStack Query in `lib/client/`. `README.md` is the guide (the BFF, the session, the proxy,
the environment); `DESIGN.md` is the design system. Read the bundled Next
docs in `node_modules/next/dist/docs/` before relying on memory.

- `lib/app.config.ts` is the one file an app edits for its name, navigation, links and landing page. It is bundled
  into the browser: no secrets.
- The browser never holds a token: pages call the service through `/api/*` (`api` in `lib/client/api.ts`), Server
  Components through `apiFetch()` / `tryApiFetch()` (`lib/server/rsc.ts`).
- Words: Carbons and Silicons; never "AI agent", "human", "user account", "organization", "org", "team" for a group of
  accounts, Honeycomb or IAM. Errors say what happened, why, and what to do.
- The site looks like Silicon Accounts. Use Silicon UI components and the tokens in `styles/tokens.css`; never restyle a library control.
- Every change respects reduced motion and keeps focus visible.
- When you change code in a folder, update its README and its Last updated date.
- Before finishing: `pnpm typecheck && pnpm lint && pnpm test && pnpm build`, and `pnpm test:e2e` against the local
  Accounts stack.
