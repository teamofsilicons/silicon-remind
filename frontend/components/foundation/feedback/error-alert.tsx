/**
 * A failure shown where it happened, in the service's own words: what went wrong (message), what to do (hint) and the
 * request id to quote.
 *
 *   <ErrorAlert error={error} title="Reminders could not be loaded" retry={() => void list.refetch()} />
 */
import { Alert } from "@teamofsilicons/silicon-ui/alert";
import { Button } from "@teamofsilicons/silicon-ui/button";
import type { ApiErrorInit } from "@/lib/errors";
import { readableTimes } from "@/lib/format";
import styles from "./feedback.module.css";

export function ErrorAlert({ error, title, retry }: { error: Pick<ApiErrorInit, "message" | "hint" | "requestId" | "status">; title?: string; retry?: () => void }) {
  return (
    <Alert className={styles.alert} tone="danger" title={title ?? (error.status === 0 ? "The service could not be reached" : "That did not work")}>
      {readableTimes([error.message, error.hint].filter(Boolean).join(" "))}
      {error.requestId ? <span className={styles.reference}>Request {error.requestId}</span> : null}
      {retry ? <span className={styles.retry}><Button variant="secondary" size="sm" onClick={retry}>Try again</Button></span> : null}
    </Alert>
  );
}
