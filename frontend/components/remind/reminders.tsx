"use client";

/** Reminders and Archive: every reminder this account can read, by the day it fires next (or was archived). */
import { lazy, Suspense, useState } from "react";
import { Archive, Bell, Pause, Play, Plus } from "lucide-react";
import { Badge } from "@teamofsilicons/silicon-ui/badge";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { Checkbox } from "@teamofsilicons/silicon-ui/checkbox";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import SegmentedControl from "@teamofsilicons/silicon-ui/segmented-control";
import { Select } from "@teamofsilicons/silicon-ui/select";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { Lead, LoadingRows, Page, Row, Rows, Section } from "@/components/foundation/layout/layout";
import { api } from "@/lib/client/api";
import { useRegisterCommands } from "@/lib/commands";
import { formatDay, formatTime, plural } from "@/lib/format";
import { reads } from "@/lib/remind/queries";
import type { Schedule } from "@/lib/remind/types";
import { describe, zoneName } from "@/lib/schedule";
import { EnvironmentBanner, More, useAction, useHydrated, usePages, useReaderZone, useRemind, useSilicons } from "./common";
import styles from "./reminders.module.css";

// Their code loads right after the page works, so the list does not wait for it.
const ReminderDetail = lazy(() => import("./reminder-detail").then(module => ({ default: module.ReminderDetail })));
const ReminderEditor = lazy(() => import("./reminder-editor").then(module => ({ default: module.ReminderEditor })));

const FILTERS = [{ value: "all", label: "All" }, { value: "active", label: "Active" }, { value: "paused", label: "Paused" }];
const ARCHIVE_FILTERS = [{ value: "all", label: "All" }, { value: "completed", label: "Completed" }];

/** Rows under the day they belong to, soonest first (the archive: latest first); those without a day come last. */
function byDay(rows: Schedule[], archived: boolean, zone: string): Array<[day: string, rows: Schedule[]]> {
  const at = (row: Schedule) => (archived ? row.archived_at : row.status === "paused" ? null : row.next_run_at);
  const time = (row: Schedule) => (at(row) ? Date.parse(at(row)!) * (archived ? -1 : 1) : Infinity);
  const groups = new Map<string, Schedule[]>();
  for (const row of [...rows].sort((a, b) => time(a) - time(b) || 0)) {
    const day = at(row) ? formatDay(at(row)!, zone) : row.status === "paused" ? "Paused" : "No upcoming run";
    groups.set(day, [...(groups.get(day) ?? []), row]);
  }
  return [...groups];
}

