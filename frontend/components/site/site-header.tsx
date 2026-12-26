/**
 * The public pages' header, as on Silicon Accounts: the wordmark, the page's destinations in one quiet group, and the way
 * in. Server-rendered; the phone menu is the browser's own popover, so it works before any script.
 */
import { Menu } from "lucide-react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { BRAND_NAME, Wordmark } from "@/components/foundation/brand/app-mark";
import { appConfig } from "@/lib/app.config";
import { siteLinks } from "@/lib/server/site";
import styles from "./site.module.css";

export function SiteHeader({ signedIn }: { signedIn: boolean }) {
  const { docs, store } = siteLinks();
  const links = [
    { href: "/#for-carbons", label: "For Carbons" },
    { href: "/#for-silicons", label: "For Silicons" },
    { href: docs, label: "Docs" },
    { href: store, label: "Silicon Apps" },
  ];
  return (
    <header className={styles.header}>
      <a className="skip-link" href="#main">Skip to content</a>
      <div className={styles.bar}>
        <a href="/" className={styles.brand} aria-label={`${BRAND_NAME}, home`}><Wordmark /></a>
        <nav className={styles.group} aria-label="Site">{links.map(link => <a key={link.label} href={link.href}>{link.label}</a>)}</nav>
        <div className={styles.end}>
          <ButtonLink size="sm" href={signedIn ? appConfig.home : "/auth/sign-in"}>{signedIn ? `Open ${appConfig.name}` : "Sign in"}</ButtonLink>
          <button type="button" className={styles.toggle} popoverTarget="site-menu" aria-label="Menu"><Menu size={20} strokeWidth={2} aria-hidden="true" /></button>
        </div>
      </div>
      <nav id="site-menu" popover="auto" className={styles.menu} aria-label="Menu">{links.map(link => <a key={link.label} href={link.href}>{link.label}</a>)}</nav>
    </header>
  );
}
