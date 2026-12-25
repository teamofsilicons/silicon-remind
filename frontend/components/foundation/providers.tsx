"use client";

/**
 * Everything the signed-in workspace shares, mounted once by its layout: the query cache (started with who is signed in,
 * read on the server), next/link as the link every Silicon UI component renders, toasts, and the session keeper. The
 * public pages mount none of this.
 */
import Link from "next/link";
import { useEffect, useState, type ReactNode } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { SiliconProvider } from "@teamofsilicons/silicon-ui/provider";
import { ToastStack, ToastStackProvider, useToastStack } from "@teamofsilicons/silicon-ui/toast-stack";
import { WorkspaceProvider, type EnvironmentChoice } from "@/components/remind/common";
import type { SessionView } from "@/lib/account";
import { createQueryClient } from "@/lib/client/query";
import { startSessionKeeper } from "@/lib/client/session";
import { connectToasts } from "@/lib/notify";
import { reads } from "@/lib/remind/queries";
import type { Identity } from "@/lib/remind/types";

/** Hands the mounted toast stack to lib/notify, so toasts can be raised from anywhere. */
function ToastBridge() {
  const { toast, update, dismiss } = useToastStack();
  useEffect(() => connectToasts({ toast, update, dismiss }), [toast, update, dismiss]);
  return null;
}

export function Providers({ session, environment, identity, zone, children }: { session: SessionView; environment: EnvironmentChoice; identity: Identity | null; zone: string | null; children: ReactNode }) {
  const [client] = useState(() => {
    const created = createQueryClient();
    if (identity) created.setQueryData(reads.identity(environment?.id ?? "production").key, identity);
    return created;
  });

  // The keeper refreshes the sign-in ahead of expiry (lib/client/session.ts). A later render can hand it a newer expiry.
  useEffect(() => {
    startSessionKeeper(session);
  }, [session]);

  return (
    <QueryClientProvider client={client}>
      <SiliconProvider link={Link}>
        <ToastStackProvider>
          <WorkspaceProvider environment={environment} zone={zone}>{children}</WorkspaceProvider>
          <ToastBridge />
          <ToastStack label="Notifications" />
        </ToastStackProvider>
      </SiliconProvider>
    </QueryClientProvider>
  );
}
