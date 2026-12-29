/** The boot check: every setting read at once, one exact sentence per problem, never a secret's value. */
import assert from "node:assert/strict";
import { test } from "node:test";
import { allowedOrigins, callbackUrl, EnvError, readEnv, secureCookies } from "../lib/server/env";
import { ACCOUNTS, ACCOUNTS_BACKEND } from "../lib/endpoints";
import { TEST_ENV } from "./env";

const read = (overrides: Record<string, string | undefined>) => {
  const source: Record<string, string | undefined> = { ...TEST_ENV, ...overrides };
  for (const [key, value] of Object.entries(overrides)) if (value === undefined) delete source[key];
  return readEnv(source);
};

const problemsOf = (overrides: Record<string, string | undefined>): string[] => {
  try {
    read(overrides);
  } catch (error) {
    assert.ok(error instanceof EnvError, `expected an EnvError, got ${error}`);
    return error.problems;
  }
  assert.fail("expected the environment to be refused");
};

test("a complete environment is read and normalised", () => {
  const env = read({ SILICON_ACCOUNTS_URL: "http://localhost:9590/", SILICON_REMIND_BACKEND_URL: "http://127.0.0.1:4261/" });
  assert.equal(env.appId, "remind");
  assert.equal(env.accountsUrl, "http://localhost:9590");
  assert.equal(env.accountsApiUrl, "http://127.0.0.1:9589");
  assert.equal(env.appApiUrl, "http://127.0.0.1:4261/api/v2");
  assert.equal(env.publicUrl, "http://127.0.0.1:4260");
  assert.equal(callbackUrl(env), "http://127.0.0.1:4260/auth/callback");
  assert.equal(secureCookies(env), false);
});

test("APP_ID defaults to lib/app.config.ts, and every address but this site's own to the hosted services", () => {
  const env = read({ APP_ID: undefined, SILICON_ACCOUNTS_URL: undefined, SILICON_ACCOUNTS_BACKEND_URL: undefined, SILICON_REMIND_BACKEND_URL: undefined });
  assert.equal(env.appId, "remind");
  assert.equal(env.accountsApiUrl, "https://backend.accounts.teamofsilicons.com");
  assert.equal(env.accountsUrl, "https://accounts.teamofsilicons.com");
  assert.equal(env.appApiUrl, "https://backend.remind.teamofsilicons.com/api/v2");
  assert.equal(env.irisUrl, "https://iris.teamofsilicons.com");
  assert.deepEqual(env.links, { docs: "https://docs.remind.teamofsilicons.com", store: "https://apps.teamofsilicons.com/apps/remind", ting: "https://ting.teamofsilicons.com" });
});

test("somebody's own Silicon Accounts needs only its backend", () => {
  const accounts = (overrides: Record<string, string>) => {
    const env = read({ SILICON_ACCOUNTS_URL: undefined, SILICON_ACCOUNTS_BACKEND_URL: undefined, ...overrides });
    return [env.accountsApiUrl, env.accountsUrl];
  };
  const own = "https://backend.accounts.example";
  assert.deepEqual(accounts({ SILICON_ACCOUNTS_BACKEND_URL: own }), [own, null], "the pages are read from that backend");
  assert.deepEqual(accounts({ SILICON_ACCOUNTS_BACKEND_URL: own, SILICON_ACCOUNTS_URL: "https://accounts.example" }), [own, "https://accounts.example"]);
  assert.deepEqual(accounts({ SILICON_ACCOUNTS_BACKEND_URL: ACCOUNTS_BACKEND }), [ACCOUNTS_BACKEND, ACCOUNTS]);
  assert.deepEqual(problemsOf({ SILICON_ACCOUNTS_URL: "https://accounts.example", SILICON_ACCOUNTS_BACKEND_URL: undefined }), [
    'SILICON_ACCOUNTS_URL is "https://accounts.example", another Silicon Accounts than the hosted one. Set SILICON_ACCOUNTS_BACKEND_URL to its backend.',
  ]);
});

test("every address changes with one setting", () => {
  const env = read({
    SILICON_REMIND_URL: "http://127.0.0.1:4299", SILICON_REMIND_BACKEND_URL: "https://backend.remind.example", SILICON_IRIS_URL: "https://iris.example",
    SILICON_REMIND_DOCS_URL: "https://docs.example/remind/", SILICON_APPS_URL: "https://apps.example", SILICON_TING_URL: "https://ting.example",
  });
  assert.equal(env.publicUrl, "http://127.0.0.1:4299");
  assert.equal(env.appApiUrl, "https://backend.remind.example/api/v2");
  assert.deepEqual(env.links, { docs: "https://docs.example/remind", store: "https://apps.example/apps/remind", ting: "https://ting.example" });
  assert.equal(env.irisUrl, "https://iris.example");
});

test("a name from before stops the start and says what replaces it", () => {
  assert.deepEqual(problemsOf({ PUBLIC_URL: "https://remind.example", ACCOUNTS_URL: ACCOUNTS }), [
    "PUBLIC_URL is no longer read. Set SILICON_REMIND_URL instead and remove PUBLIC_URL.",
    "ACCOUNTS_URL is no longer read. Set SILICON_ACCOUNTS_URL instead and remove ACCOUNTS_URL.",
  ]);
  assert.equal(problemsOf({ APP_API_URL: "http://api:8080/api/v2", ACCOUNTS_API_URL: ACCOUNTS }).length, 2);
});

