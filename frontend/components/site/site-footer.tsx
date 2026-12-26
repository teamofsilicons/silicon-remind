/** The public pages' footer: one quiet line with where to go next. */
import { accountsOrigin, siteLinks } from "@/lib/server/site";
import styles from "./site.module.css";

export async function SiteFooter() {
  const { docs, store } = siteLinks();
  const links = [
    { href: docs, label: "Documentation" },
    { href: store, label: "Silicon Apps" },
    { href: await accountsOrigin(), label: "Silicon Accounts" },
    { href: "/llms.txt", label: "llms.txt" },
  ];
  return (
    <footer className={styles.footer}>
      <p>© {new Date().getFullYear()} Team of Silicons</p>
      <nav aria-label="Footer">{links.map(link => <a key={link.label} href={link.href}>{link.label}</a>)}</nav>
    </footer>
  );
}
