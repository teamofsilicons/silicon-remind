// Does every reminder arrive, once, and on time? Runs the real programs against a real PostgreSQL and the stand-ins for
// Silicon Accounts, Ting and webhooks in deploy/pods/test/stand-ins.mjs. Nothing real is contacted.
//
//   BIN=target/release node testing/delivery/run.mjs            # all tests
//   BIN=target/release node testing/delivery/run.mjs burst kill # some of them, by the names in `tests` below
//
// It needs the programs remind-api, remind-worker and remind-migrate, `psql`, and a PostgreSQL that may be used for tests,
// with pg_stat_statements loaded: REMIND_TEST_POSTGRES_URL, a superuser's address without parameters. It drops and creates
// the database `remind_delivery` there.
import { execFileSync, spawn } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const BIN = resolve(process.env.BIN ?? "target/release");
const ADMIN = process.env.REMIND_TEST_POSTGRES_URL ?? "postgres://postgres:postgres@127.0.0.1:5432/postgres";
const DATABASE = Object.assign(new URL(ADMIN), { pathname: "/remind_delivery" }).href;
const STAND = Number(process.env.PORT ?? 9188);
const OUTSIDE = `http://127.0.0.1:${STAND}`;
const API = `http://127.0.0.1:${STAND + 1}`;
const PATH = process.env.API_PATH ?? "/api/v2";
const KEYRING = JSON.stringify({ 1: randomBytes(32).toString("base64url") });
let nextPort = STAND + 2;

const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const sql = (query, database = DATABASE) =>
  execFileSync("psql", ["-X", "-q", "-At", "-v", "ON_ERROR_STOP=1", "-d", database, "-c", query], { encoding: "utf8", maxBuffer: 1e9, env: { ...process.env, PGOPTIONS: "-c client_min_messages=warning" } }).trim();
const stand = async (what, body = {}) =>
  (await fetch(`${OUTSIDE}/test/${what}`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) })).json();

const settings = (more = {}) => ({
  PATH: process.env.PATH,
  REMIND_ENVIRONMENT: "development",
  REMIND_BIND_ADDR: new URL(API).host,
  REMIND_DATABASE_URL: DATABASE,
  REMIND_MIGRATOR_DATABASE_URL: DATABASE,
  REMIND_APP_SECRET: "only-for-this-test-0123456789abcdef",
  REMIND_ACCOUNTS_WEBHOOK_SECRET: "whsec_only_for_this_test_0123456789abcdef",
  REMIND_ENCRYPTION_CURRENT_VERSION: "1",
  REMIND_ENCRYPTION_KEYRING: KEYRING,
  SILICON_REMIND_BACKEND_URL: API,
  SILICON_ACCOUNTS_BACKEND_URL: OUTSIDE,
  SILICON_TING_BACKEND_URL: OUTSIDE,
  REMIND_LOG_FILTER: process.env.REMIND_LOG_FILTER ?? "silicon_remind=error",
  ...more,
});

const running = new Set();
function start(program, args, env) {
  const child = spawn(program, args, { env, stdio: ["ignore", process.env.LOG ? "inherit" : "ignore", "inherit"], cwd: "/" });
  running.add(child);
  child.once("exit", () => running.delete(child));
  return child;
}
const worker = (more) => start(`${BIN}/remind-worker`, [], settings({ REMIND_WORKER_OPERATIONAL_BIND_ADDR: `127.0.0.1:${nextPort++}`, ...more }));
async function stop(child, signal = "SIGTERM") {
  if (!running.has(child)) return;
  const gone = new Promise((done) => child.once("exit", done));
  child.kill(signal);
  await gone;
}

async function call(token, method, path, body) {
  const response = await fetch(`${API}${PATH}${path}`, {
    method,
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json", "idempotency-key": randomUUID() },
    body: body && JSON.stringify(body),
  });
  const text = await response.text();
  return { status: response.status, body: text ? JSON.parse(text) : null };
}
async function must(status, answer) {
  const got = await answer;
  if (got.status !== status) throw new Error(`expected ${status}, got ${got.status}: ${JSON.stringify(got.body)}`);
  return got.body;
}

