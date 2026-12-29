/**
 * Every Team of Silicons address this site knows. Nothing else in the site spells one out.
 *
 * Calls go to `backend.<app>`, from this site's server only; the browser loads nothing from other addresses but profile
 * photos. Links a person opens stay on `<app>`. These are defaults: the server's environment replaces each of them
 * without a new build (lib/server/env.ts), so pages take their links from the server (lib/server/site.ts) and never
 * from here.
 */

/** Backends: where this site's server sends its calls. */
export const REMIND_BACKEND = "https://backend.remind.teamofsilicons.com";
export const ACCOUNTS_BACKEND = "https://backend.accounts.teamofsilicons.com";

/** Pages. `ACCOUNTS` is also the name (`iss`) in Silicon Accounts' tokens: compared, never built from its backend. */
export const REMIND = "https://remind.teamofsilicons.com";
export const REMIND_DOCS = "https://docs.remind.teamofsilicons.com";
export const ACCOUNTS = "https://accounts.teamofsilicons.com";
export const APPS = "https://apps.teamofsilicons.com";
export const TING = "https://ting.teamofsilicons.com";
/** Default profile photos stay on Iris' own address; uploaded ones come from Silicon Accounts' backend. */
export const IRIS = "https://iris.teamofsilicons.com";

/** Where Remind's API lives under its backend. */
export const REMIND_API_BASE = "/api/v2";
