/**
 * Silicon Accounts' own pages: where a Carbon signs in and manages their account. A setting names them, or the hosted
 * service's are used. For somebody's own Silicon Accounts the backend address alone is enough: the sign-in page is then
 * read from `<backend>/.well-known/openid-configuration`.
 */
import { serverEnv, trustedOrigin, type ServerEnv } from "./env";

export interface AccountsPages {
  /** The pages' origin (no trailing slash). */
  origin: string;
  /** Where a sign-in starts. */
  authorize: string;
}

/** Silicon Accounts could not say where its sign-in page is. */
export class AccountsUnavailable extends Error {}

const KEEP_MS = 60 * 60_000;
const RETRY_MS = 10_000;
let cached: { backend: string; until: number; pages: AccountsPages | null; problem: string } | undefined;

async function discover(backend: string): Promise<AccountsPages> {
  const response = await fetch(`${backend}/.well-known/openid-configuration`, { headers: { Accept: "application/json" }, cache: "no-store", redirect: "error", signal: AbortSignal.timeout(5_000) });
  if (!response.ok) throw new Error(`it answered HTTP ${response.status}`);
  const document = (await response.json()) as { authorization_endpoint?: unknown };
  const authorize = document.authorization_endpoint;
  const origin = typeof authorize === "string" ? trustedOrigin(authorize) : null;
  if (!origin) throw new Error("it names no https authorization_endpoint");
  return { origin, authorize: authorize as string };
}

export async function accountsPages(env: ServerEnv = serverEnv()): Promise<AccountsPages> {
  if (env.accountsUrl) return { origin: env.accountsUrl, authorize: `${env.accountsUrl}/authorize` };
  const backend = env.accountsApiUrl;
  if (cached?.backend !== backend || cached.until <= Date.now()) {
    const known = cached?.backend === backend ? cached.pages : null;
    try {
      cached = { backend, until: Date.now() + KEEP_MS, pages: await discover(backend), problem: "" };
    } catch (error) {
      cached = { backend, until: Date.now() + RETRY_MS, pages: known, problem: error instanceof Error ? error.message : String(error) };
      console.error(`Silicon Accounts at ${backend} could not name its sign-in page: ${cached.problem}`);
    }
  }
  if (!cached.pages) throw new AccountsUnavailable(`Silicon Accounts at ${backend} could not name its sign-in page: ${cached.problem}`);
  return cached.pages;
}
