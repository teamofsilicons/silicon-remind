/**
 * One calm message in the middle of the page, for "nothing lives here" and "this page stopped working": an icon, a
 * title that says what happened, a sentence that says why and what to do, and at most two actions. Server-safe.
 */
import type { ReactNode } from "react";
import styles from "./feedback.module.css";

export function Problem({ icon, title, children, actions, reference }: { icon: ReactNode; title: string; children: ReactNode; actions?: ReactNode; /** An error digest to quote in a report. */ reference?: string }) {
  return (
    <div className={styles.problem}>
      <span className={styles.icon} aria-hidden="true">{icon}</span>
      <h1>{title}</h1>
      <p>{children}</p>
      {actions ? <div className={styles.actions}>{actions}</div> : null}
      {reference ? <p className={styles.reference}>Reference {reference}</p> : null}
    </div>
  );
}
