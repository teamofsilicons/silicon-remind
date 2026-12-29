// The steps of the two copies test. two-copies.sh starts and stops the copies and runs these one
// after another; each prints PASS or FAIL. The letters are the ones of deploy/pods/README.md.
import { readFileSync, writeFileSync } from "node:fs";
import {
  COPIES, assert, call, calls, counts, delivered, event, expect, pause, randomUUID, remind, reminder, run,
  signIn, silicon, stand, together, until,
} from "./client.mjs";

const [ONE, TWO] = COPIES;
const hook = (name, query = "") => `http://hooks:9000/hook/${name}${query}`;
const subscribe = (token, url) => expect(201, ONE, "POST", "/api/v2/webhooks", { token, body: { endpoint_url: url } });

/** Every one of these arrived exactly `times`, and nothing else did. */
function exactly(list, wanted) {
  const times = counts(list);
  const wrong = [];
  for (const [what, count] of wanted) if (times.get(what) !== count) wrong.push(`${what}: ${times.get(what) ?? 0} instead of ${count}`);
  for (const [what, count] of times) if (!wanted.has(what)) wrong.push(`${what}: ${count} instead of 0`);
  assert.deepEqual(wrong.slice(0, 5), [], `${wrong.length} wrong`);
}

/** Waits until this many arrived, and a moment longer to see whether more come. */
async function settled(count, seconds, more = 4000) {
  const now = await until(`${count} tings and webhooks`, seconds, async () => {
    const list = await calls();
    return list.length >= count && list.every((one) => one.answered) && list;
  }).catch(async (error) => { throw new Error(`${error.message}, ${(await calls()).length} came`); });
  if (more) await pause(more);
  return more ? calls() : now;
}

/** One Silicon with webhooks and reminders that are due at the next full minute. */
async function prepared(name, hooks, reminders) {
  const account = silicon(name);
  const token = await signIn(account);
  for (const [hookName, query] of hooks) await subscribe(token, hook(hookName, query));
  const schedules = [];
  await together(15);
  for (let n = 0; n < reminders; n += 1) {
    schedules.push(await remind(COPIES[n % 2], token, reminder(`${name} ${n}`)));
  }
  return { account, token, schedules };
}

function wanted(name, hooks, executions, times = {}) {
  const all = new Map();
  for (const { id } of executions) {
    all.set(`ting ${name} ${id}`, 1);
    for (const [hookName] of hooks) all.set(`hook ${hookName} ${id}`, times[hookName] ?? 1);
  }
  return all;
}

