// Every API call of openapi.yaml over HTTP in four ways: normal, without sign-in, with somebody
// else's sign-in and with wrong input. A call that is added to openapi.yaml and not here fails.
import { createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import {
  ADA, COPIES, assert, call, calls, delivered, event, expect, randomUUID, reminder, remind, run, signIn, silicon,
  stand, until,
} from "./client.mjs";

const EVE = { uuid: "Eve", kind: "carbon", id: "c:eve", name: "Eve" };
const ZED = { uuid: "Zed", kind: "carbon", id: "c:zed", name: "Zed" };
const MALLORY = { uuid: "Mallory", kind: "silicon", id: "si:mallory", name: "Mallory", custodian: { uuid: "Eve", id: "c:eve" } };
const WAYS = ["normal", "without sign-in", "somebody else", "wrong input"];
const YEARLY = { kind: "recurring", cron: "0 9 1 1 *" };

/** The calls of openapi.yaml, as "GET /path". */
function documented() {
  const found = [];
  let path = "";
  let inside = false;
  for (const line of readFileSync("/test/openapi.yaml", "utf8").split("\n")) {
    if (/^[a-z]/.test(line)) inside = line.startsWith("paths:");
    if (!inside) continue;
    path = line.match(/^ {2}(\/[^:]*):/)?.[1] ?? path;
    const method = line.match(/^ {4}(get|post|put|patch|delete):/)?.[1];
    if (method) found.push(`${method.toUpperCase()} ${path}`);
  }
  return found;
}

const done = new Map(); // "GET /path" -> the ways that were tried
const problems = [];
let turn = 0;

/** One request in one way, at the copies in turn. `also` looks closer at the answer. */
async function way(operation, name, status, path, options = {}, also = undefined) {
  const [method] = operation.split(" ");
  const own = /^\/(api|health|readyz|webhook\/)/.test(path) ? path : `/api/v2${path}`;
  const answer = await call(COPIES[(turn += 1) % 2], method, own, { ...options, headers: { "idempotency-key": randomUUID(), ...options.headers } });
  done.set(operation, new Set([...(done.get(operation) ?? []), name]));
  try {
    assert.ok([status].flat().includes(answer.status), `${answer.status} instead of ${status}: ${JSON.stringify(answer.body)}`);
    if (answer.status >= 400) assert.ok(answer.code, "an error without a code");
    await also?.(answer);
  } catch (error) {
    problems.push(`${operation}, ${name}: ${error.message.split("\n")[0]}`);
  }
  return answer.body;
}

/** A call that needs a sign-in: the one without it is the same request and must get 401. */
async function ways(operation, path, options, { ok, check, other, wrong }) {
  const { token, proof, ...anonymous } = options;
  await way(operation, "without sign-in", 401, path, anonymous);
  await way(operation, "somebody else", other[0], other[2]?.path ?? path, { ...options, ...other[1] }, other[3]);
  await way(operation, "wrong input", wrong[0], wrong[2]?.path ?? path, { ...options, ...wrong[1] });
  return way(operation, "normal", ok, path, options, check);
}

const OLD_VERSION = { headers: { "x-remind-api-version": "1" } };
const has = (id) => (answer) => assert.ok(JSON.stringify(answer.body).includes(id), `${id} is missing`);
const lacks = (id) => (answer) => assert.ok(!JSON.stringify(answer.body).includes(id), `${id} is visible to somebody else`);

await run({
  async api() {
    const ada = await signIn(ADA);
    const eve = await signIn(EVE);
    const zed = await signIn(ZED);
    const scout = await signIn(silicon("Scout"));
    const mallory = await signIn(MALLORY);
    for (const token of [ada, eve, zed, scout, mallory]) await expect(200, COPIES[0], "GET", "/api/v2/auth/me", { token });

    // Reminders
    const made = await ways("POST /schedules", "/schedules", { token: scout, body: reminder("mine", YEARLY) }, {
      ok: 201, other: [403, { token: eve }], wrong: [422, { body: reminder("mine", { cron: "never" }) }],
    });
    await way("POST /schedules", "wrong input", 422, "/schedules", { token: scout, body: { text: "no zone", kind: "one_time", cron: "0 9 * * *" } });
    await way("POST /schedules", "wrong input", [400, 422], "/schedules", { token: scout, raw: "{", headers: { "content-type": "application/json" } });
    await ways("GET /schedules", "/schedules", { token: scout }, {
      ok: 200, check: has(made.id), other: [200, { token: mallory }, {}, lacks(made.id)], wrong: [422, {}, { path: "/schedules?status=nonsense" }],
    });
    const one = `/schedules/${made.id}`;
    await ways("GET /schedules/{schedule_id}", one, { token: scout }, {
      ok: 200, check: has("mine"), other: [404, { token: mallory }], wrong: [422, {}, { path: "/schedules/nonsense" }],
    });
    await ways("PATCH /schedules/{schedule_id}", one, { token: scout, body: { text: "changed" } }, {
      ok: 200, check: has("changed"), other: [[403, 404], { token: mallory }], wrong: [422, { body: { cron: "never" } }],
    });
    await ways("PATCH /schedules", "/schedules", { token: scout, body: { schedule_ids: [made.id], status: "paused" } }, {
      ok: 200, check: has("paused"), other: [[200, 403, 404], { token: mallory }], wrong: [422, { body: { schedule_ids: [made.id], status: "nonsense" } }],
    });
    await ways("GET /schedules/{schedule_id}/executions", `${one}/executions`, { token: scout }, {
      ok: 200, check: has("items"), other: [404, { token: mallory }], wrong: [422, {}, { path: `${one}/executions?limit=nonsense` }],
    });

    // The account and the Silicons it sees
    await ways("GET /auth/me", "/auth/me", { token: scout }, {
      ok: 200, check: has("si:scout"), other: [200, { token: mallory }, {}, lacks("si:scout")], wrong: [401, { token: "nonsense" }],
    });
    await way("GET /auth/me", "normal", 200, "/auth/me", { token: scout }, has("https://backend.accounts.teamofsilicons.com/v1/photos/a.png"));
    await ways("GET /silicons", "/silicons", { token: ada }, {
      ok: 200, check: has("si:scout"), other: [200, { token: eve }, {}, lacks("si:scout")], wrong: [422, {}, { path: "/silicons?limit=nonsense" }],
    });

    // Another app reads for an account with a proof, and never writes
    const answer = (issuer) => ({
      valid: true, proof_id: "prf_1", kind: "user_verification", expires_at: new Date(Date.now() + 600_000).toISOString(),
      issuing_app: { app_id: issuer, name: issuer }, receiving_app: { app_id: "remind", name: "remind" },
      user: { uuid: "Ada", id: "c:ada", kind: "carbon", membership_id: `${issuer}:Ada` }, scopes: ["remind.schedules.read"],
    });
    await stand("proof", { token: "sap_good", answer: answer("interface") });
    await stand("proof", { token: "sap_stranger", answer: answer("stranger") });
    await way("GET /schedules", "normal", 200, "/schedules", { proof: "sap_good" }, has(made.id));
    await way("GET /schedules", "somebody else", 403, "/schedules", { proof: "sap_stranger" });
    await way("GET /schedules", "wrong input", 401, "/schedules", { proof: "sap_unknown" });
    await way("POST /schedules", "somebody else", 401, "/schedules", { proof: "sap_good", body: reminder("no") });

    // Ting
    await ways("GET /ting", "/ting", { token: scout }, { ok: 200, check: has("registered_at"), other: [403, { token: eve }], wrong: [406, OLD_VERSION] });
    await ways("PUT /ting", "/ting", { token: scout }, { ok: 200, check: has("registered_at"), other: [403, { token: eve }], wrong: [406, OLD_VERSION] });

    // Webhooks, the older single one and the list
    const target = (name) => ({ endpoint_url: `http://hooks:9000/hook/${name}`, signing_secret: "a secret of the Silicon" });
    const first = await ways("PUT /webhook", "/webhook", { token: scout, body: target("first") }, {
      ok: 201, other: [403, { token: eve }], wrong: [422, { body: { endpoint_url: "ftp://hooks/first" } }],
    });
    await ways("GET /webhook", "/webhook", { token: scout }, { ok: 200, check: has("hook/first"), other: [409, { token: mallory }], wrong: [406, OLD_VERSION] });
    const second = await ways("POST /webhooks", "/webhooks", { token: scout, body: target("second") }, {
      ok: 201, other: [403, { token: eve }], wrong: [422, { body: { endpoint_url: "http://user:word@hooks/second" } }],
    });
    await ways("GET /webhooks", "/webhooks", { token: scout }, {
      ok: 200, check: has(second.id), other: [200, { token: mallory }, {}, lacks(second.id)], wrong: [403, {}, { path: "/webhooks?silicon_id=si:mallory" }],
    });
    await way("GET /webhooks", "normal", 200, "/webhooks", { token: ada }, has(second.id));
    await ways("DELETE /webhooks/{subscription_id}", `/webhooks/${second.id}`, { token: scout }, {
      ok: 204, other: [404, { token: mallory }], wrong: [422, {}, { path: "/webhooks/nonsense" }],
    });
    await way("DELETE /webhook", "somebody else", [204, 409], "/webhook", { token: mallory });
    await way("GET /webhooks", "normal", 200, "/webhooks", { token: scout }, has(first.id));
    await ways("DELETE /webhook", "/webhook", { token: scout }, { ok: 204, other: [403, { token: eve }], wrong: [406, OLD_VERSION] });

    // Sharing
    await ways("POST /allowed-accounts", "/allowed-accounts", { token: scout, body: { id: "c:zed" } }, {
      ok: 201, other: [[403, 404], { token: eve, body: { id: "c:zed", silicon_id: "si:scout" } }], wrong: [422, { body: { id: "nonsense!" } }],
    });
    await ways("GET /allowed-accounts", "/allowed-accounts", { token: scout }, {
      ok: 200, check: has("c:zed"), other: [200, { token: mallory }, {}, lacks("c:zed")], wrong: [[403, 404, 422], {}, { path: "/allowed-accounts?silicon_id=si:mallory" }],
    });
    await way("GET /schedules", "somebody else", 200, "/schedules", { token: zed }, lacks(made.id));
    await ways("POST /viewers", "/viewers", { token: scout, body: { id: "c:zed" } }, {
      ok: 201, other: [[403, 404], { token: eve, body: { id: "c:zed", silicon_id: "si:scout" } }], wrong: [422, { body: { id: "nonsense!" } }],
    });
    await way("GET /schedules", "normal", 200, "/schedules", { token: zed }, has(made.id));
    await way("PATCH /schedules/{schedule_id}", "somebody else", [403, 404], one, { token: zed, body: { text: "stolen" } });
    await ways("GET /viewers", "/viewers", { token: scout }, { ok: 200, check: has("c:zed"), other: [200, { token: mallory }, {}, lacks("c:zed")], wrong: [406, OLD_VERSION] });
    await ways("DELETE /viewers/{viewer}", "/viewers/c:zed", { token: scout }, { ok: 204, other: [[403, 404], { token: mallory }], wrong: [[404, 422], {}, { path: "/viewers/nonsense!" }] });
    await way("GET /schedules", "somebody else", 200, "/schedules", { token: zed }, lacks(made.id));
    await ways("DELETE /allowed-accounts/{account}", "/allowed-accounts/c:zed", { token: scout }, {
      ok: 204, other: [[403, 404], { token: mallory }], wrong: [[404, 422], {}, { path: "/allowed-accounts/nonsense!" }],
    });

    // Test environments
    const name = `test ${randomUUID()}`;
    const created = await ways("POST /test-environments", "/test-environments", { token: scout, body: { name } }, {
      ok: 201, check: has(name), other: [201, { token: mallory }, {}, lacks("si:scout")], wrong: [422, { body: { name: "" } }],
    });
    const { key } = created;
    const env = `/test-environments/${created.environment.id}`;
    await ways("GET /test-environments", "/test-environments", { token: scout }, {
      ok: 200, check: has(created.environment.id), other: [200, { token: mallory }, {}, lacks(created.environment.id)], wrong: [422, {}, { path: "/test-environments?limit=nonsense" }],
    });
    const nonsense = { path: "/test-environments/nonsense" };
    await ways("GET /test-environments/{id}", env, { token: scout }, { ok: 200, check: has(name), other: [404, { token: mallory }], wrong: [422, {}, nonsense] });
    await ways("GET /test-environments/{id}/key", `${env}/key`, { token: scout }, { ok: 200, check: has(key), other: [404, { token: mallory }], wrong: [422, {}, { path: `${nonsense.path}/key` }] });

    // Inside the environment: its own records, never the real ones
    const inside = await expect(201, COPIES[0], "POST", "/api/v2/schedules", { token: scout, key, body: reminder("inside", YEARLY), headers: { "idempotency-key": randomUUID() } });
    await way("GET /schedules", "normal", 200, "/schedules", { token: scout, key }, (answer) => { has(inside.body.id)(answer); lacks(made.id)(answer); });
    await way("GET /schedules", "normal", 200, "/schedules", { token: scout }, lacks(inside.body.id));
    await way("GET /testing-environment", "without sign-in", 400, "/testing-environment");
    await way("GET /testing-environment", "somebody else", 401, "/testing-environment", { key: "A".repeat(32) });
    await way("GET /testing-environment", "wrong input", 401, "/testing-environment", { key: "short" });
    await way("GET /testing-environment", "normal", 200, "/testing-environment", { key }, has(name));

    // Bug reports: only simulated here, because nothing may be sent
    const report = await ways("POST /reports", "/reports", { token: scout, key, body: { message: "Something broke" } }, {
      ok: 202, other: [401, { key: "A".repeat(32) }], wrong: [422, { body: { message: "" } }],
    });
    await ways("GET /reports/{id}", `/reports/${report.id}`, { token: scout, key }, { ok: 200, check: has(report.id), other: [404, { token: mallory, key: undefined }], wrong: [422, {}, { path: "/reports/nonsense" }] });

    await way("POST /testing-environment/cleanings", "without sign-in", 400, "/testing-environment/cleanings");
    await way("POST /testing-environment/cleanings", "somebody else", 401, "/testing-environment/cleanings", { key: "A".repeat(32) });
    await way("POST /testing-environment/cleanings", "wrong input", 401, "/testing-environment/cleanings", { key: "short" });
    await way("POST /testing-environment/cleanings", "normal", 204, "/testing-environment/cleanings", { key });
    await way("GET /schedules", "normal", 200, "/schedules", { token: scout, key }, lacks(inside.body.id));

    const rotated = await ways("POST /test-environments/{id}/key-rotations", `${env}/key-rotations`, { token: scout }, {
      ok: 200, check: lacks(key), other: [[403, 404], { token: mallory }], wrong: [422, {}, { path: `${nonsense.path}/key-rotations` }],
    });
    await way("GET /testing-environment", "somebody else", 401, "/testing-environment", { key });
    await way("GET /testing-environment", "normal", 200, "/testing-environment", { key: rotated.key });
    await way("POST /test-environments/{id}/restorations", "wrong input", 409, `${env}/restorations`, { token: scout });
    await ways("DELETE /test-environments/{id}", env, { token: scout }, { ok: 204, other: [[403, 404], { token: mallory }], wrong: [422, {}, nonsense] });
    await way("GET /testing-environment", "somebody else", 401, "/testing-environment", { key: rotated.key });
    await ways("POST /test-environments/{id}/restorations", `${env}/restorations`, { token: scout }, {
      ok: 200, check: has("key"), other: [[403, 404], { token: mallory }], wrong: [422, {}, { path: `${nonsense.path}/restorations` }],
    });

    await ways("DELETE /schedules/{schedule_id}", one, { token: scout }, { ok: 204, other: [[403, 404], { token: mallory }], wrong: [422, {}, { path: "/schedules/nonsense" }] });

    // What everybody may ask. A sign-in changes nothing, and the wrong input is a wrong method.
    for (const path of ["/api/versions", "/health", "/healthz", "/readyz"]) {
      const operation = `GET ${path}`;
      await way(operation, "normal", 200, path);
      await way(operation, "without sign-in", 200, path);
      await way(operation, "somebody else", 200, path, { token: "nonsense" });
      const wrong = await call(COPIES[0], "DELETE", path);
      assert.equal(wrong.status, 405, `DELETE ${path}`);
      done.get(operation).add("wrong input");
    }
    for (const copy of COPIES) for (const path of ["/healthz", "/readyz"]) await expect(200, copy, "GET", path);
    // The counters are the worker's alone: this address is public.
    for (const copy of COPIES) assert.equal((await call(copy, "GET", "/metrics")).status, 404, "/metrics is public");
    assert.equal((await call(COPIES[0], "GET", "/api/v1/schedules", { token: scout })).status, 410);
    assert.equal((await call(COPIES[0], "GET", "/api/v2/nothing", { token: scout })).status, 404);

    await events();

    assert.ok(documented().length >= 30, `only ${documented().length} calls were found in openapi.yaml`);
    for (const operation of documented()) {
      for (const name of WAYS) if (!done.get(operation)?.has(name)) problems.push(`${operation}, ${name}: not tested`);
    }
    for (const operation of done.keys()) if (!documented().includes(operation)) problems.push(`${operation} is not in openapi.yaml`);
    for (const problem of problems) console.log(`  ${problem}`);
    assert.equal(problems.length, 0, `${problems.length} answers were not as expected`);
    return `${documented().length} calls in four ways, ${turn} requests`;
  },

  // Every zone name that Remind accepts, old ones too: the times come from files in the image.
  async zones() {
    const names = readFileSync("/test/zones.txt", "utf8").trim().split("\n");
    assert.ok(names.length > 500, `only ${names.length} zones`);
    const failed = [];
    const different = [];
    let compared = 0;
    // Three Silicons, because one may ask 300 times a minute.
    await Promise.all([0, 1, 2].map(async (part) => {
      const token = await signIn(silicon(`Zones${part}`));
      for (let n = part; n < names.length; n += 3) {
        const timezone = names[n];
        const answer = await call(COPIES[n % 2], "POST", "/api/v2/schedules", {
          token, body: reminder("zone", { kind: "recurring", cron: "0 9 15 7 *", timezone }), headers: { "idempotency-key": randomUUID() },
        });
        if (answer.status !== 201 || !answer.body.next_run_at) {
          failed.push(`${timezone} (${answer.status})`);
          continue;
        }
        let there;
        try {
          there = new Intl.DateTimeFormat("en-GB", { timeZone: timezone, hour: "2-digit", minute: "2-digit" }).format(new Date(answer.body.next_run_at));
        } catch {
          continue; // Node does not know this name
        }
        compared += 1;
        if (there !== "09:00") different.push(`${timezone} ${there}`);
      }
    }));
    assert.deepEqual(failed, [], `${failed.length} of ${names.length} zones have no next time`);
    // The zone data of Node may be a little older or newer than the one in the image.
    assert.ok(different.length <= 3, `${different.length} of ${compared} zones have another time than in Node: ${different.slice(0, 10).join(", ")}`);
    return `${names.length} names have a next time; ${compared - different.length} of the ${compared} that Node knows too agree with it${different.map((one) => `, not ${one}`).join("")}`;
  },

  // Everything a worker does by itself.
  async timers() {
    await stand("forget", {});
    const owner = silicon("Timers");
    const token = await signIn(owner);
    const secret = "a secret of the Silicon";
    await expect(201, COPIES[0], "POST", "/api/v2/webhooks", { token, body: { endpoint_url: "http://hooks:9000/hook/timers", signing_secret: secret } });
    const once = await remind(COPIES[0], token, reminder("once"));
    const often = await remind(COPIES[1], token, reminder("often", { kind: "recurring" }));
    const made = await expect(201, COPIES[0], "POST", "/api/v2/test-environments", { token, body: { name: `timers ${randomUUID()}` } });
    const { key } = made.body;
    // The old and the new name of one zone: at the same minute of the day there, so at the same moment.
    const [hour, minute] = new Intl.DateTimeFormat("en-GB", { timeZone: "Asia/Kolkata", hour: "2-digit", minute: "2-digit" }).format(new Date(Date.now() + 90_000)).split(":").map(Number);
    const india = [];
    for (const timezone of ["Asia/Calcutta", "Asia/Kolkata"]) {
      india.push(await remind(COPIES[0], token, reminder(timezone, { kind: "recurring", cron: `${minute} ${hour} * * *`, timezone })));
    }
    await expect(201, COPIES[0], "POST", "/api/v2/webhooks", { token, key, body: { endpoint_url: "http://hooks:9000/hook/never" } });
    const simulated = await remind(COPIES[0], token, reminder("simulated"), { key });

    const [execution] = await delivered(COPIES[1], token, [once], 90);
    assert.deepEqual([execution.ting_status, execution.webhook_status], ["accepted", "delivered"]);
    const finished = await expect(200, COPIES[0], "GET", `/api/v2/schedules/${once.id}`, { token });
    assert.equal(finished.body.next_run_at, null, "a reminder for once has a next time");
    await until("the second time of the reminder that repeats", 130, async () => {
      const { body } = await expect(200, COPIES[0], "GET", `/api/v2/schedules/${often.id}/executions`, { token });
      return body.items.filter((item) => item.status === "delivered").length >= 2;
    }, 1000);
    await expect(204, COPIES[0], "DELETE", `/api/v2/schedules/${often.id}`, { token });
    const sent = (await calls()).filter((one) => one.id === execution.id);
    assert.deepEqual(sent.map((one) => one.kind).sort(), ["hook", "ting"]);
    const { headers, body } = sent.find((one) => one.kind === "hook").request;
    const signature = createHmac("sha256", secret).update(`${execution.id}.${headers["webhook-timestamp"]}.${body}`).digest("base64");
    assert.equal(headers["webhook-signature"], `v1,${signature}`, "the signature of the webhook is wrong");
    assert.ok(body.includes("once"));

    const [old, today] = await delivered(COPIES[0], token, india, 100);
    assert.equal(old.scheduled_for, today.scheduled_for, "Asia/Calcutta and Asia/Kolkata went out at different times");

    await until("the reminder in the test environment", 60, async () => {
      const answer = await expect(200, COPIES[1], "GET", `/api/v2/schedules/${simulated.id}/executions`, { token, key });
      return answer.body.items.some((item) => item.status === "delivered");
    }, 1000);
    assert.equal((await calls()).filter((one) => one.name === "never").length, 0, "a test environment sent a real webhook");
    return "a reminder for once, one that repeats, their signatures, two in India under its old and its new name, and one in a test environment that sends nothing";
  },
});

/** Events of Silicon Accounts: a right signature, a wrong one, the same event twice, nonsense. */
async function events() {
  const operation = "POST /webhook/";
  const tried = done.set(operation, new Set()).get(operation);
  const token = await signIn(EVE);
  const signedOut = { uuid: "Eve", membership_id: "remind:Eve", reason: "session_revoked" };
  await expect(200, COPIES[0], "GET", "/api/v2/auth/me", { token });
  await new Promise((later) => setTimeout(later, 1100));

  const wrong = await event(COPIES[0], "membership.signed_out", signedOut, { secret: "whsec_of_somebody_else_0123456789" });
  assert.deepEqual([wrong.status, wrong.code], [401, "webhook_signature_invalid"]);
  tried.add("somebody else");
  const unsigned = await call(COPIES[0], "POST", "/webhook/", { body: { type: "ping" } });
  assert.deepEqual([unsigned.status, unsigned.code], [401, "webhook_signature_invalid"]);
  tried.add("without sign-in");
  await expect(200, COPIES[1], "GET", "/api/v2/auth/me", { token });

  const nonsense = await event(COPIES[0], "account.updated", "nonsense");
  assert.ok([200, 400].includes(nonsense.status), `nonsense got ${nonsense.status}`);
  tried.add("wrong input");

  const id = randomUUID();
  const both = await Promise.all(COPIES.map((copy) => event(copy, "membership.signed_out", signedOut, { id })));
  assert.deepEqual(both.map((answer) => answer.body.status).sort(), ["duplicate", "processed"], "the same event at both copies at once");
  assert.equal((await event(COPIES[0], "membership.signed_out", signedOut, { id })).body.status, "duplicate");
  assert.equal((await call(COPIES[1], "GET", "/api/v2/auth/me", { token })).code, "token_revoked");
  tried.add("normal");
}
