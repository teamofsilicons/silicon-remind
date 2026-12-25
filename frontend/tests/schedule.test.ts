/** Cron fields to the editor's plan, the sentence lists show, and back. */
import assert from "node:assert/strict";
import { test } from "node:test";
import { formatDay } from "../lib/format";
import { clockIn, describe, planOf, planProblem, zoneName, timingOf } from "../lib/schedule";

const recurring = (cron: string) => ({ kind: "recurring" as const, cron, timezone: "UTC" });

test("every plan survives a round trip through its cron", () => {
  for (const [cron, repeat, words] of [
    ["0 9 * * *", "daily", "Every day at 9:00 AM"],
    ["30 17 * * 1-5", "weekdays", "Weekdays at 5:30 PM"],
    ["5 0 * * 1,4", "weekly", "Every Monday and Thursday at 12:05 AM"],
    ["15 8 31 * *", "monthly", "Every month on day 31 at 8:15 AM"],
    ["*/5 * * * *", "custom", "On schedule */5 * * * *"],
    ["0 9 * * 5L", "custom", "On schedule 0 9 * * 5L"],
    ["0 9 1 * 1", "custom", "On schedule 0 9 1 * 1"],
  ] as const) {
    const plan = planOf(recurring(cron), "UTC");
    assert.equal(plan.repeat, repeat, cron);
    assert.deepEqual(timingOf(plan), { kind: "recurring", cron });
    assert.equal(describe(recurring(cron)), words);
  }
  // Sunday is 0 and 7; all seven days are every day.
  assert.deepEqual(planOf(recurring("0 9 * * 6,7"), "UTC").days, [0, 6]);
  assert.equal(planOf(recurring("0 9 * * 0-6"), "UTC").repeat, "daily");
});

test("a one-time reminder takes its year from the next run, in its own time zone", () => {
  const timing = { kind: "one_time" as const, cron: "30 23 31 12 *", timezone: "Asia/Kolkata", next_run_at: "2026-12-31T18:00:00Z" };
  const plan = planOf(timing, "UTC");
  assert.equal(plan.repeat, "once");
  assert.equal(`${plan.date} ${plan.time}`, "2026-12-31 23:30");
  assert.deepEqual(timingOf(plan), { kind: "one_time", cron: "30 23 31 12 *" });
  // "The next 9:00", whatever the day: only a cron can say it, and it stays one-time.
  assert.deepEqual(timingOf(planOf({ ...timing, cron: "0 9 * * *" }, "UTC")), { kind: "one_time", cron: "0 9 * * *" });
});

test("a once plan must be ahead of now and within a year; weekly needs a day", () => {
  const plan = { ...planOf(null, "UTC"), repeat: "once" as const };
  const now = clockIn("Asia/Tokyo");
  assert.equal(planProblem(plan, "UTC"), null);
  assert.match(planProblem({ ...plan, ...now }, "Asia/Tokyo")!, /already passed in Asia\/Tokyo/);
  assert.match(planProblem({ ...plan, date: `${Number(now.date.slice(0, 4)) + 1}${now.date.slice(4)}` }, "Asia/Tokyo")!, /within the next 12 months/);
  assert.match(planProblem({ ...plan, repeat: "weekly", days: [] }, "UTC")!, /at least one day/);
});

test("days read as today, tomorrow and yesterday in the reader's time zone, then by name", () => {
  const now = new Date("2026-12-25T20:00:00Z"); // December 26, 1:30 AM in India
  assert.equal(formatDay("2026-12-25T18:35:00Z", "Asia/Kolkata", now), "Today");
  assert.equal(formatDay("2026-12-25T18:25:00Z", "Asia/Kolkata", now), "Yesterday");
  assert.equal(formatDay("2026-12-25T18:25:00Z", "UTC", now), "Today");
  assert.equal(formatDay("2026-12-26T00:05:00Z", "UTC", now), "Tomorrow");
  assert.equal(formatDay("2026-12-28T12:00:00Z", "UTC", now), "Monday, December 28");
  assert.equal(formatDay("2027-01-01T12:00:00Z", "UTC", now), "Friday, January 1, 2027");
});

test("renamed time zones go by their current names", () => {
  assert.equal(zoneName("Asia/Calcutta"), "Asia/Kolkata");
  assert.equal(zoneName("Europe/London"), "Europe/London");
});
