"use client";

/** Writing a reminder: the words, how often, when, and in which time zone. Cron stays available under "Custom". */
import { useState } from "react";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { Checkbox } from "@teamofsilicons/silicon-ui/checkbox";
import { ChipGroup } from "@teamofsilicons/silicon-ui/chip-group";
import { Combobox } from "@teamofsilicons/silicon-ui/combobox";
import { Dialog, DialogContent } from "@teamofsilicons/silicon-ui/dialog";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { Select } from "@teamofsilicons/silicon-ui/select";
import { Textarea } from "@teamofsilicons/silicon-ui/textarea";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { api } from "@/lib/client/api";
import type { Schedule } from "@/lib/remind/types";
import { clockIn, DAYS, planOf, planProblem, readerZone, timingOf, zoneName, type Plan, type Repeat } from "@/lib/schedule";
import { useAction } from "./common";
import styles from "./reminders.module.css";

const REPEATS: Array<{ value: Repeat; label: string }> = [
  { value: "once", label: "Once" },
  { value: "daily", label: "Every day" },
  { value: "weekdays", label: "Every weekday" },
  { value: "weekly", label: "Every week" },
  { value: "monthly", label: "Every month" },
  { value: "custom", label: "Custom (cron)" },
];
const DAYS_OF_MONTH = Array.from({ length: 31 }, (_, index) => ({ value: String(index + 1), label: String(index + 1) }));

export function ReminderEditor({ editing, onClose }: { editing: Schedule | "new" | null; onClose: () => void }) {
  return (
    <Dialog open={editing !== null} onOpenChange={open => { if (!open) onClose(); }}>
      {editing ? (
        // A press outside would throw away what was typed: Escape and the buttons close it.
        <DialogContent className={styles.editor} title={editing === "new" ? "New reminder" : "Edit reminder"} onPointerDownOutside={event => event.preventDefault()}>
          <Form schedule={editing === "new" ? null : editing} onClose={onClose} />
        </DialogContent>
      ) : null}
    </Dialog>
  );
}

function Form({ schedule, onClose }: { schedule: Schedule | null; onClose: () => void }) {
  const { act, busy, error } = useAction();
  const [text, setText] = useState(schedule?.text ?? "");
  const [timezone, setTimezone] = useState(() => schedule?.timezone ?? readerZone());
  const [plan, setPlan] = useState<Plan>(() => planOf(schedule, timezone));
  const [problem, setProblem] = useState<string | null>(null);
  const [zones] = useState(() => [...new Set([timezone, "UTC", ...Intl.supportedValuesOf("timeZone").map(zoneName)])].map(zone => ({ value: zone, label: zone, keywords: [zone.replace(/[_/]/g, " ")] })));
  const change = (patch: Partial<Plan>) => {
    setPlan(current => ({ ...current, ...patch }));
    setProblem(null);
  };

  return (
    <form
      className={styles.form}
      onSubmit={event => {
        event.preventDefault();
        const wrong = timezone ? planProblem(plan, timezone) : "Choose a time zone.";
        setProblem(wrong);
        if (wrong) return;
        const body = { text, timezone, ...timingOf(plan) };
        void act(() => (schedule ? api.patch(`/schedules/${schedule.id}`, body) : api.post("/schedules", body)), schedule ? "Reminder updated" : "Reminder created").then(ok => { if (ok) onClose(); });
      }}
    >
      {error ? (
        // The service only says "invalid data"; of what this form sends, only a typed schedule can be.
        <ErrorAlert error={error.code === "validation_failed" && plan.repeat === "custom" ? { status: error.status, requestId: error.requestId, message: "Remind cannot read that schedule.", hint: "Check its five fields: minute, hour, day of the month, month and weekday." } : error} />
      ) : null}
      <Textarea label="Reminder" value={text} onChange={event => setText(event.target.value)} placeholder="Check that last night’s deploy is healthy" maxLength={100000} rows={3} required />
      <div className={styles.pair}>
        <Select label="Repeat" value={plan.repeat} onValueChange={value => {
          const timing = timingOf(plan);
          change({ repeat: value as Repeat, cron: timing.cron, customOnce: timing.kind === "one_time" });
        }} options={REPEATS} />
        {plan.repeat === "custom" ? (
          <Input label="Schedule (cron)" className="mono" value={plan.cron} onChange={event => change({ cron: event.target.value })} required />
        ) : (
          <Input label="Time" type="time" value={plan.time} onChange={event => change({ time: event.target.value })} required />
        )}
        {plan.repeat === "once" ? <Input label="Date" type="date" value={plan.date} min={timezone ? clockIn(timezone).date : undefined} onChange={event => change({ date: event.target.value })} required /> : null}
        {plan.repeat === "monthly" ? <Select label="Day of the month" value={String(plan.day)} onValueChange={value => change({ day: Number(value) })} options={DAYS_OF_MONTH} description={plan.day > 28 ? "Shorter months are skipped." : undefined} /> : null}
      </div>
      {plan.repeat === "weekly" ? (
        <div className={styles.field}>
          <span className={styles.label} aria-hidden="true">Days</span>
          <ChipGroup label="Days" multiple options={DAYS} value={plan.days.map(String)} onValueChange={days => change({ days: days.map(Number).sort() })} />
        </div>
      ) : null}
      {plan.repeat === "custom" ? (
        <>
          <p className={styles.muted}>Five fields: minute, hour, day of the month, month, weekday. <span className="mono">*/30 9-17 * * 1-5</span> is every half hour of the working day.</p>
          <Checkbox label="Only at the next matching time" checked={plan.customOnce} onCheckedChange={on => change({ customOnce: on === true })} />
        </>
      ) : null}
      <Combobox label="Time zone" options={zones} value={timezone} onValueChange={setTimezone} emptyMessage="No time zone has that name" />
      {problem ? <p className={styles.problem} role="alert">{problem}</p> : null}
      <div className={styles.submit}>
        <Button type="button" variant="ghost" onClick={onClose}>Cancel</Button>
        <Button type="submit" loading={busy}>{schedule ? "Save changes" : "Create reminder"}</Button>
      </div>
    </form>
  );
}
