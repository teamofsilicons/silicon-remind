/**
 * The app's mark (lib/app-logo.ts `LOGO_MARK`) in ink beside its name, as Silicon Accounts sets its own. Plain SVG,
 * server-rendered, shared by the public pages and the signed-in shell.
 */
import { appConfig } from "@/lib/app.config";
import { LOGO_MARK } from "@/lib/app-logo";
import styles from "./app-mark.module.css";

/** The wordmark's words: a link that shows the wordmark is named with them first (WCAG 2.5.3). */
export const BRAND_NAME = appConfig.brandPrefix ? `${appConfig.brandPrefix} ${appConfig.name}` : appConfig.name;

export function Wordmark() {
  return (
    <span className={styles.wordmark}>
      <svg viewBox={LOGO_MARK.viewBox} width={22} height={22} aria-hidden="true" focusable="false" dangerouslySetInnerHTML={{ __html: LOGO_MARK.body }} />
      <span>{appConfig.brandPrefix} <b>{appConfig.name}</b></span>
    </span>
  );
}
