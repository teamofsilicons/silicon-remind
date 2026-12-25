/**
 * A command to copy, server-rendered: a titled header with a copy button over the source. The button is wired by the one
 * script island (components/site/enhancer.tsx) through its data attributes, and stays hidden without script.
 */
import { Check, Copy } from "lucide-react";
import styles from "./code-block.module.css";

export function CodeBlock({ code, title }: { code: string; title: string }) {
  return (
    <figure className={styles.block} data-docs-code="">
      <figcaption>
        <span>{title}</span>
        <button type="button" className={styles.copy} data-copy="" data-js-only="" data-state="idle" aria-label={`Copy ${title}`} data-label={`Copy ${title}`}>
          <Copy size={16} strokeWidth={2} aria-hidden="true" data-icon="idle" />
          <Check size={16} strokeWidth={2} aria-hidden="true" data-icon="copied" />
        </button>
      </figcaption>
      <pre tabIndex={0} aria-label={title}><code>{code}</code></pre>
    </figure>
  );
}
