// The steps of the restart test, with one API and one worker. restart.sh stops, kills and starts
// them and runs these one after another; each prints PASS or FAIL.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import {
  COPIES, assert, call, calls, counts, delivered, expect, pause, randomUUID, remind, reminder, run, signIn,
  silicon, stand, together, until,
} from "./client.mjs";

const [API] = COPIES;
const WORKER = API.replace("-api-", "-worker-");
const REMINDERS = 40; // more than one worker sends at once, so that some still wait
const HOOKS = ["one", "two"];
const seconds = (ms) => `${(ms / 1000).toFixed(1)} s`;
const later = (from, list) => `${seconds(Math.min(...list) - from)} to ${seconds(Math.max(...list) - from)}`;
const load = (name) => JSON.parse(readFileSync(`/tmp/${name}.json`));
const save = (name, value) => writeFileSync(`/tmp/${name}.json`, JSON.stringify(value));

async function owner(name, hooks = HOOKS) {
  await stand("forget", {});
  const token = await signIn(silicon(name));
  for (const hook of hooks) {
    await expect(201, API, "POST", "/api/v2/webhooks", { token, body: { endpoint_url: `http://hooks:9000/hook/${name}-${hook}?delay=2000` } });
  }
  return token;
}

/** What has to arrive: every reminder once at Ting and once at each webhook. */
function wanted(name, executions, hooks = HOOKS) {
  return executions.flatMap(({ id }) => [`ting ${name} ${id}`, ...hooks.map((hook) => `hook ${name}-${hook} ${id}`)]);
}

