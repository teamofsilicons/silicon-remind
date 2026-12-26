// What the tests share: signing in, calling a copy of Remind, and waiting.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";

export { assert, randomUUID };
export const COPIES = [process.env.API_1, process.env.API_2];
export const pause = (ms) => new Promise((done) => setTimeout(done, ms));

const CUSTODIAN = { uuid: "Ada", id: "c:ada" };
export const ADA = { uuid: "Ada", kind: "carbon", id: "c:ada", name: "Ada" };
/** A Silicon that Ada looks after. */
export const silicon = (name) => ({ uuid: name, kind: "silicon", id: `si:${name.toLowerCase()}`, name, custodian: CUSTODIAN });

/** Asks the stand-ins. */
export async function stand(path, body) {
  const response = await fetch(`http://127.0.0.1:9000/test/${path}`, {
    method: body === undefined ? "GET" : "POST",
    headers: { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  assert.equal(response.status, 200, `the stand-ins refused ${path}`);
  return response.json();
}

export async function signIn(account, changes) {
  await stand("accounts", [account]);
  return (await stand("token", { uuid: account.uuid, changes })).token;
}

/** One request to a copy. `key` is the key of a test environment. */
export async function call(copy, method, path, { token, proof, key, body, raw, headers = {} } = {}) {
  const response = await fetch(copy + path, {
    method,
    headers: {
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(proof ? { authorization: `Proof ${proof}` } : {}),
      ...(key ? { "x-remind-test-key": key } : {}),
      ...(body === undefined ? {} : { "content-type": "application/json" }),
      ...headers,
    },
    body: raw ?? (body === undefined ? undefined : JSON.stringify(body)),
    signal: AbortSignal.timeout(20_000),
  });
  const text = await response.text();
  let answer = null;
  try {
    answer = text ? JSON.parse(text) : null;
  } catch {
    answer = { text };
  }
  return { status: response.status, body: answer, code: answer?.error?.code, headers: response.headers };
}

/** Calls and insists on the status. */
export async function expect(status, copy, method, path, options) {
  const response = await call(copy, method, path, options);
  assert.equal(response.status, status, `${method} ${path} on ${copy}: ${response.status} ${JSON.stringify(response.body)}`);
  return response;
}

export const reminder = (text, more = {}) => ({ text, kind: "one_time", cron: "* * * * *", timezone: "UTC", ...more });

export async function remind(copy, token, body, options = {}) {
  const headers = { "idempotency-key": randomUUID(), ...options.headers };
  return (await expect(201, copy, "POST", "/api/v2/schedules", { token, body, ...options, headers })).body;
}

/** Waits for the next full minute when less than `seconds` are left of this one, so that all reminders made now are due together. */
export async function together(seconds) {
  const left = 60_000 - (Date.now() % 60_000);
  if (left < seconds * 1000) await pause(left + 100);
}

/** Sends an event of Silicon Accounts to a copy, signed. */
export async function event(copy, type, data, { id = randomUUID(), secret } = {}) {
  const { raw, headers } = await stand("event", { event_id: id, type, data, secret });
  return call(copy, "POST", "/webhook/", { raw, headers });
}

/** Asks until the answer is truthy. */
export async function until(what, seconds, ask, every = 250) {
  const end = Date.now() + seconds * 1000;
  for (;;) {
    const answer = await ask();
    if (answer) return answer;
    assert.ok(Date.now() < end, `waited ${seconds} s for ${what}`);
    await pause(every);
  }
}

export const calls = async () => (await stand("calls")).calls;

/** How often each webhook and Ting got each reminder: "hook NAME ID" -> times. */
export function counts(list) {
  const times = new Map();
  for (const { kind, name, id } of list) times.set(`${kind} ${name} ${id}`, (times.get(`${kind} ${name} ${id}`) ?? 0) + 1);
  return times;
}

/** Waits until these reminders are delivered, and returns their executions. Asks once a second: Remind takes 300 requests a minute. */
export async function delivered(copy, token, schedules, seconds) {
  const executions = [];
  for (const schedule of schedules) {
    executions.push(await until(`the delivery of ${schedule.id}`, seconds, async () => {
      const { body } = await expect(200, copy, "GET", `/api/v2/schedules/${schedule.id}/executions`, { token });
      return body.items.find((item) => item.status === "delivered");
    }, 1000));
  }
  return executions;
}

/** Runs the test named on the command line. */
export async function run(tests) {
  const name = process.argv[2];
  assert.ok(tests[name], `no test "${name}"; there are ${Object.keys(tests).join(", ")}`);
  const start = Date.now();
  try {
    const note = await tests[name](...process.argv.slice(3));
    console.log(`PASS ${name} (${((Date.now() - start) / 1000).toFixed(1)} s)${note ? `: ${note}` : ""}`);
  } catch (error) {
    console.log(`FAIL ${name}: ${error.message}`);
    process.exitCode = 1;
  }
}
