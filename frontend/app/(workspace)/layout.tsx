/**
 * The signed-in workspace around every page under it: the session is checked here on the server (no session: the hosted
 * sign-in, coming back to this page), along with who the service says it is and the chosen test environment, so the
 * browser starts with all three. One instance stays mounted while you move between pages.
 */
import type { ReactNode } from "react";
import { Providers } from "@/components/foundation/providers";
import { WorkspaceShell } from "@/components/foundation/shell/workspace-shell";
import { knownZone, PageHold, testEnvironmentsOffered, workspace } from "@/lib/server/prefetch";
import { requireSession } from "@/lib/server/rsc";
import { accountsOrigin, siteLinks } from "@/lib/server/site";

export default async function WorkspaceLayout({ children }: { children: ReactNode }) {
  const session = await requireSession();
  const [{ environment, identity }, testEnvironments, zone, accountsUrl] = await Promise.all([workspace(), testEnvironmentsOffered(), knownZone(), accountsOrigin()]);
  const links = siteLinks();
  return (
    <Providers session={{ signedIn: true, account: session.account, expiresAt: session.expiresAt }} environment={environment} identity={identity} zone={zone}>
      <WorkspaceShell account={session.account} accountsUrl={accountsUrl} docsUrl={links.docs} storeUrl={links.store} testEnvironments={testEnvironments}>{children}</WorkspaceShell>
      <PageHold />
    </Providers>
  );
}
