/**
 * This site's public addresses for metadata and the public files (robots.txt, the sitemap, llms.txt, the social image),
 * and the other Team of Silicons pages it links to. They never throw: a server without its environment still answers its
 * public files (the boot check and proxy.ts report the missing settings), with this machine's address in place of the
 * site's own.
 */
import { ACCOUNTS } from "../endpoints";
import { accountsPages } from "./accounts";
import { DEFAULT_LINKS, serverEnv, type SiteLinks } from "./env";

export type { SiteLinks };

export function publicOrigin(): string {
  try {
    return serverEnv().publicUrl;
  } catch {
    return `http://localhost:${process.env.PORT || "4260"}`;
  }
}

/** The docs, the store page and Ting, as this deployment names them. */
export function siteLinks(): SiteLinks {
  try {
    return serverEnv().links;
  } catch {
    return DEFAULT_LINKS;
  }
}

/** Silicon Accounts' public origin (where a Carbon manages their account). */
export async function accountsOrigin(): Promise<string> {
  try {
    const env = serverEnv();
    return await accountsPages(env).then(pages => pages.origin, () => env.accountsApiUrl);
  } catch {
    return ACCOUNTS;
  }
}
