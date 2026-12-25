"use client";

/**
 * A page crashed while rendering: say so plainly, keep the digest for a report, and offer to try again. This boundary is
 * part of every page's script, so it uses Silicon UI's links alone (no motion library).
 */
import { useEffect } from "react";
import { RotateCcw } from "lucide-react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Problem } from "@/components/foundation/feedback/problem";

export default function ErrorPage({ error, reset }: { error: Error & { digest?: string }; reset: () => void }) {
  useEffect(() => {
    console.error(error);
  }, [error]);
  return (
    <main id="main">
      <Problem
        icon={<RotateCcw strokeWidth={2} />}
        title="This page stopped working"
        reference={error.digest}
        actions={
          <>
            <ButtonLink href="" onClick={event => { event.preventDefault(); reset(); }}>Try again</ButtonLink>
            <ButtonLink href="/" variant="secondary">Go to the home page</ButtonLink>
          </>
        }
      >
        Something in the page failed. Try again; if it keeps happening, quote the reference when you report it.
      </Problem>
    </main>
  );
}