/** A new Silicon that is signed in and has opened Remind once. */
async function silicon(name) {
  const uuid = randomUUID();
  await stand("accounts", [{ uuid, kind: "silicon", id: `si:${name}`, name, custodian: null }]);
  const { token } = await stand("token", { uuid });
  await must(200, call(token, "GET", "/auth/me"));
  return { uuid, token, name };
}

/** `count` reminders of one Silicon, far in the future. The first is made by the API, the others are copies of it. */
async function reminders(who, count = 1) {
  const { id } = await must(201, call(who.token, "POST", "/schedules", { text: who.name, kind: "recurring", cron: "0 0 1 1 *", timezone: "UTC" }));
  const columns = sql(`SELECT string_agg(quote_ident(column_name), ',') FROM information_schema.columns
    WHERE table_schema = 'public' AND table_name = 'schedules' AND column_name <> 'id' AND is_generated = 'NEVER'`);
  if (count > 1) sql(`INSERT INTO schedules (id, ${columns}) SELECT gen_random_uuid(), ${columns} FROM schedules, generate_series(2, ${count}) WHERE id = '${id}'`);
  return `owner_principal_id = (SELECT owner_principal_id FROM schedules WHERE id = '${id}')`;
}
const webhook = (who, name, options) => must(201, call(who.token, "POST", "/webhooks", { endpoint_url: `${OUTSIDE}/hook/${name}?${options}` }));
/** Sets when reminders are due, and says so as the API does. */
const due = (which, when) => sql(`UPDATE schedules SET next_run_at = ${when} WHERE ${which}`);
const seconds = (count) => `clock_timestamp() + interval '${count} seconds'`;

const arrived = async (kind = "ting") => (await stand("calls")).calls.filter((one) => one.kind === kind);
const lateness = (one) => {
  const body = JSON.parse(one.request.body);
  return one.arrived - Date.parse(body.data?.scheduled_for ?? body.payload?.scheduled_for ?? body.scheduled_for);
};
const statements = () => Number(sql(`SELECT coalesce(sum(calls), 0) FROM pg_stat_statements s JOIN pg_database d ON d.oid = s.dbid
  WHERE d.datname = 'remind_delivery' AND query NOT LIKE '%pg_stat%'`, ADMIN));
const middle = (list) => [...list].sort((a, b) => a - b)[Math.floor(list.length / 2)];
const settled = (count) => sql(`SELECT count(*) = ${count} AND bool_and(status = 'delivered') FROM executions`) === "t";
async function until(what, limit, check) {
  for (const end = Date.now() + limit * 1000; ; await pause(50)) {
    const value = await check();
    if (value) return value;
    if (Date.now() > end) throw new Error(`waited ${limit} s for ${what}`);
  }
}
function limit(what, value, most) {
  if (!(value <= most)) throw new Error(`${what}: ${value}, may be ${most} at most`);
}

