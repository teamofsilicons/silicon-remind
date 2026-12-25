import type { Metadata } from "next";
import { HydrationBoundary } from "@tanstack/react-query";
import { Reminders } from "@/components/remind/reminders";
import { reads } from "@/lib/remind/queries";
import { prefetch, workspace } from "@/lib/server/prefetch";

export const metadata: Metadata = { title: "Archive" };

export default async function Page() {
  const { scope } = await workspace();
  return <HydrationBoundary state={await prefetch(reads.silicons(scope), reads.schedules(scope, true))}><Reminders archived /></HydrationBoundary>;
}
