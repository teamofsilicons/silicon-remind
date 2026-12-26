/**
 * The server's settings, read from the environment at request time (never baked into the build, so one build serves any
 * stack) and checked together: instrumentation.ts stops the server at boot when anything is missing or malformed, with
 * one exact line per problem, and a route that needs a setting answers the same words instead of guessing.
 *
 *   APP_ID             this app's Silicon Accounts app_id                   [default: appConfig.appId]
 *   APP_SECRET         the app secret (sa_app_…). Server only: the code exchange, refresh and revoke send it (HTTP Basic)
 *   SESSION_SECRET     at least 32 bytes of randomness; seals the session cookies (openssl rand -base64 48)
 *   EXTRA_IMG_ORIGINS  optional, comma separated: more origins the CSP lets images load from (a local mock Iris)
 *   EXTRA_ORIGINS      optional, comma separated: more origins allowed to send state-changing requests (CSRF guard)
 *
 * Addresses (defaults: lib/endpoints.ts):
 *
 *   SILICON_REMIND_URL            this site's own origin. Required: the redirect URI registered at Silicon Accounts is
 *                                 exactly {SILICON_REMIND_URL}/auth/callback
 *   SILICON_REMIND_BACKEND_URL    Remind's backend; /api/* and apiFetch() call its API with Authorization: Bearer
 *   SILICON_ACCOUNTS_BACKEND_URL  the Silicon Accounts backend: the code exchange, refresh and revoke. The only one to
 *                                 set for somebody's own Silicon Accounts
 *   SILICON_ACCOUNTS_URL          the pages where people sign in, and the issuer of every token. Left out for another
 *                                 backend than the hosted one: read from that backend (accounts.ts)
 *   SILICON_IRIS_URL              where default profile photos come from (uploaded ones: the Silicon Accounts backend)
 *   SILICON_REMIND_DOCS_URL, SILICON_APPS_URL, SILICON_TING_URL
 *                                 the pages this site links to
 *
 * Framework-free (no Next imports), so the unit tests and the boot check use it directly.
 */
import { appConfig } from "../app.config";
import { ACCOUNTS, ACCOUNTS_BACKEND, APPS, IRIS, REMIND, REMIND_API_BASE, REMIND_BACKEND, REMIND_DOCS, TING } from "../endpoints";

/** Other pages this site links to. */
export interface SiteLinks {
  /** Remind's documentation. */
  docs: string;
  /** Remind's page in the Silicon Apps store. */
  store: string;
  ting: string;
}

const storePage = (apps: string) => `${apps}/apps/${appConfig.appId}`;
export const DEFAULT_LINKS: SiteLinks = { docs: REMIND_DOCS, store: storePage(APPS), ting: TING };

export interface ServerEnv {
  appId: string;
  appSecret: string;
  /**
   * Origin of the hosted sign-in and the token issuer (no trailing slash); null when the settings leave it to the
   * backend's discovery document (accounts.ts).
   */
  accountsUrl: string | null;
  /** The Silicon Accounts backend this server calls (no trailing slash). Sign-ins belong to it. */
  accountsApiUrl: string;
  /** Base URL of Remind's API: its backend and the API's path (no trailing slash). */
  appApiUrl: string;
  sessionSecret: string;
  /** This site's origin (no trailing slash). */
  publicUrl: string;
  links: SiteLinks;
  /** Where default profile photos come from. */
  irisUrl: string;
  extraImgOrigins: string[];
  extraOrigins: string[];
  production: boolean;
}

/** Thrown when the environment cannot run the kit; `problems` has one exact sentence per setting. */
export class EnvError extends Error {
  readonly problems: string[];
  constructor(problems: string[]) {
    super(
      `${appConfig.name} cannot start: ${problems.length === 1 ? "one setting is" : `${problems.length} settings are`} missing or wrong.\n` +
        problems.map(problem => `  - ${problem}`).join("\n") +
        "\nSee .env.example and README.md (Environment) for what each one is.",
    );
    this.name = "EnvError";
    this.problems = problems;
  }
}

export const APP_ID_PATTERN = /^[a-z0-9][a-z0-9_-]{1,39}$/;
const LOOPBACK = new Set(["localhost", "127.0.0.1", "[::1]"]);

type Source = Record<string, string | undefined>;

function value(source: Source, name: string): string | undefined {
  const raw = source[name];
  if (raw === undefined) return undefined;
  const trimmed = raw.trim();
  return trimmed === "" ? undefined : trimmed;
}

/**
 * A URL setting: http(s), no query or fragment, https outside loopback in production. `origin` settings must be an
 * origin alone (no path). Returns the normalised value (no trailing slash) or pushes a problem.
 */
