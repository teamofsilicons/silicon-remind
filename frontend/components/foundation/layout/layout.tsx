/**
 * The workspace's page frame and lists, as Silicon Accounts draws them: a pinned bar with the title and its actions over
 * one centred column; sections with a heading over a boxed list; rows with a lead, a title over a detail, and actions.
 */
import type { ReactNode } from "react";
import { Badge } from "@teamofsilicons/silicon-ui/badge";
import { PageBar } from "@teamofsilicons/silicon-ui/page-bar";
import styles from "./layout.module.css";

export function Page({ title, actions, banner, children }: { title: string; actions?: ReactNode; banner?: ReactNode; children: ReactNode }) {
  return (
    <>
      <PageBar title={title} actions={actions} />
      {banner}
      <div className={styles.page}>{children}</div>
    </>
  );
}

/** One line under the bar that says what the page is for. */
export const Lead = ({ children }: { children: ReactNode }) => <p className={styles.lead}>{children}</p>;

export function Section({ id, title, count, description, actions, children }: { id: string; title: string; count?: number; description?: ReactNode; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className={styles.section} aria-labelledby={id}>
      <div className={styles.head}>
        <div className={styles.headText}>
          <h2 id={id}>{title}{count ? <Badge size="sm">{count}</Badge> : null}</h2>
          {description ? <p>{description}</p> : null}
        </div>
        {actions}
      </div>
      {children}
    </section>
  );
}

export const Rows = ({ children, label }: { children: ReactNode; label?: string }) => <ul role="list" className={styles.rows} aria-label={label}>{children}</ul>;

/** `wide` sends several actions under the words on a phone; a single one stays at the row's end. */
export function Row({ lead, title, detail, wide, children }: { lead?: ReactNode; title: ReactNode; detail?: ReactNode; wide?: boolean; children?: ReactNode }) {
  return (
    <li className={styles.row} data-wide={wide || undefined}>
      {lead}
      <div className={styles.text}>
        <div className={styles.title}>{title}</div>
        {detail ? <div className={styles.detail}>{detail}</div> : null}
      </div>
      {children ? <div className={styles.actions}>{children}</div> : null}
    </li>
  );
}

/** A grey 28px tile for a row's icon. */
export const Tile = ({ children }: { children: ReactNode }) => <span className={styles.tile} aria-hidden="true">{children}</span>;

/** The boxed surface of a form or a paragraph inside a section. */
export const Box = ({ children }: { children: ReactNode }) => <div className={styles.box}>{children}</div>;

/** Labels and values, one line each. */
export function Facts({ items }: { items: Array<[label: string, value: ReactNode] | null | false> }) {
  return (
    <dl className={styles.facts}>
      {items.filter(item => !!item).map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}
    </dl>
  );
}

/** A page or a list on its way: rows in their places, never a spinner. */
export function LoadingRows({ rows = 3 }: { rows?: number }) {
  return <div className={styles.loading} aria-busy="true" role="status"><span className="sr-only">Loading</span>{Array.from({ length: rows }, (_, index) => <span key={index} />)}</div>;
}
