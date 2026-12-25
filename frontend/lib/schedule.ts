/**
 * Reminders keep their time as five cron fields. The editor shows a plan instead ("Every week, Monday, 9:00") and lists
 * show a sentence; this turns one into the other. A cron the plans cannot say stays a cron ("custom"), unchanged.
 */
import { formatTime } from "./format";

export type Repeat = "once" | "daily" | "weekdays" | "weekly" | "monthly" | "custom";

export interface Plan {
  repeat: Repeat;
  /** "2026-12-25", for once. */
  date: string;
  /** "09:00", 24 hours. */
  time: string;
  /** 0 is Sunday, for weekly. */
  days: number[];
  /** 1 to 31, for monthly. */
  day: number;
  cron: string;
  /** A custom cron that fires at its next matching time only. */
  customOnce: boolean;
}

type Timing = { kind: "one_time" | "recurring"; cron: string; timezone: string; next_run_at?: string | null };

const pad = (value: number) => String(value).padStart(2, "0");
const whole = (field: string, min: number, max: number) => (/^\d{1,2}$/.test(field) && Number(field) >= min && Number(field) <= max ? Number(field) : null);

/** The date and time an instant reads as in a time zone: "2026-12-25" and "09:00". */
export function clockIn(timezone: string, at: Date = new Date()): { date: string; time: string } {
  const parts = Object.fromEntries(new Intl.DateTimeFormat("en-US", { timeZone: timezone, year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).formatToParts(at).map(part => [part.type, part.value]));
  return { date: `${parts.year}-${parts.month}-${parts.day}`, time: `${parts.hour}:${parts.minute}` };
}

/** Cron weekdays ("1-5", "1,3", "7") as sorted day numbers, or null for anything fancier. */
function weekdays(field: string): number[] | null {
  const days = new Set<number>();
  for (const part of field.split(",")) {
    const range = /^([0-7])(?:-([0-7]))?$/.exec(part);
    if (!range) return null;
    const from = Number(range[1]);
    const to = Number(range[2] ?? range[1]);
    if (to < from) return null;
    for (let day = from; day <= to; day++) days.add(day % 7);
  }
  return [...days].sort();
}

/** What the editor starts from: a new reminder (tomorrow at nine), or an existing one's plan. */
export function planOf(timing: Timing | null, timezone: string): Plan {
  const tomorrow = clockIn(timezone, new Date(Date.now() + 86_400_000)).date;
  const base: Plan = { repeat: "daily", date: tomorrow, time: "09:00", days: [1], day: 1, cron: timing?.cron ?? "0 9 * * *", customOnce: timing?.kind === "one_time" };
  if (!timing) return base;
  const fields = timing.cron.trim().split(/\s+/);
  const [minute, hour] = [whole(fields[0] ?? "", 0, 59), whole(fields[1] ?? "", 0, 23)];
  if (fields.length !== 5 || minute === null || hour === null) return { ...base, repeat: "custom" };
  const [, , dayOfMonth, month, weekday] = fields as [string, string, string, string, string];
  const plan = { ...base, time: `${pad(hour)}:${pad(minute)}` };
  if (timing.kind === "one_time") {
    // A cron has no year: the next run says which one.
    if (whole(dayOfMonth, 1, 31) === null || whole(month, 1, 12) === null || weekday !== "*" || !timing.next_run_at) return { ...plan, repeat: "custom" };
    return { ...plan, repeat: "once", date: clockIn(timing.timezone, new Date(timing.next_run_at)).date };
  }
  if (month !== "*") return { ...plan, repeat: "custom" };
  if (dayOfMonth === "*" && weekday === "*") return { ...plan, repeat: "daily" };
  if (dayOfMonth === "*") {
    const days = weekdays(weekday);
    if (!days) return { ...plan, repeat: "custom" };
    if (days.length === 7) return { ...plan, repeat: "daily" };
    return { ...plan, repeat: days.join() === "1,2,3,4,5" ? "weekdays" : "weekly", days };
  }
  const day = whole(dayOfMonth, 1, 31);
  return day !== null && weekday === "*" ? { ...plan, repeat: "monthly", day } : { ...plan, repeat: "custom" };
}

/** The kind and cron the service stores for a plan. */
export function timingOf(plan: Plan): { kind: Timing["kind"]; cron: string } {
  if (plan.repeat === "custom") return { kind: plan.customOnce ? "one_time" : "recurring", cron: plan.cron.trim() };
  const [hour, minute] = plan.time.split(":").map(Number);
  const at = `${minute} ${hour}`;
  if (plan.repeat === "once") {
    const [, month, day] = plan.date.split("-").map(Number);
    return { kind: "one_time", cron: `${at} ${day} ${month} *` };
  }
  if (plan.repeat === "monthly") return { kind: "recurring", cron: `${at} ${plan.day} * *` };
  if (plan.repeat === "daily") return { kind: "recurring", cron: `${at} * * *` };
  return { kind: "recurring", cron: `${at} * * ${plan.repeat === "weekdays" ? "1-5" : plan.days.join(",")}` };
}

/** Why a plan cannot be saved, or null. The service checks a custom cron and the time zone itself. */
export function planProblem(plan: Plan, timezone: string): string | null {
  if (plan.repeat !== "custom" && !/^\d{2}:\d{2}$/.test(plan.time)) return "Choose a time.";
  if (plan.repeat === "weekly" && !plan.days.length) return "Choose at least one day of the week.";
  if (plan.repeat !== "once") return null;
  const now = clockIn(timezone);
  if (`${plan.date} ${plan.time}` <= `${now.date} ${now.time}`) return `That time has already passed in ${timezone}. Choose a later one.`;
  // The stored cron has no year, so a date a year or more away would fire on this year's.
  if (plan.date >= `${Number(now.date.slice(0, 4)) + 1}${now.date.slice(4)}`) return "Choose a date within the next 12 months.";
  return null;
}

const dayName = (day: number, width: "long" | "short") => new Intl.DateTimeFormat("en-US", { weekday: width, timeZone: "UTC" }).format(Date.UTC(2023, 0, 1 + day));
export const DAYS = [1, 2, 3, 4, 5, 6, 0].map(day => ({ value: String(day), label: dayName(day, "short") }));

function clock(time: string): string {
  const [hour, minute] = time.split(":").map(Number) as [number, number];
  return formatTime(Date.UTC(2023, 0, 1, hour, minute), "UTC");
}

/** Browsers still report these zones by the names they had before; the time zone database renamed them. */
const RENAMED: Record<string, string> = {
  "America/Buenos_Aires": "America/Argentina/Buenos_Aires",
  "America/Godthab": "America/Nuuk",
  "Asia/Calcutta": "Asia/Kolkata",
  "Asia/Katmandu": "Asia/Kathmandu",
  "Asia/Rangoon": "Asia/Yangon",
  "Asia/Saigon": "Asia/Ho_Chi_Minh",
  "Atlantic/Faeroe": "Atlantic/Faroe",
  "Europe/Kiev": "Europe/Kyiv",
};
export const zoneName = (zone: string) => RENAMED[zone] ?? zone;
export const ZONE_COOKIE = "remind_zone";
/** The reader's own time zone, by its current name. */
export const readerZone = () => zoneName(Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC");

/** "Every day at 9:00 AM", in the reminder's own time zone; a custom cron reads as itself. */
export function describe(timing: Timing): string {
  const plan = planOf(timing, "UTC");
  const at = `at ${clock(plan.time)}`;
  switch (plan.repeat) {
    case "once": return "Once";
    case "daily": return `Every day ${at}`;
    case "weekdays": return `Weekdays ${at}`;
    case "weekly": return `Every ${new Intl.ListFormat("en-US").format(DAYS.map(option => Number(option.value)).filter(day => plan.days.includes(day)).map(day => dayName(day, plan.days.length > 2 ? "short" : "long")))} ${at}`;
    case "monthly": return `Every month on day ${plan.day} ${at}`;
    default: return timing.kind === "one_time" ? "Once" : `On schedule ${timing.cron}`;
  }
}
