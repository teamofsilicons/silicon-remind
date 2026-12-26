// The steps of the test with a break of six hours. break.sh sets the stored times back in between;
// each step prints PASS or FAIL.
import { readFileSync, writeFileSync } from "node:fs";
import {
  COPIES, assert, call, calls, counts, delivered, expect, pause, remind, reminder, run, signIn, silicon, stand, until,
} from "./client.mjs";

const [API] = COPIES;
const WORKER = API.replace("-api-", "-worker-");
const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const BREAK = 6 * HOUR;
const MANY = 500;
const BROKEN = 120;

const load = (name) => JSON.parse(readFileSync(`/tmp/${name}.json`));
const save = (name, value) => writeFileSync(`/tmp/${name}.json`, JSON.stringify(value));
const sql = (name, lines) => writeFileSync(`/tmp/${name}.sql`, ["SET session_replication_role = replica", ...lines, ""].join(";\n"));
const time = (ms) => `'${new Date(ms).toISOString()}'`;
const before = (ms, step) => Math.floor(ms / step) * step;
const parts = (ms, timeZone, options) => new Intl.DateTimeFormat("en-GB", { timeZone, ...options }).format(ms);
const clock = (ms, zone) => parts(ms, zone, { hour: "2-digit", minute: "2-digit" });
const daily = (ms, zone = "UTC") => {
  const [hour, minute] = clock(ms, zone).split(":").map(Number);
  return { kind: "recurring", cron: `${minute} ${hour} * * *`, timezone: zone };
};
const note = (ms, zone) => `Late: this was due on ${parts(ms, zone, { day: "numeric", month: "long", year: "numeric" })} at ${clock(ms, zone)} (${zone}). `;
const sent = (list, kind, id) => list.filter((one) => one.kind === kind && one.id === id).map((one) => JSON.parse(one.request.body));

async function owner(name, more = "") {
  const token = await signIn(silicon(name));
  await expect(201, API, "POST", "/api/v2/webhooks", { token, body: { endpoint_url: `http://hooks:9000/hook/${name}${more}` } });
  return token;
}
const read = async (token, id) => (await expect(200, API, "GET", `/api/v2/schedules/${id}`, { token })).body;

