import type { Metadata } from "next";
import { HydrationBoundary } from "@tanstack/react-query";
import { Testing } from "@/components/remind/testing";
import { reads } from "@/lib/remind/queries";
import { prefetch, workspace } from "@/lib/server/prefetch";

export const metadata: Metadata = { title: "Test environments" };

export default async function Page() {
  const { scope } = await workspace();
  return <HydrationBoundary state={await prefetch(reads.environments(false), reads.silicons(scope))}><Testing /></HydrationBoundary>;
}