function url(name: string, raw: string, kind: "origin" | "base", production: boolean, problems: string[], example: string): string | null {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    problems.push(`${name} is "${raw}", which is not a URL. Set it to something like ${example}.`);
    return null;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    problems.push(`${name} is "${raw}"; it must start with https:// (or http:// for a local stack), like ${example}.`);
    return null;
  }
  if (parsed.username || parsed.password || parsed.search || parsed.hash) {
    problems.push(`${name} is "${raw}"; it must not carry credentials, a query or a #fragment. Set it to something like ${example}.`);
    return null;
  }
  if (kind === "origin" && parsed.pathname !== "/") {
    problems.push(`${name} is "${raw}"; it must be an origin alone (scheme://host[:port]) without the path "${parsed.pathname}", like ${example}.`);
    return null;
  }
  if (production && parsed.protocol === "http:" && !LOOPBACK.has(parsed.hostname)) {
    problems.push(`${name} is "${raw}"; in production it must use https:// (plain http is only for localhost and 127.0.0.1).`);
    return null;
  }
  return kind === "origin" ? parsed.origin : `${parsed.origin}${parsed.pathname}`.replace(/\/+$/, "");
}

/**
 * Names this site read before, and what replaces them. The site does not start while one is set: ignoring it would
 * quietly send sign-ins, and the app secret, to the hosted services.
 */
const RENAMED: Record<string, string> = {
  PUBLIC_URL: "SILICON_REMIND_URL",
  APP_API_URL: "SILICON_REMIND_BACKEND_URL (without /api/v2)",
  ACCOUNTS_URL: "SILICON_ACCOUNTS_URL",
  ACCOUNTS_API_URL: "SILICON_ACCOUNTS_BACKEND_URL",
};

/** The origin of an address another service gave us, when it is https (or this machine). */
export function trustedOrigin(address: string): string | null {
  try {
    const parsed = new URL(address);
    const safe = parsed.protocol === "https:" || (parsed.protocol === "http:" && LOOPBACK.has(parsed.hostname));
    return safe && !parsed.username && !parsed.password ? parsed.origin : null;
  } catch {
    return null;
  }
}

function origins(name: string, raw: string | undefined, problems: string[]): string[] {
  if (!raw) return [];
  const out: string[] = [];
  for (const entry of raw.split(",").map(part => part.trim()).filter(Boolean)) {
    try {
      const parsed = new URL(entry);
      if ((parsed.protocol === "http:" || parsed.protocol === "https:") && parsed.pathname === "/" && !parsed.search && !parsed.hash) out.push(parsed.origin);
      else problems.push(`${name} has "${entry}"; each entry must be an origin (scheme://host[:port]), separated by commas.`);
    } catch {
      problems.push(`${name} has "${entry}", which is not an origin; each entry must look like https://example.com.`);
    }
  }
  return out;
}

