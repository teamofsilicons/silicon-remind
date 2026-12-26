import type { Metadata } from "next";
import { HydrationBoundary } from "@tanstack/react-query";
import { Webhooks } from "@/components/remind/webhooks";
import { reads } from "@/lib/remind/queries";
import { prefetch, workspace } from "@/lib/server/prefetch";
import { siteLinks } from "@/lib/server/site";

export const metadata: Metadata = { title: "Delivery" };

export default async function Page() {
  const { scope, identity } = await workspace();
  return <HydrationBoundary state={await prefetch(reads.webhooks(scope), ...(identity?.can_manage_reminders ? [reads.ting(scope)] : []))}><Webhooks tingUrl={siteLinks().ting} /></HydrationBoundary>;
}
