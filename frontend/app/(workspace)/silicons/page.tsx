import type { Metadata } from "next";
import { HydrationBoundary } from "@tanstack/react-query";
import { Sharing } from "@/components/remind/sharing";
import { reads } from "@/lib/remind/queries";
import { prefetch, workspace } from "@/lib/server/prefetch";

export const metadata: Metadata = { title: "Silicons & sharing" };

export default async function Page() {
  const { scope } = await workspace();
  return <HydrationBoundary state={await prefetch(reads.silicons(scope), ...(scope === "production" ? [reads.viewers()] : []))}><Sharing /></HydrationBoundary>;
}