await run({
  // 1. What copy 1 saves, copy 2 can read at once. The same for sign-in.
  async shared() {
    const token = await signIn(silicon("Shared"));
    const key = randomUUID();
    const made = await remind(ONE, token, reminder("one", { kind: "recurring", cron: "0 9 1 1 *" }), { headers: { "idempotency-key": key } });
    const read = await expect(200, TWO, "GET", `/api/v2/schedules/${made.id}`, { token });
    assert.equal(read.body.text, "one");
    const again = await expect(201, TWO, "POST", "/api/v2/schedules", {
      token, body: reminder("one", { kind: "recurring", cron: "0 9 1 1 *" }), headers: { "idempotency-key": key },
    });
    assert.equal(again.body.id, made.id, "the same request at the other copy made a second reminder");

    const out = await signIn(silicon("Leaves"));
    await expect(200, TWO, "GET", "/api/v2/auth/me", { token: out });
    await pause(1100);
    const signedOut = { uuid: "Leaves", membership_id: "remind:Leaves", reason: "session_revoked" };
    const id = randomUUID();
    assert.equal((await event(ONE, "membership.signed_out", signedOut, { id })).body.status, "processed");
    assert.equal((await event(TWO, "membership.signed_out", signedOut, { id })).body.status, "duplicate");
    const refused = await call(TWO, "GET", "/api/v2/auth/me", { token: out });
    assert.equal(refused.code, "token_revoked");
    return "a reminder, the same request twice, a sign-out and the same event twice";
  },

  // a. Many reminders are due in the same minute, and both workers take them.
  async many() {
    await stand("forget", {});
    const all = [];
    const hooks = (name) => [[`${name}-1`, ""], [`${name}-2`, "?delay=30"]];
    await together(30);
    for (let n = 0; n < 10; n += 1) {
      const name = `Many${n}`;
      all.push({ name, ...(await prepared(name, hooks(name), 30)) });
    }
    const list = await settled(all.length * 30 * 3, 100);
    const expected = new Map();
    for (const { name, token, schedules } of all) {
      const executions = await delivered(TWO, token, schedules, 20);
      for (const [what, times] of wanted(name, hooks(name), executions)) expected.set(what, times);
    }
    exactly(list, expected);
    const workers = new Map();
    for (const one of list) workers.set(one.from, (workers.get(one.from) ?? 0) + 1);
    assert.equal(workers.size, 2, `only ${workers.size} worker sent something`);
    const first = Math.min(...list.map((one) => one.arrived));
    return `300 reminders, ${list.length} sends, shared ${[...workers.values()].join(" and ")}, all within ${((Math.max(...list.map((one) => one.answered)) - first) / 1000).toFixed(1)} s`;
  },

  // b. Ten webhooks need 25 s together, and a claim lasts 18 s.
  async slow() {
    await stand("forget", {});
    const hooks = Array.from({ length: 10 }, (_, n) => [`slow-${n}`, "?delay=2500"]);
    const { token, schedules } = await prepared("Slow", hooks, 1);
    const list = await settled(11, 100, 20_000);
    exactly(list, wanted("Slow", hooks, await delivered(TWO, token, schedules, 30)));
    return "ten webhooks of 2.5 s each";
  },

  // c. One of three webhooks says no the first time: only that one is asked again.
  async retry() {
    await stand("forget", {});
    const hooks = [["fine-1", ""], ["late", "?fail=1"], ["fine-2", ""]];
    const { token, schedules } = await prepared("Retry", hooks, 1);
    const list = await settled(5, 100);
    exactly(list, wanted("Retry", hooks, await delivered(TWO, token, schedules, 30), { late: 2 }));
    return "Ting and two webhooks once, the third twice";
  },

  // d. 300 requests a minute, counted for both copies together.
  async limits() {
    const token = await signIn(silicon("Limited"));
    const answers = await Promise.all(Array.from({ length: 300 }, (_, n) =>
      pause(n * 10).then(() => call(COPIES[n % 2], "GET", "/api/v2/schedules", { token }))));
    const refused = answers.filter((answer) => answer.status !== 200);
    assert.equal(refused.length, 0, `${refused.length} of 300 were refused: ${JSON.stringify(refused[0]?.body)}`);
    for (const copy of COPIES) {
      const next = await call(copy, "GET", "/api/v2/schedules", { token });
      assert.equal(next.status, 429, `number 301 got ${next.status} on ${copy}`);
      assert.ok(next.headers.get("retry-after"), "no Retry-After");
    }
    const other = await signIn(silicon("Other"));
    await expect(200, ONE, "GET", "/api/v2/schedules", { token: other });
    return "300 pass, the next one gets 429 on both, and another account still passes";
  },

  // e. A worker is told to stop while it sends. First half: start, and say which worker sends.
  async stop_begin() {
    await stand("forget", {});
    const hooks = Array.from({ length: 5 }, (_, n) => [`stop-${n}`, "?delay=1500"]);
    const { token, schedules } = await prepared("Stop", hooks, 6);
    const list = await until("the first sends", 80, async () => {
      const now = await calls();
      return now.filter((one) => one.kind === "hook").length >= 6 && now;
    });
    writeFileSync("/tmp/stop.json", JSON.stringify({ hooks, token, schedules }));
    writeFileSync("/tmp/sender", list.at(-1).from);
    return `${list.length} of 36 sends under way`;
  },
  // Second half: the other worker sends the rest, and nothing twice.
  async stop_end() {
    const { hooks, token, schedules } = JSON.parse(readFileSync("/tmp/stop.json"));
    const list = await settled(36, 60, 18_000);
    exactly(list, wanted("Stop", hooks, await delivered(TWO, token, schedules, 30)));
    const senders = new Set(list.map((one) => one.from)).size;
    assert.equal(senders, 2, "the other worker did not take over");
    return "36 sends by two workers";
  },

  // 4. Requests without a pause while copy 1 stops. Like Kubernetes, new ones go where /readyz says yes.
  async stop_api() {
    const users = await Promise.all(Array.from({ length: 16 }, (_, n) => signIn(silicon(`Busy${n}`))));
    const ready = new Map(COPIES.map((copy) => [copy, true]));
    const seen = new Set();
    let answered = 0;
    let done = false;
    const check = async () => {
      while (!done) {
        for (const copy of COPIES) {
          const answer = await call(copy, "GET", "/readyz").catch(() => ({ status: 0 }));
          if (answer.status === 503) seen.add("503");
          ready.set(copy, answer.status === 200);
        }
        await pause(500);
      }
    };
    const user = async (token, n) => {
      for (let turn = n; !done; turn += 1) {
        const open = COPIES.filter((copy) => ready.get(copy));
        const copy = open[turn % open.length];
        const answer = turn % 5
          ? await call(copy, "GET", "/api/v2/schedules", { token })
          : await call(copy, "POST", "/api/v2/schedules", { token, body: reminder("busy", { kind: "recurring", cron: "0 9 1 1 *" }), headers: { "idempotency-key": randomUUID() } });
        assert.ok(answer.status < 300, `${answer.status} from ${copy}: ${JSON.stringify(answer.body)}`);
        answered += 1;
        await pause(60);
      }
    };
    const checking = check();
    setTimeout(() => { done = true; }, 14_000);
    writeFileSync("/tmp/busy", "yes");
    await Promise.all(users.map(user));
    await checking;
    assert.ok(seen.has("503"), "/readyz never said that copy 1 is stopping");
    assert.deepEqual([...ready.values()], [false, true], "copy 1 did not stop");
    return `${answered} requests, none failed`;
  },

  // 5. All copies were removed and new ones started: everything is still there.
  async restarted() {
    const token = await signIn(silicon("Shared"));
    // Without the name it lists the reminders of its siblings too.
    const list = await expect(200, ONE, "GET", "/api/v2/schedules?silicon_id=si:shared", { token });
    assert.equal(list.body.items.length, 1);
    assert.equal(list.body.items[0].text, "one");
    const retry = await signIn(silicon("Retry"));
    assert.equal((await expect(200, TWO, "GET", "/api/v2/webhooks", { token: retry })).body.items.length, 3);
    const busy = await signIn(silicon("Busy1"));
    assert.ok((await expect(200, TWO, "GET", "/api/v2/schedules", { token: busy })).body.items.length > 0);
    return "reminders and webhooks";
  },

  // 5 database connections, 50 requests at once, some of them inside test environments.
  async crowd() {
    const owners = await Promise.all(Array.from({ length: 4 }, (_, n) => signIn(silicon(`Crowd${n}`))));
    const keys = [];
    for (const token of owners) {
      const made = await expect(201, ONE, "POST", "/api/v2/test-environments", { token, body: { name: `crowd ${randomUUID()}` } });
      keys.push(made.body.key);
    }
    const body = () => reminder("crowd", { kind: "recurring", cron: "0 9 1 1 *" });
    let slowest = 0;
    for (let round = 0; round < 5; round += 1) {
      const answers = await Promise.all(Array.from({ length: 50 }, async (_, n) => {
        const token = owners[n % 4];
        const start = Date.now();
        const answer = n % 5 === 0
          ? await call(ONE, "POST", "/api/v2/schedules", { token, key: keys[n % 4], body: body(), headers: { "idempotency-key": randomUUID() } })
          : n % 5 === 1
            ? await call(ONE, "GET", "/api/v2/schedules", { token, key: keys[(n + 1) % 4] })
            : n % 5 === 2
              ? await call(ONE, "POST", "/api/v2/schedules", { token, body: body(), headers: { "idempotency-key": randomUUID() } })
              : await call(ONE, "GET", n % 5 === 3 ? "/api/v2/auth/me" : "/api/v2/webhooks", { token });
        slowest = Math.max(slowest, Date.now() - start);
        return answer;
      }));
      const failed = answers.filter((answer) => answer.status >= 300);
      assert.equal(failed.length, 0, `${failed.length} of 50 failed: ${failed[0]?.status} ${JSON.stringify(failed[0]?.body)}`);
    }
    return `5 times 50 requests at once in 4 test environments and outside, the slowest took ${slowest} ms`;
  },

  // The time zone files in the image: 9 o'clock there, summer and winter time included.
  async zones() {
    const token = await signIn(silicon("Zones"));
    const notes = [];
    for (const [timezone, cron] of [["America/New_York", "0 9 * * *"], ["America/New_York", "0 9 1 7 *"], ["Asia/Kolkata", "0 9 * * *"], ["Europe/Berlin", "30 6 15 1 *"]]) {
      const made = await remind(ONE, token, reminder("zone", { kind: "recurring", cron, timezone }));
      const parts = new Intl.DateTimeFormat("en-GB", { timeZone: timezone, hour: "2-digit", minute: "2-digit" }).format(new Date(made.next_run_at));
      assert.equal(parts, cron.startsWith("30") ? "06:30" : "09:00", `${timezone}: ${made.next_run_at}`);
      notes.push(`${timezone} ${made.next_run_at}`);
      await expect(204, ONE, "DELETE", `/api/v2/schedules/${made.id}`, { token });
    }
    return notes.join(", ");
  },

  // Whether a copy says it can work. Used by the scripts while they wait.
  async ready(...urls) {
    await Promise.all(urls.map((url) => until(url, 60, async () => (await call(url, "GET", "").catch(() => ({}))).status === 200)));
    return `${urls.length} copies`;
  },

  // The version before this one with the new tables: it sends the slow webhooks more than once. It does
  // not stop by itself, so the reminder is deleted at the end: the new copies would finish it.
  async before() {
    await stand("forget", {});
    const hooks = Array.from({ length: 10 }, (_, n) => [`before-${n}`, "?delay=2500"]);
    const { token, schedules } = await prepared("Before", hooks, 1);
    const twice = await until("the old version to send something twice, or test b proves nothing", 150, async () =>
      [...counts(await calls())].filter(([, times]) => times > 1).length, 1000);
    await expect(204, ONE, "DELETE", `/api/v2/schedules/${schedules[0].id}`, { token });
    return `the old version sent ${(await calls()).length} times instead of 11, ${twice} of them more than once`;
  },
});
