"use client";

/** A workspace page crashed: the shell stays, the page says so and offers to try again. */
import { useEffect } from "react";
import { RotateCcw } from "lucide-react";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Problem } from "@/components/foundation/feedback/problem";
import { appConfig } from "@/lib/app.config";

export default function WorkspaceError({ error, reset }: { error: Error & { digest?: string }; reset: () => void }) {
  useEffect(() => {
    console.error(error);
  }, [error]);
  return (
    <Problem
      icon={<RotateCcw strokeWidth={2} />}
      title="This page stopped working"
      reference={error.digest}
      actions={
        <>
          <Button onClick={reset}>Try again</Button>
          <ButtonLink href={appConfig.home} variant="secondary">{`Back to ${appConfig.nav[0]?.label}`}</ButtonLink>
        </>
      }
    >
      Something in the page failed. Try again; if it keeps happening, report it in Settings and quote the reference.
    </Problem>
  );
}
