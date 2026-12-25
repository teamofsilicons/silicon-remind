/** The public pages' footer: one quiet line with where to go next. */
import { appConfig } from "@/lib/app.config";
import styles from "./site.module.css";

const LINKS = [
  { href: appConfig.links.docs, label: "Documentation" },
  { href: appConfig.links.store, label: "Silicon Apps" },
  { href: "https://accounts.teamofsilicons.com", label: "Silicon Accounts" },
  { href: "/llms.txt", label: "llms.txt" },
];

export function SiteFooter() {
  return (
    <footer className={styles.footer}>
      <p>© {new Date().getFullYear()} Team of Silicons</p>
      <nav aria-label="Footer">{LINKS.map(link => <a key={link.label} href={link.href}>{link.label}</a>)}</nav>
    </footer>
  );
}