await run({
  async ready() {
    for (const copy of [API, WORKER]) {
      await until(copy, 60, async () => (await call(copy, "GET", "/readyz").catch(() => ({}))).status === 200);
    }
    return "one API and one worker";
  },

  /** Many reminders with slow webhooks are due at once. Ends when the worker is in the middle of them. */
  async begin(name) {
    const token = await owner(name);
    const schedules = [];
    await together(20);
    for (let n = 0; n < REMINDERS; n += 1) schedules.push(await remind(API, token, reminder(`${name} ${n}`)));
    const list = await until("the first sends", 90, async () => {
      const sent = await calls();
      return sent.filter((one) => one.kind === "hook").length >= 5 && sent;
    });
    save(name, { token, schedules });
    return `${list.length} of ${REMINDERS * 3} sends under way`;
  },

  /** A new worker sends the rest. After a kill, only what was being sent in that moment may come again. */
  async end(name, start, stopped) {
    const { token, schedules } = load(name);
    const executions = await delivered(API, token, schedules, 150);
    await pause(5000);
    const list = await calls();
    const times = counts(list);
    const expected = wanted(name, executions);
    assert.deepEqual(expected.filter((what) => !times.has(what)), [], "something never arrived");
    assert.equal([...times.keys()].filter((what) => !expected.includes(what)).length, 0, "something arrived that nobody wanted");

    const again = [...times].filter(([, count]) => count > 1).map(([what]) => what);
    const all = (what) => list.filter((one) => `${one.kind} ${one.name} ${one.id}` === what);
    for (const what of again) {
      const [first, ...more] = all(what);
      const running = first.arrived <= Number(stopped) && first.answered >= Number(start);
      assert.ok(name === "kill" && running && more.length === 1, `${what} came ${more.length + 1} times`);
    }

    const before = list.filter((one) => one.arrived <= Number(stopped));
    const after = list.filter((one) => one.arrived > Number(stopped));
    assert.ok(after.length > 0, "everything was sent before the stop, so this proves nothing");
    const begun = new Set(before.map((one) => one.id));
    const waiting = after.filter((one) => one.kind === "ting" && !begun.has(one.id)).map((one) => one.arrived);
    const rest = after.filter((one) => begun.has(one.id)).map((one) => one.arrived);
    assert.ok(waiting.length > 0 && Math.min(...waiting) - Number(stopped) < 20_000,
      `what nobody had begun did not go out at once: ${waiting.length ? later(Number(stopped), waiting) : "there was nothing"}`);
    if (rest.length) assert.ok(Math.min(...rest) - Number(stopped) < 70_000, "what was begun waited longer than its claim");
    return `${REMINDERS} reminders, ${before.length} sends before and ${after.length} after; ${again.length} came twice. `
      + `What nobody had begun went out ${later(Number(stopped), waiting)} later${rest.length ? `, the rest of what was begun ${later(Number(stopped), rest)} later` : ""}`;
  },

  /** No worker runs: five reminders for once and one of every minute become due, that one twice. */
  async alone() {
    const token = await owner("Late", ["one"]);
    const schedules = [];
    for (let n = 0; n < 5; n += 1) schedules.push(await remind(API, token, reminder(`late ${n}`)));
    schedules.push(await remind(API, token, reminder("every minute", { kind: "recurring" })));
    const due = Date.parse(schedules[5].next_run_at);
    await pause(due + 62_000 - Date.now());
    assert.equal((await calls()).length, 0, "somebody sent a reminder without a worker");
    save("Late", { token, schedules });
    return `due ${seconds(Date.now() - due)} ago, nothing was sent`;
  },
  async late() {
    const { token, schedules } = load("Late");
    const start = Date.now();
    const executions = await delivered(API, token, schedules, 40);
    await expect(204, API, "DELETE", `/api/v2/schedules/${schedules[5].id}`, { token });
    const took = Date.now() - start;
    await pause(5000);
    const times = counts(await calls());
    assert.deepEqual([...times.keys()].sort(), wanted("Late", executions, ["one"]).sort());
    assert.deepEqual([...times.values()].filter((count) => count !== 1), [], "something came twice");
    return `each of the 6 once, all within ${seconds(took)} after the start`;
  },

  /** Eight Silicons save reminders while the API is killed, and ask again with the same key until it works. */
  async save() {
    const killed = () => existsSync("/tmp/killed");
    let saved = 0;
    let failed = 0;
    const users = await Promise.all(Array.from({ length: 8 }, async (_, user) => {
      const account = silicon(`Saves${user}`);
      const token = await signIn(account);
      let own = 0;
      // Until 20 more are saved after the kill. One account may ask 300 times a minute.
      for (let after = 0; after < 20 && own < 250; after += killed() ? 1 : 0) {
        own += 1;
        const headers = { "idempotency-key": randomUUID() };
        const body = reminder(`saved ${own}`, { kind: "recurring", cron: "0 9 1 1 *" });
        await until(`reminder ${own}`, 60, async () => {
          const answer = await call(API, "POST", "/api/v2/schedules", { token, body, headers }).catch(() => ({ status: 0 }));
          if (answer.status !== 201) failed += 1;
          return answer.status === 201;
        });
        saved += 1;
        if (saved === 40) writeFileSync("/tmp/busy", "yes"); // the kill comes a moment after this
        await pause(15);
      }
      return { account, token, own };
    }));
    assert.ok(killed(), `all ${saved} were saved before the kill`);
    assert.ok(failed > 0, "no request was under way when the API was killed, so this proves nothing");
    for (const { account, token, own } of users) {
      const texts = [];
      for (let cursor = ""; cursor !== null;) {
        const { body } = await expect(200, API, "GET", `/api/v2/schedules?limit=100&silicon_id=${account.id}${cursor && `&cursor=${encodeURIComponent(cursor)}`}`, { token });
        texts.push(...body.items.map((item) => item.text));
        cursor = body.next_cursor ?? null;
      }
      assert.equal(texts.length, own, `${account.name}: ${texts.length} reminders instead of ${own}`);
      assert.equal(new Set(texts).size, own, `${account.name}: a reminder was saved twice`);
    }
    return `${saved} reminders, each saved once, although ${failed} requests failed`;
  },
});