export function Reminders({ archived = false, initialSilicon = "all" }: { archived?: boolean; initialSilicon?: string }) {
  const { scope, identity, canManage } = useRemind();
  const { act, busy, error } = useAction();
  const [silicon, setSilicon] = useState(initialSilicon);
  const [status, setStatus] = useState("all");
  const [selected, setSelected] = useState<string[]>([]);
  const [openId, setOpenId] = useState<string | null>(null);
  const [editing, setEditing] = useState<Schedule | "new" | null>(null);
  const hydrated = useHydrated();
  const zone = useReaderZone();
  const silicons = useSilicons(scope);
  const list = usePages<Schedule>(reads.schedules(scope, archived, silicon, status));
  const owns = (row: Schedule) => canManage && !archived && row.owner?.uuid === identity.data?.uuid;
  const narrowed = silicon !== "all" || status !== "all";

  useRegisterCommands(() => (canManage ? [{ id: "reminders.new", label: "New reminder", group: "Reminders", icon: <Plus size={16} strokeWidth={2} />, keywords: ["create", "add", "schedule"], run: () => setEditing("new") }] : []), [canManage]);

  const narrow = (change: () => void) => {
    change();
    setSelected([]);
  };
  const setAll = (value: "paused" | "active") => void act(() => api.patch("/schedules", { schedule_ids: selected, status: value }), value === "paused" ? "Reminders paused" : "Reminders resumed").then(ok => { if (ok) setSelected([]); });
  const newReminder = <Button size="sm" onClick={() => setEditing("new")}><Plus size={16} strokeWidth={2} aria-hidden="true" />New reminder</Button>;

  return (
    <Page title={archived ? "Archive" : "Reminders"} actions={canManage && !archived ? newReminder : undefined} banner={<EnvironmentBanner />}>
      <Lead>{archived ? "Archived reminders and their delivery history stay readable for 45 days." : "What each Silicon is reminded of next. Times are in your time zone."}</Lead>
      {identity.error ? <ErrorAlert error={identity.error} retry={() => void identity.refetch()} /> : null}
      <div className={styles.toolbar}>
        <SegmentedControl label="Status" options={archived ? ARCHIVE_FILTERS : FILTERS} value={status} onValueChange={value => narrow(() => setStatus(value))} />
        {silicons.items.length > 1 || silicon !== "all" ? (
          <div className={styles.silicon}>
            <Select label="Silicon" value={silicon} onValueChange={value => narrow(() => setSilicon(value))} options={[{ value: "all", label: "Every Silicon" }, ...silicons.items.map(item => ({ value: item.uuid, label: item.display_name || item.silicon_id }))]} />
            <More list={silicons}>More Silicons</More>
          </div>
        ) : null}
      </div>
      {error ? <ErrorAlert error={error} /> : null}
      {selected.length ? (
        <div className={styles.selection} role="group" aria-label="Selected reminders">
          <span>{selected.length} selected</span>
          <Button size="sm" variant="secondary" loading={busy} onClick={() => setAll("paused")}><Pause size={16} strokeWidth={2} aria-hidden="true" />Pause selected</Button>
          <Button size="sm" variant="secondary" loading={busy} onClick={() => setAll("active")}><Play size={16} strokeWidth={2} aria-hidden="true" />Resume selected</Button>
          <Button size="sm" variant="ghost" onClick={() => setSelected([])}>Clear</Button>
        </div>
      ) : null}
      {list.error ? <ErrorAlert error={list.error} title="Reminders could not be loaded" retry={() => void list.refetch()} /> : null}
      {list.isPending || !zone ? <LoadingRows rows={5} /> : list.isSuccess && !list.items.length ? (
        <EmptyState
          icon={archived ? <Archive /> : <Bell />}
          title={narrowed ? "Nothing matches" : archived ? "Nothing archived" : "Nothing scheduled yet"}
          description={narrowed ? "No reminder fits these filters." : archived ? "Reminders come here once they fire for the last time, or when their Silicon archives them." : canManage ? "Write down what to remember and when. Remind keeps the clock." : "Your Silicons create their own reminders. They appear here as soon as they do."}
          action={narrowed ? <Button variant="secondary" size="sm" onClick={() => narrow(() => { setSilicon("all"); setStatus("all"); })}>Show all</Button> : canManage && !archived ? <Button variant="secondary" size="sm" onClick={() => setEditing("new")}>Write a reminder</Button> : undefined}
        />
      ) : byDay(list.items, archived, zone).map(([day, rows], index) => (
        <Section key={day} id={`day-${index}`} title={day}>
          <Rows>
            {rows.map(row => {
              const when = archived ? row.archived_at : row.next_run_at;
              return (
                <Row
                  key={row.id}
                  lead={owns(row) ? <Checkbox className={styles.check} aria-label={`Select ${row.text.slice(0, 60)}`} checked={selected.includes(row.id)} onCheckedChange={on => setSelected(ids => (on ? [...ids, row.id] : ids.filter(id => id !== row.id)))} /> : undefined}
                  title={<button type="button" className={styles.open} onClick={() => setOpenId(row.id)}>{row.text}</button>}
                  detail={[describe(row), zoneName(row.timezone) === zone ? null : row.timezone, silicons.items.length > 1 || !owns(row) ? row.silicon_id : null].filter(Boolean).join(" · ")}
                >
                  {row.status === "active" ? null : <Badge size="sm" tone={row.status === "completed" ? "success" : "neutral"}>{row.status === "completed" ? "Completed" : "Paused"}</Badge>}
                  {when && row.status !== "paused" ? <time dateTime={when} className={styles.time}>{formatTime(when, zone)}</time> : null}
                </Row>
              );
            })}
          </Rows>
        </Section>
      ))}
      {list.hasNextPage ? <p className={styles.partial}>These are the {plural(list.items.length, "newest reminder")}, so an older one may fire sooner.</p> : null}
      <More list={list}>Load older reminders</More>

      {/* Mounted once the browser runs: closed, they draw nothing, and mounted they can animate out. */}
      {hydrated ? (
        <Suspense>
          <ReminderDetail schedule={list.items.find(row => row.id === openId) ?? null} scope={scope} canManage={owns} onClose={() => setOpenId(null)} onEdit={row => { setOpenId(null); setEditing(row); }} />
          <ReminderEditor editing={editing} onClose={() => setEditing(null)} />
        </Suspense>
      ) : null}
    </Page>
  );
}