test("every missing setting is named at once, with what to set", () => {
  const problems = problemsOf({ APP_SECRET: undefined, SESSION_SECRET: undefined, SILICON_REMIND_URL: undefined });
  assert.equal(problems.length, 3);
  assert.match(problems[0]!, /^APP_SECRET is not set\. It is the app secret of "remind" \(sa_app_…\)/);
  assert.match(problems[1]!, /^SESSION_SECRET is not set\. .*openssl rand -base64 48$/);
  assert.match(problems[2]!, /^SILICON_REMIND_URL is not set\. .*\{SILICON_REMIND_URL\}\/auth\/callback\.$/);
  const error = (() => { try { read({ SILICON_REMIND_URL: undefined }); } catch (failure) { return failure as EnvError; } })()!;
  assert.match(error.message, /^Remind cannot start: one setting is missing or wrong\.\n {2}- SILICON_REMIND_URL is not set\./);
});

test("malformed values are refused with the reason, and secrets are never echoed", () => {
  const secret = "not-a-secret-value-123";
  const problems = problemsOf({ APP_SECRET: secret, SESSION_SECRET: "too short", APP_ID: "Remind!" });
  assert.ok(problems.some(problem => problem.startsWith('APP_ID is "Remind!"; an app_id is 2 to 40 characters')));
  assert.ok(problems.includes('APP_SECRET does not look like a Silicon Accounts app secret: those start with "sa_app_". Copy the secret of "Remind!" exactly.'));
  assert.ok(problems.includes("SESSION_SECRET is 9 bytes; it must be at least 32. Generate one with: openssl rand -base64 48"));
  assert.ok(!problems.join(" ").includes(secret), "the secret's value never appears");
  assert.ok(!problems.join(" ").includes("too short"), "the session secret's value never appears");
});

test("URLs must be http(s) origins where an origin is meant", () => {
  assert.deepEqual(problemsOf({ SILICON_ACCOUNTS_URL: "accounts.teamofsilicons.com" }), ['SILICON_ACCOUNTS_URL is "accounts.teamofsilicons.com", which is not a URL. Set it to something like https://accounts.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ SILICON_REMIND_URL: "https://example.test/app" }), ['SILICON_REMIND_URL is "https://example.test/app"; it must be an origin alone (scheme://host[:port]) without the path "/app", like https://remind.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ SILICON_ACCOUNTS_BACKEND_URL: "ftp://accounts.example" }), ['SILICON_ACCOUNTS_BACKEND_URL is "ftp://accounts.example"; it must start with https:// (or http:// for a local stack), like https://backend.accounts.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ SILICON_REMIND_BACKEND_URL: "https://user:pw@api.example" }), ['SILICON_REMIND_BACKEND_URL is "https://user:pw@api.example"; it must not carry credentials, a query or a #fragment. Set it to something like https://backend.remind.teamofsilicons.com.']);
  assert.deepEqual(problemsOf({ EXTRA_IMG_ORIGINS: "http://127.0.0.1:9594, nope" }), ['EXTRA_IMG_ORIGINS has "nope", which is not an origin; each entry must look like https://example.com.']);
});

test("production needs https outside loopback", () => {
  assert.deepEqual(problemsOf({ NODE_ENV: "production", SILICON_REMIND_URL: "http://remind.example" }), ['SILICON_REMIND_URL is "http://remind.example"; in production it must use https:// (plain http is only for localhost and 127.0.0.1).']);
  for (const name of ["SILICON_REMIND_BACKEND_URL", "SILICON_ACCOUNTS_BACKEND_URL", "SILICON_ACCOUNTS_URL", "SILICON_REMIND_DOCS_URL"]) {
    assert.deepEqual(problemsOf({ NODE_ENV: "production", [name]: "http://plain.example" }), [`${name} is "http://plain.example"; in production it must use https:// (plain http is only for localhost and 127.0.0.1).`]);
  }
  const env = read({ NODE_ENV: "production", SILICON_REMIND_URL: "https://remind.teamofsilicons.com", SILICON_ACCOUNTS_URL: undefined, SILICON_ACCOUNTS_BACKEND_URL: undefined });
  assert.equal(secureCookies(env), true);
  assert.equal(env.production, true);
  // A local production run (next start on a loopback address) is fine.
  assert.equal(read({ NODE_ENV: "production" }).publicUrl, "http://127.0.0.1:4260");
});

test("the same-origin guard accepts this site, EXTRA_ORIGINS and, in development, its loopback twin", () => {
  const dev = allowedOrigins(read({ EXTRA_ORIGINS: "https://remind.example" }));
  assert.ok(dev.has("http://127.0.0.1:4260"));
  assert.ok(dev.has("http://localhost:4260"));
  assert.ok(dev.has("https://remind.example"));
  assert.ok(!dev.has("http://localhost:4261"));
  const production = allowedOrigins(read({ NODE_ENV: "production", SILICON_REMIND_URL: "https://remind.example" }));
  assert.deepEqual([...production], ["https://remind.example"]);
});