/** Reads and checks every setting at once. Throws EnvError listing every problem (never a secret's value). */
export function readEnv(source: Source = process.env): ServerEnv {
  const problems: string[] = [];
  const production = source.NODE_ENV === "production";

  const appId = value(source, "APP_ID") ?? appConfig.appId;
  if (!APP_ID_PATTERN.test(appId)) {
    problems.push(`APP_ID is "${appId}"; an app_id is 2 to 40 characters of a-z, 0-9, "-" and "_" (the one Silicon Apps gave this app).`);
  }

  const appSecret = value(source, "APP_SECRET");
  if (!appSecret) {
    problems.push(`APP_SECRET is not set. It is the app secret of "${appId}" (sa_app_…), shown once when the app was created in Silicon Apps; set it on the server only.`);
  } else if (!appSecret.startsWith("sa_app_")) {
    problems.push(`APP_SECRET does not look like a Silicon Accounts app secret: those start with "sa_app_". Copy the secret of "${appId}" exactly.`);
  }

  for (const [former, name] of Object.entries(RENAMED)) {
    if (value(source, former)) problems.push(`${former} is no longer read. Set ${name} instead and remove ${former}.`);
  }
  /** An address: the setting when there is one, else the hosted service's. Null (and a problem) for a malformed one. */
  const checked = (name: string, kind: "origin" | "base", fallback: string) => {
    const raw = value(source, name);
    return raw ? url(name, raw, kind, production, problems, fallback) : fallback;
  };
  const address = (name: string, kind: "origin" | "base", fallback: string) => checked(name, kind, fallback) ?? fallback;

  // Silicon Accounts. One setting is enough for another one than the hosted: its backend.
  const backend = checked("SILICON_ACCOUNTS_BACKEND_URL", "origin", ACCOUNTS_BACKEND);
  const accountsApiUrl = backend ?? ACCOUNTS_BACKEND;
  const hosted = backend === ACCOUNTS_BACKEND;
  const pages = address("SILICON_ACCOUNTS_URL", "origin", ACCOUNTS);
  const accountsUrl = hosted || value(source, "SILICON_ACCOUNTS_URL") ? pages : null;
  if (hosted && pages !== ACCOUNTS) {
    problems.push(`SILICON_ACCOUNTS_URL is "${pages}", another Silicon Accounts than the hosted one. Set SILICON_ACCOUNTS_BACKEND_URL to its backend.`);
  }
  const appApiUrl = `${address("SILICON_REMIND_BACKEND_URL", "origin", REMIND_BACKEND)}${REMIND_API_BASE}`;

  const sessionSecret = value(source, "SESSION_SECRET");
  if (!sessionSecret) {
    problems.push("SESSION_SECRET is not set. It seals the session cookies: at least 32 random bytes, for example the output of: openssl rand -base64 48");
  } else {
    const bytes = Buffer.byteLength(sessionSecret, "utf8");
    if (bytes < 32) problems.push(`SESSION_SECRET is ${bytes} bytes; it must be at least 32. Generate one with: openssl rand -base64 48`);
  }

  const own = value(source, "SILICON_REMIND_URL");
  const publicUrl = own
    ? url("SILICON_REMIND_URL", own, "origin", production, problems, REMIND)
    : (problems.push("SILICON_REMIND_URL is not set. Set it to this site's own origin, for example http://127.0.0.1:4260; Silicon Accounts sends sign-ins back to {SILICON_REMIND_URL}/auth/callback."), null);

  const links: SiteLinks = {
    docs: address("SILICON_REMIND_DOCS_URL", "base", REMIND_DOCS),
    store: storePage(address("SILICON_APPS_URL", "base", APPS)),
    ting: address("SILICON_TING_URL", "base", TING),
  };
  const irisUrl = address("SILICON_IRIS_URL", "origin", IRIS);

  const extraImgOrigins = origins("EXTRA_IMG_ORIGINS", value(source, "EXTRA_IMG_ORIGINS"), problems);
  const extraOrigins = origins("EXTRA_ORIGINS", value(source, "EXTRA_ORIGINS"), problems);

  if (problems.length || !appSecret || !sessionSecret || !publicUrl) {
    throw new EnvError(problems.length ? problems : ["The environment could not be read."]);
  }
  return { appId, appSecret, accountsUrl, accountsApiUrl, appApiUrl, sessionSecret, publicUrl, links, irisUrl, extraImgOrigins, extraOrigins, production };
}

export const KEYS = [
  "NODE_ENV", "APP_ID", "APP_SECRET", "SESSION_SECRET", "EXTRA_IMG_ORIGINS", "EXTRA_ORIGINS",
  "SILICON_REMIND_URL", "SILICON_REMIND_BACKEND_URL", "SILICON_ACCOUNTS_BACKEND_URL", "SILICON_ACCOUNTS_URL",
  "SILICON_IRIS_URL", "SILICON_REMIND_DOCS_URL", "SILICON_APPS_URL", "SILICON_TING_URL",
  ...Object.keys(RENAMED),
];
let cached: { fingerprint: string; env: ServerEnv } | null = null;

/** The checked settings (cached until the environment changes). Throws EnvError like readEnv. */
export function serverEnv(): ServerEnv {
  const fingerprint = KEYS.map(key => process.env[key] ?? "").join("\u0000");
  if (cached?.fingerprint === fingerprint) return cached.env;
  const env = readEnv(process.env);
  cached = { fingerprint, env };
  return env;
}

/** The redirect URI registered for this app at Silicon Accounts: exactly {SILICON_REMIND_URL}/auth/callback. */
export const callbackUrl = (env: ServerEnv = serverEnv()) => `${env.publicUrl}/auth/callback`;

/** Cookies are Secure and `__Host-` prefixed when this site is served over https. */
export const secureCookies = (env: ServerEnv = serverEnv()) => env.publicUrl.startsWith("https://");

/** HTTP Basic credentials of this app (the code exchange, refresh, revoke). */
export function basicAuth(env: ServerEnv = serverEnv()): string {
  return `Basic ${Buffer.from(`${env.appId}:${env.appSecret}`, "utf8").toString("base64")}`;
}

/** Origins allowed to send state-changing requests: this site, EXTRA_ORIGINS, and its loopback twin in development. */
export function allowedOrigins(env: ServerEnv = serverEnv()): Set<string> {
  const out = new Set<string>([env.publicUrl, ...env.extraOrigins]);
  if (!env.production) {
    const own = new URL(env.publicUrl);
    if (LOOPBACK.has(own.hostname)) for (const host of ["localhost", "127.0.0.1"]) out.add(`${own.protocol}//${host}${own.port ? `:${own.port}` : ""}`);
  }
  return out;
}
