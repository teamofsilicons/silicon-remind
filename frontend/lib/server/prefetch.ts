/**
 * Reads a page's data on the server, beside its service, and hands it to the browser's query cache with the HTML. A read
 * that fails or is slow is simply left out: the browser asks again and shows the failure where it belongs.
 */
import "server-only";
import { dehydrate, QueryClient, type DehydratedState } from "@tanstack/react-query";
import { cookies } from "next/headers";
import { cache } from "react";
import type { Read, Scope } from "../remind/queries";
import { reads } from "../remind/queries";
import type { Identity } from "../remind/types";
import { ZONE_COOKIE } from "../schedule";
import { currentEnvironment, tryApiFetch } from "./rsc";

const PATIENCE_MS = 3_000;
const HOLD_MS = 400;

const read = <T>({ path, query }: Read<T>) => tryApiFetch<T>(path, { query, signal: AbortSignal.timeout(PATIENCE_MS) });

/** The chosen environment (without its key) and who the service says is signed in, once per request. */
export const workspace = cache(async () => {
  const environment = await currentEnvironment();
  const scope: Scope = environment?.id ?? "production";
  const identity: Identity | null = (await read(reads.identity(scope))).data;
  return { scope, environment: environment ? { id: environment.id, name: environment.name } : null, identity };
});

export async function prefetch(...wanted: Read<unknown>[]): Promise<DehydratedState> {
  const client = new QueryClient();
  await Promise.all(wanted.map(async request => {
    const { data, error } = await read(request);
    if (!error) client.setQueryData(request.key, request.cursor ? { pages: [data], pageParams: [null] } : data);
  }));
  ready().resolve();
  return dehydrate(client);
}

/** Settles when the page of this request has its data. */
const ready = cache(() => Promise.withResolvers<void>());

/**
 * Rendered by the workspace layout beside the page: holds a full page load until the page has its data (briefly), so
 * the first HTML carries the page. Otherwise it carries loading.tsx, which React keeps on screen for at least 300 ms.
 * Moving between sections does not render the layout, so there loading.tsx still answers at once.
 */
export async function PageHold() {
  await Promise.race([ready().promise, new Promise(resolve => setTimeout(resolve, HOLD_MS))]);
  return null;
}

/** The reader's time zone as their browser told an earlier visit (a cookie, so checked), or null. */
export async function knownZone(): Promise<string | null> {
  const zone = (await cookies()).get(ZONE_COOKIE)?.value;
  try {
    return zone && new Intl.DateTimeFormat("en-US", { timeZone: zone }) ? zone : null;
  } catch {
    return null;
  }
}

let environmentsOffered: { value: boolean; until: number } | null = null;

/** Whether this deployment has test environments at all (one answer for everyone, asked again every five minutes). */
export async function testEnvironmentsOffered(): Promise<boolean> {
  if (environmentsOffered && environmentsOffered.until > Date.now()) return environmentsOffered.value;
  const { error } = await read(reads.environments(false));
  if (error && error.code !== "test_environments_unavailable") return true;
  environmentsOffered = { value: !error, until: Date.now() + 5 * 60_000 };
  return environmentsOffered.value;
}
