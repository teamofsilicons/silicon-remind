import type { Metadata } from "next";
import { HydrationBoundary } from "@tanstack/react-query";
import { Settings } from "@/components/remind/settings";
import { reads } from "@/lib/remind/queries";
import { prefetch } from "@/lib/server/prefetch";
import { accountsOrigin } from "@/lib/server/site";

export const metadata: Metadata = { title: "Settings" };

export default async function Page() {
  return <HydrationBoundary state={await prefetch(reads.health())}><Settings accountsUrl={accountsOrigin()} /></HydrationBoundary>;
}