await run({
  async ready() {
    for (const copy of [API, WORKER]) {
      await until(copy, 60, async () => (await call(copy, "GET", "/readyz").catch(() => ({}))).status === 200);
    }
    return "one API and one worker";
  },

  /** Before the break: a reminder went out on time, but its webhook failed and waits for another try. */
  async waiting() {
    const token = await owner("Waiting", "?fail=1");
    const schedule = await remind(API, token, reminder("waits for its webhook"));
    const execution = await until("the failed webhook", 90, async () => {
      const { body } = await expect(200, API, "GET", `/api/v2/schedules/${schedule.id}/executions`, { token });
      return body.items.find((item) => item.status === "retrying");
    }, 1000);
    save("waiting", { token, schedule, execution });
    return "Ting has it, the webhook does not";
  },

  /** What was missed in the six hours, and what was not. */
  async missed() {
    // No normal time of a reminder may come while the test runs.
    const quarter = 15 * MINUTE;
    const left = quarter - (Date.now() % quarter);
    if (left < 150_000) await pause(left + 1000);

    const token = await owner("Break");
    const end = Date.now();
    const begin = end - BREAK;
    const often = (cron) => ({ kind: "recurring", cron });
    const reminders = [
      { name: "once", due: before(end - 3 * HOUR, MINUTE) },
      { name: "every 15 minutes", more: often("*/15 * * * *"), due: before(begin, quarter) + quarter, every: quarter },
      { name: "every hour", more: often("0 * * * *"), due: before(begin, HOUR) + HOUR, every: HOUR },
      { name: "daily, in the break", more: daily(end - 2 * HOUR), due: before(end - 2 * HOUR, MINUTE), every: DAY },
      { name: "daily, in the break, old zone name", more: daily(end - HOUR, "Asia/Calcutta"), due: before(end - HOUR, MINUTE), every: DAY },
      { name: "daily, after the break", more: daily(end + 2 * HOUR) },
      { name: "paused", more: often("*/15 * * * *") },
    ];
    const lines = [];
    for (const one of reminders) {
      one.schedule = await remind(API, token, reminder(one.name, one.more));
      if (one.due) lines.push(`UPDATE schedules SET next_run_at = ${time(one.due)} WHERE id = '${one.schedule.id}'`);
    }
    const paused = reminders.at(-1).schedule;
    await expect(200, API, "PATCH", `/api/v2/schedules/${paused.id}`, { token, body: { status: "paused" }, headers: { "idempotency-key": "pause-in-the-break" } });
    lines.push(`UPDATE schedules SET next_run_at = next_run_at - interval '6 hours' WHERE id = '${paused.id}'`);

    // Broken ones, for example with a zone that this version does not know. They come first in the row.
    lines.push(`INSERT INTO schedules SELECT (jsonb_populate_record(s, jsonb_build_object('id', gen_random_uuid(),
      'reminder_text', 'broken ' || n, 'timezone', 'Mars/Olympus', 'next_run_at', ${time(begin - MINUTE)}))).*
      FROM schedules s, generate_series(1, ${BROKEN}) n WHERE s.id = '${reminders[1].schedule.id}'`);

    const { schedule } = load("waiting");
    const shift = ["scheduled_for", "created_at", "attempted_at", "next_attempt_at", "updated_at"].map((column) => `${column} = ${column} - interval '6 hours'`);
    lines.push(`UPDATE executions SET ${shift.join(", ")} WHERE schedule_id = '${schedule.id}'`);
    sql("missed", lines);
    save("missed", { token, reminders });
    return `${reminders.length} reminders, one of them paused, and ${BROKEN} broken ones`;
  },

  /** A worker runs again: each missed one comes once with its note, and goes on as usual. */
  async after() {
    const { token, reminders } = load("missed");
    const waiting = load("waiting");
    const missed = reminders.filter((one) => one.due);
    const executions = await delivered(API, token, missed.map((one) => one.schedule), 60);
    await delivered(API, waiting.token, [waiting.schedule], 60);
    await pause(5000);
    const list = await calls();

    const expected = new Map([[`ting Waiting ${waiting.execution.id}`, 1], [`hook Waiting ${waiting.execution.id}`, 2]]);
    for (const { id } of executions) expected.set(`ting Break ${id}`, 1).set(`hook Break ${id}`, 1);
    assert.deepEqual([...counts(list)].sort(), [...expected].sort(), "not exactly one of each");

    for (const [n, { name, due, every, schedule }] of missed.entries()) {
      const { id, scheduled_for } = executions[n];
      assert.equal(Date.parse(scheduled_for), due, `${name}: another time than the first missed one`);
      const [{ data }] = sent(list, "ting", id);
      assert.equal(data.text, note(due, schedule.timezone) + name);
      const [{ payload }] = sent(list, "hook", id);
      assert.deepEqual([payload.text, payload.late, payload.timezone], [name, true, schedule.timezone]);
      const today = await read(token, schedule.id);
      assert.equal(today.text, name, "the saved text changed");
      if (every) {
        const arrived = list.find((one) => one.id === id).arrived;
        const next = every === DAY ? due + DAY : before(arrived, every) + every;
        assert.equal(Date.parse(today.next_run_at), next, `${name}: the next time is ${today.next_run_at}`);
        assert.ok(next > Date.now());
      } else assert.equal(today.next_run_at, null, "the one for once has a next time");
    }

    for (const { name, schedule } of reminders.filter((one) => !one.due)) {
      const { body } = await expect(200, API, "GET", `/api/v2/schedules/${schedule.id}/executions`, { token });
      assert.equal(body.items.length, 0, `${name}: went out`);
    }
    const [first, second] = sent(list, "hook", waiting.execution.id);
    assert.deepEqual([first.payload.late, second.payload.late], [undefined, undefined], "the one that began on time has a note");
    assert.equal(second.payload.text, "waits for its webhook");

    const { body: { text: metrics } } = await call(WORKER, "GET", "/metrics");
    const skipped = Number(metrics.match(/^remind_reminders_left_out_total (\d+)/m)?.[1]);
    assert.ok(skipped >= BROKEN, `${skipped} broken ones are counted`);
    return `${missed.length} missed ones once each, with the right note and next time; the paused one and the one of later did not go out; `
      + "the one that waited for its webhook went on without a note";
  },

  async crowd() {
    await stand("forget", {});
    const token = await owner("Many");
    const { id } = await remind(API, token, reminder("many 1"));
    const due = time(Date.now() - 3 * HOUR);
    sql("crowd", [
      `UPDATE schedules SET next_run_at = ${due} WHERE id = '${id}'`,
      `INSERT INTO schedules SELECT (jsonb_populate_record(s, jsonb_build_object('id', gen_random_uuid(), 'reminder_text', 'many ' || n))).*
       FROM schedules s, generate_series(2, ${MANY}) n WHERE s.id = '${id}'`,
    ]);
    return `${MANY} reminders`;
  },
  async all(start) {
    // Without the reminders of the step before, whose next normal time can come meanwhile.
    const many = async () => (await calls()).filter((one) => one.name === "Many");
    await until(`${MANY} tings and webhooks`, 300, async () => counts(await many()).size >= 2 * MANY, 1000);
    await pause(5000);
    const list = await many();
    assert.equal(list.length, 2 * MANY, "something came twice");
    for (const kind of ["ting", "hook"]) {
      const texts = list.filter((one) => one.kind === kind).map((one) => {
        const body = JSON.parse(one.request.body);
        if (kind === "hook") assert.equal(body.payload.late, true);
        else assert.ok(body.data.text.startsWith("Late: "), body.data.text);
        return (body.data ?? body.payload).text.match(/many \d+$/)[0];
      });
      assert.equal(new Set(texts).size, MANY, `${kind}: not every reminder came`);
    }
    const seconds = (from) => ((Math.max(...list.map((one) => one.arrived)) - from) / 1000).toFixed(1);
    return `${MANY} missed reminders once each at Ting and at the webhook, all within ${seconds(Number(start))} s after the start of the worker, `
      + `${seconds(Math.min(...list.map((one) => one.arrived)))} s after the first one`;
  },
});