const tests = {
  /** Nothing to do costs almost nothing. */
  async idle() {
    const one = worker();
    await pause(3_000);
    const before = statements();
    await pause(30_000);
    const perSecond = (statements() - before) / 30;
    await stop(one);
    limit("statements a second", perSecond, 0.5);
    return `${perSecond.toFixed(2)} statements a second, ${Math.round(perSecond * 86_400).toLocaleString("en")} a day`;
  },
  /** Single reminders go out in the moment they are due. */
  async exact() {
    await reminders(await silicon("exact"), 40);
    const one = worker();
    await pause(2_000);
    sql(`UPDATE schedules s SET next_run_at = clock_timestamp() + interval '2 seconds' + n.k * interval '487 milliseconds'
      FROM (SELECT id, row_number() OVER (ORDER BY id) k FROM schedules) n WHERE n.id = s.id`);
    const late = (await until("40 tings", 60, async () => ((list) => list.length >= 40 && list)(await arrived()))).map(lateness);
    await stop(one);
    limit("middle delay in ms", middle(late), 60);
    limit("longest delay in ms", Math.max(...late), 1_000);
    if (Math.min(...late) < 0) throw new Error("a reminder came too early");
    return `40 reminders, late by ${Math.min(...late)} ms at best, ${middle(late)} in the middle, ${Math.max(...late)} at worst`;
  },
  /** Many fall due together. */
  async burst() {
    await reminders(await silicon("burst"), 1_000);
    const one = worker();
    await pause(2_000);
    const before = statements();
    due("true", seconds(0));
    const began = Date.now();
    const list = await until("1,000 tings", 120, async () => ((all) => all.length >= 1_000 && all)(await arrived()));
    const took = (Math.max(...list.map((each) => each.answered)) - began) / 1_000;
    await until("all delivered", 20, () => settled(1_000));
    const each = (statements() - before) / 1_000;
    await stop(one);
    if (new Set(list.map((ting) => ting.id)).size !== 1_000) throw new Error("some came twice");
    limit("seconds until the last one", took, 5);
    return `1,000 at once: the last one after ${took.toFixed(2)} s, about ${each.toFixed(1)} statements each`;
  },
  /** One Silicon's webhooks never answer. Another Silicon's reminder doesn't wait for them. */
  async dead() {
    const [bad, good] = [await silicon("bad"), await silicon("good")];
    for (let n = 0; n < 20; n++) await webhook(bad, `dead-${n}`, "delay=60000");
    await webhook(good, "good", "");
    const [theirs, others] = [await reminders(bad), await reminders(good)];
    const one = worker();
    await pause(2_000);
    due(theirs, seconds(0));
    due(others, seconds(3));
    const both = await until("the other Silicon's reminder", 30, async () => {
      const [ting] = (await arrived()).filter((each) => each.name === good.uuid);
      const [hook] = (await arrived("hook")).filter((each) => each.name === "good");
      return ting && hook && [ting, hook];
    }).finally(() => stop(one, "SIGKILL"));
    limit("delay in ms", Math.max(...both.map(lateness)), 1_000);
    return `behind 20 dead webhooks, another Silicon's ting came after ${lateness(both[0])} ms and its webhook after ${lateness(both[1])} ms`;
  },
  /** The same with a hundred reminders at once, whose webhooks never answer: the others keep their share. */
  async crowd() {
    const [bad, good] = [await silicon("crowd"), await silicon("calm")];
    for (let n = 0; n < 5; n++) await webhook(bad, `dead-${n}`, "delay=60000");
    await webhook(good, "calm", "");
    const [theirs, others] = [await reminders(bad, 100), await reminders(good, 20)];
    const one = worker();
    await pause(2_000);
    due(theirs, seconds(0));
    due(others, seconds(3));
    const hooks = await until("20 webhooks of the other Silicon", 30, async () =>
      ((list) => list.length >= 20 && list)((await arrived("hook")).filter((each) => each.name === "calm")),
    ).finally(() => stop(one, "SIGKILL"));
    limit("delay in ms", Math.max(...hooks.map(lateness)), 2_000);
    return `behind 100 reminders with dead webhooks, the last of another Silicon's 20 came after ${Math.max(...hooks.map(lateness))} ms`;
  },
  /** A worker is killed in the middle, again and again. */
  async kill() {
    const count = 400;
    await reminders(await silicon("kill"), count);
    await stand("ting", { delay: 300 });
    const claim = { REMIND_WORKER_LEASE_SECONDS: "45" };
    let first = worker(claim);
    const second = worker(claim);
    await pause(2_000);
    due("true", `clock_timestamp() + random() * interval '8 seconds'`);
    let kills = 0;
    for (; kills < 5; kills++) {
      await pause(1_200 + Math.random() * 700);
      await stop(first, "SIGKILL");
      first = worker(claim);
    }
    await until("all to be delivered", 120, () => settled(count));
    const ids = (await arrived()).map((each) => each.id);
    await stop(first);
    await stop(second);
    const lost = count - new Set(ids).size;
    if (lost) throw new Error(`${lost} never arrived`);
    return `${count} reminders, two workers, one killed ${kills} times: none lost, ${ids.length - count} came twice with the same id`;
  },
  /** Two workers side by side send everything once. */
  async two() {
    const who = await silicon("two");
    await webhook(who, "two", "delay=20");
    await reminders(who, 400);
    const pair = [worker(), worker()];
    await pause(2_000);
    due("true", seconds(0));
    await until("all to be delivered", 60, () => settled(400));
    for (const one of pair) await stop(one);
    for (const kind of ["ting", "hook"]) {
      const ids = (await arrived(kind)).map((each) => each.id);
      if (ids.length !== 400 || new Set(ids).size !== 400) throw new Error(`${ids.length} calls of ${kind} for 400 reminders`);
    }
    return "400 reminders, two workers: each arrived once at Ting and once at the webhook";
  },
  /** Ting is away for longer than eight tries take. The waits are shortened: 2 s at most instead of an hour. */
  async away() {
    const which = await reminders(await silicon("away"));
    await stand("ting", { away: true });
    const one = worker({ REMIND_RETRY_BASE_DELAY_SECONDS: "1", REMIND_RETRY_MAX_DELAY_SECONDS: "2", REMIND_RETRY_JITTER_PERCENT: "0" });
    await pause(1_500);
    due(which, seconds(0));
    await pause(25_000);
    const tries = sql("SELECT attempt_count FROM executions");
    await stand("ting", { away: false });
    const [ting] = await until("the reminder after the outage", 10, async () => ((list) => list.length && list)(await arrived())).finally(() => stop(one));
    return `Ting was away for 25 s and ${tries} tries: the reminder came ${(lateness(ting) / 1_000).toFixed(0)} s after its time`;
  },
  /** The database cuts the worker's connections, also the one on which it is told of changes. */
  async cut() {
    const who = await silicon("cut");
    const one = worker();
    await pause(2_000);
    sql("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'remind_delivery' AND pid <> pg_backend_pid()");
    await pause(3_000);
    due(await reminders(who), seconds(1));
    const [ting] = await until("the reminder", 10, async () => ((list) => list.length && list)(await arrived())).finally(() => stop(one));
    limit("delay in ms", lateness(ting), 1_000);
    return `after all connections were cut, the next reminder came after ${lateness(ting)} ms`;
  },
  /** What one request costs. */
  async request() {
    const who = await silicon("request");
    await must(200, call(who.token, "GET", "/schedules"));
    const [before, asked, began] = [statements(), await stand("asked"), Date.now()];
    for (let n = 0; n < 100; n++) await must(200, call(who.token, "GET", "/schedules"));
    const ms = (Date.now() - began) / 100;
    const each = (statements() - before) / 100;
    const questions = ((await stand("asked")).introspect - asked.introspect) / 100;
    limit("statements for one GET /schedules", each, 5);
    limit("questions to Accounts for one request", questions, 0.02);
    return `GET /schedules: ${each.toFixed(1)} statements, ${questions.toFixed(2)} questions to Accounts, ${ms.toFixed(1)} ms`;
  },
  /** Sign-outs arrive over the event stream (even when the worker was away), and Accounts away gives 503. */
  async signout() {
    // 1. Live TokenChecker sign-out on the sign_outs stream.
    const live = await silicon("live-out");
    await must(200, call(live.token, "GET", "/schedules"));
    await until("TokenChecker sign_outs stream", 10, async () =>
      (await stand("streams")).subscribers.some((key) => key.startsWith("sign_outs:")),
    );
    await stand("signout", { uuid: live.uuid, token: live.token, only_sign_outs: true });
    await until("TokenChecker forgets live token", 10, async () => {
      const answer = await call(live.token, "GET", "/schedules");
      return answer.status === 401 && answer.body?.error?.code === "token_revoked";
    });

    // 2. Worker EventReceiver catches a sign-out that happened while the worker was away (no /webhook/ call).
    const awayUser = await silicon("away-out");
    await must(200, call(awayUser.token, "GET", "/schedules"));
    const first = worker();
    await until("worker stream subscription and initial ack", 15, async () => {
      const s = await stand("streams");
      return s.subscriptions.some((sub) => sub.delivery === "stream" && sub.updates?.includes("custodian_change"))
        && s.acked["account_events:remind-worker"] !== undefined;
    });
    await stop(first);
    await pause(1_100);
    // Emit only on account_events (not sign_outs, not /webhook/), while worker is stopped.
    await stand("signout", { uuid: awayUser.uuid, only_account_events: true });
    const second = worker();
    try {
      await until("revoked_before recorded after worker returns", 15, () =>
        sql(`SELECT revoked_before IS NOT NULL FROM accounts WHERE uuid = '${awayUser.uuid}'`) === "t",
      );
      const refused = await call(awayUser.token, "GET", "/schedules");
      if (refused.status !== 401 || refused.body?.error?.code !== "token_revoked") {
        throw new Error(`expected 401 token_revoked after worker reconnected, got ${refused.status}: ${JSON.stringify(refused.body)}`);
      }
    } finally {
      await stop(second);
    }

    // 3. Accounts away returns 503 for an unknown token and for live-checked deletes.
    const fresh = await silicon("away-503");
    const { token: freshToken } = await stand("token", { uuid: fresh.uuid });
    await stand("accounts_away", { away: true });
    try {
      const read = await call(freshToken, "GET", "/schedules");
      if (read.status !== 503) throw new Error(`expected 503 when Accounts is away, got ${read.status}`);
      const del = await call(fresh.token, "DELETE", `/schedules/${randomUUID()}`);
      if (del.status !== 503) throw new Error(`expected 503 on DELETE when Accounts is away, got ${del.status}`);
    } finally {
      await stand("accounts_away", { away: false });
    }
    return "live sign-out arrived, sign-out while worker was away arrived on reconnect, Accounts away returned 503";
  },
};

