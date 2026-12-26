// Every Team of Silicons address the docs site itself uses. The manuals in ../docs name the hosted services in their
// examples. This site is static files, so these are read when it is built.
const address = (name, fallback) => {
  const url = new URL(process.env[name]?.trim() || fallback);
  if (url.protocol !== "https:" && !["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))
    throw new Error(`${name} must use https (plain http is only for this machine)`);
  return url.href.replace(/\/+$/, "");
};
/** Where these docs are served. */
export const DOCS = address("SILICON_REMIND_DOCS_URL", "https://docs.remind.teamofsilicons.com");
/** Remind's website, for "Open Remind". */
export const REMIND = address("SILICON_REMIND_URL", "https://remind.teamofsilicons.com");
