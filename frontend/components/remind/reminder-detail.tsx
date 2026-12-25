"use client";

/** One reminder beside the list: its words, its timing, what its owner can do, and every delivery so far. */
import { Badge, type BadgeTone } from "@teamofsilicons/silicon-ui/badge";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { Drawer, DrawerContent, useDrawerItem } from "@teamofsilicons/silicon-ui/drawer";
import { HoldToConfirm } from "@teamofsilicons/silicon-ui/hold-to-confirm";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { Facts, LoadingRows, Row, Rows } from "@/components/foundation/layout/layout";
import { api } from "@/lib/client/api";
import { formatDateTime } from "@/lib/format";
import { reads, type Scope } from "@/lib/remind/queries";
import type { Execution, Schedule } from "@/lib/remind/types";
import { describe } from "@/lib/schedule";
import { More, useAction, usePages } from "./common";
import styles from "./reminders.module.css";

const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1).replace(/_/g, " ");
const tone = (status: string): BadgeTone => (status === "delivered" || status === "succeeded" ? "success" : /fail|dead|expired/.test(status) ? "danger" : "neutral");

interface DetailProps {
  scope: Scope;
  canManage: (schedule: Schedule) => boolean;
  onClose: () => void;
  onEdit: (schedule: Schedule) => void;
}

export function ReminderDetail({ schedule, ...props }: DetailProps & { schedule: Schedule | null }) {
  const shown = useDrawerItem(schedule);
  return (
    <Drawer open={schedule !== null} onOpenChange={open => { if (!open) props.onClose(); }}>
      {shown ? <DrawerContent title="Reminder details" description={shown.silicon_id}><Detail key={shown.id} schedule={shown} {...props} /></DrawerContent> : null}
    </Drawer>
  );
}

function Detail({ schedule, scope, canManage, onClose, onEdit }: DetailProps & { schedule: Schedule }) {
  const { act, busy, error } = useAction();
  const history = usePages<Execution>(reads.executions(scope, schedule.id));
  const paused = schedule.status === "paused";
  return (
    <div className={styles.detail}>
      <p className={styles.words}>{schedule.text}</p>
      {canManage(schedule) ? (
        <div className={styles.actions}>
          <Button size="sm" onClick={() => onEdit(schedule)}>Edit reminder</Button>
          <Button size="sm" variant="secondary" loading={busy} onClick={() => void act(() => api.patch(`/schedules/${schedule.id}`, { status: paused ? "active" : "paused" }), paused ? "Reminder resumed" : "Reminder paused")}>{paused ? "Resume" : "Pause"}</Button>
          <HoldToConfirm label="Hold to archive" confirmedLabel="Archived" tone="danger" disabled={busy} onConfirm={() => void act(() => api.delete(`/schedules/${schedule.id}`), "Reminder archived").then(ok => { if (ok) onClose(); })} />
        </div>
      ) : null}
      {error ? <ErrorAlert error={error} /> : null}
      <Facts
        items={[
          ["Repeats", describe(schedule)],
          ["Time zone", schedule.timezone],
          ["Status", schedule.section === "current" || schedule.status === "completed" ? sentence(schedule.status) : "Archived"],
          schedule.section === "current" && ["Next run", schedule.next_run_at && !paused ? formatDateTime(schedule.next_run_at) : "None while paused"],
          schedule.archived_at ? ["Archived", formatDateTime(schedule.archived_at)] : null,
          schedule.purge_after ? ["Kept until", formatDateTime(schedule.purge_after)] : null,
          ["Created", formatDateTime(schedule.created_at)],
          ["Schedule (cron)", <span key="cron" className="mono">{schedule.cron}</span>],
        ]}
      />
      <h3 className={styles.heading}>Delivery history</h3>
      {history.error ? <ErrorAlert error={history.error} retry={() => void history.refetch()} /> : history.isPending ? <LoadingRows rows={2} /> : history.items.length ? (
        <Rows label="Delivery history">
          {history.items.map(run => (
            <Row
              key={run.id}
              title={formatDateTime(run.scheduled_for)}
              detail={
                <>
                  {[run.delivered_at ? `Delivered ${formatDateTime(run.delivered_at)}` : null, run.ting_status && run.ting_status !== "untracked" ? `Ting ${run.ting_status}` : null, run.webhook_status && !["untracked", "none"].includes(run.webhook_status) ? `Webhooks ${run.webhook_status}` : null].filter(Boolean).join(" · ")}
                  {run.failure_reason ? <span className={styles.failure}> {run.failure_reason}</span> : null}
                </>
              }
            >
              <Badge size="sm" tone={tone(run.status)}>{sentence(run.status)}</Badge>
            </Row>
          ))}
        </Rows>
      ) : <p className={styles.muted}>This reminder has not fired yet.</p>}
      <More list={history}>Older deliveries</More>
    </div>
  );
}