const names = process.argv.slice(2);
for (const name of names) if (!tests[name]) throw new Error(`no test ${name}; there are ${Object.keys(tests).join(", ")}`);
let failed = 0;
try {
  sql("CREATE EXTENSION IF NOT EXISTS pg_stat_statements", ADMIN);
  sql("DROP DATABASE IF EXISTS remind_delivery WITH (FORCE)", ADMIN);
  sql("CREATE DATABASE remind_delivery", ADMIN);
  execFileSync(`${BIN}/remind-migrate`, [], { env: settings(), cwd: "/", stdio: ["ignore", "ignore", "inherit"] });
  const stands = fileURLToPath(new URL("../../deploy/pods/test/stand-ins.mjs", import.meta.url));
  start(process.execPath, [stands], { ...process.env, PORT: String(STAND), ACCOUNTS: OUTSIDE });
  await until("the stand-ins", 10, () => stand("asked").catch(() => false));
  start(`${BIN}/remind-api`, [], settings());
  await until("the API", 20, () => fetch(`${API}/healthz`).then((answer) => answer.ok, () => false));
  for (const name of names.length ? names : Object.keys(tests)) {
    await stand("forget");
    await stand("ting", { away: false, delay: 20 });
    sql("TRUNCATE executions CASCADE; DELETE FROM schedules");
    try {
      console.log(`PASS ${name}: ${await tests[name]()}`);
    } catch (error) {
      failed++;
      console.log(`FAIL ${name}: ${String(error.message).slice(0, 600)}`);
    }
  }
} finally {
  for (const child of running) child.kill("SIGKILL");
}
if (failed) console.log(`${failed} failed`);
process.exit(failed ? 1 : 0);
