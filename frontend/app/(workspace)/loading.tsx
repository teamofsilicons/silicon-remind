"use client";
/** While a workspace page loads: its title bar and rows in their final places. */
import { usePathname } from "next/navigation";
import { LoadingRows, Page } from "@/components/foundation/layout/layout";
import { navItemFor } from "@/lib/navigation";

export default function Loading() {
  return <Page title={navItemFor(usePathname())?.label ?? "Loading"}><LoadingRows rows={5} /></Page>;
}
