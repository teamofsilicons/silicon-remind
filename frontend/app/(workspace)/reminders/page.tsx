import type { Metadata } from "next";
import { HydrationBoundary } from "@tanstack/react-query";
import { Reminders } from "@/components/remind/reminders";
import { reads } from "@/lib/remind/queries";
import { prefetch, workspace } from "@/lib/server/prefetch";

export const metadata: Metadata = { title: "Reminders" };

export default async function Page({ searchParams }: PageProps<"/reminders">) {
  const [{ scope }, query] = await Promise.all([workspace(), searchParams]);
  const silicon = typeof query.silicon === "string" ? query.silicon : undefined;
  return <HydrationBoundary state={await prefetch(reads.silicons(scope), reads.schedules(scope, false, silicon))}><Reminders key={silicon} initialSilicon={silicon} /></HydrationBoundary>;
}
