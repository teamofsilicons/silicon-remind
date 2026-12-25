"use client";

/** What every workspace page shares: the chosen environment, who is signed in, reads, and actions with their errors. */
import { createContext, useContext, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { useInfiniteQuery, useQuery, useQueryClient, type InfiniteData } from "@tanstack/react-query";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { FlaskConical } from "lucide-react";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { api } from "@/lib/client/api";
import { ApiError, errorFromResponse } from "@/lib/errors";
import { notify } from "@/lib/notify";
import { reads, type Read, type Scope } from "@/lib/remind/queries";
import type { PageResult, Silicon } from "@/lib/remind/types";
import { readerZone, ZONE_COOKIE } from "@/lib/schedule";
import styles from "./common.module.css";

export type EnvironmentChoice = { id: string; name: string } | null;

const EnvironmentContext = createContext<EnvironmentChoice>(null);
const ZoneContext = createContext<string | null>(null);

/**
 * What the server knew about this visit: the chosen environment (changing it loads the page again, so it never goes
 * stale) and the reader's time zone from an earlier one. The zone is kept in a cookie for the next visit's first HTML.
 */
export function WorkspaceProvider({ environment, zone, children }: { environment: EnvironmentChoice; zone: string | null; children: ReactNode }) {
  useEffect(() => {
    if (readerZone() !== zone) document.cookie = `${ZONE_COOKIE}=${encodeURIComponent(readerZone())}; path=/; max-age=31536000; samesite=lax`;
  }, [zone]);
  return <EnvironmentContext value={environment}><ZoneContext value={zone}>{children}</ZoneContext></EnvironmentContext>;
}

export async function chooseEnvironment(id: string | null) {
  const response = await fetch("/auth/environment", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id }) });
  const body = await response.json();
  if (!response.ok) throw errorFromResponse(response, body, "POST", "/auth/environment");
  window.location.assign(window.location.pathname);
}

/** One answer; `enabled` is off while the page does not need it (yet). */
export function useRead<T>(request: Read<T>, enabled = true) {
  return useQuery({ queryKey: request.key, queryFn: ({ signal }) => api.get<T>(request.path, { query: request.query, signal }), enabled });
}

/** A list that comes in pages, flattened into `items`. */
export function usePages<T>(request: Read<PageResult<T>>, enabled = true) {
  const list = useInfiniteQuery({
    queryKey: request.key,
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) => api.get<PageResult<T>>(request.path, { query: { ...request.query, [request.cursor!]: pageParam }, signal }),
    getNextPageParam: last => last.next_cursor ?? undefined,
    select: (data: InfiniteData<PageResult<T>>) => data.pages.flatMap(page => page.items),
    enabled,
  });
  return { ...list, items: list.data ?? [] };
}

export function useRemind() {
  const environment = useContext(EnvironmentContext);
  const scope: Scope = environment?.id ?? "production";
  const identity = useRead(reads.identity(scope));
  return { scope, environment, identity, canManage: identity.data?.can_manage_reminders === true };
}

export const useSilicons = (scope: Scope) => usePages<Silicon>(reads.silicons(scope));

const never = () => () => undefined;
/** False in the server's HTML and while the browser takes it over. */
export const useHydrated = () => useSyncExternalStore(never, () => true, () => false);

/** The time zone to show times in, or null in the first HTML of a first visit: times wait for the browser to say. */
export function useReaderZone(): string | null {
  const known = useContext(ZoneContext);
  return useHydrated() ? readerZone() : known;
}

export function useAction() {
  const cache = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  async function act(work: () => Promise<unknown>, success: string) {
    setBusy(true);
    setError(null);
    try {
      await work();
      await cache.invalidateQueries({ queryKey: ["remind"] });
      notify.success(success);
      return true;
    } catch (failure) {
      setError(ApiError.from(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }
  return { act, busy, error };
}

/** Says at the top of every page that this is a test environment, with the way back. */
export function EnvironmentBanner() {
  const environment = useContext(EnvironmentContext);
  const { act, busy, error } = useAction();
  if (!environment) return null;
  return (
    <div className={styles.banner}>
      <FlaskConical size={16} strokeWidth={2} aria-hidden="true" />
      <p><strong>Testing · {environment.name}</strong> <span>Reminders and deliveries here are kept apart from Production.</span></p>
      <Button variant="secondary" size="sm" loading={busy} onClick={() => void act(() => chooseEnvironment(null), "Production selected")}>Back to Production</Button>
      {error ? <ErrorAlert error={error} /> : null}
    </div>
  );
}

/** The next page of a list, centred under it. */
export function More({ list, children }: { list: { hasNextPage: boolean; isFetchingNextPage: boolean; fetchNextPage: () => unknown }; children: ReactNode }) {
  if (!list.hasNextPage) return null;
  return <Button className={styles.more} variant="secondary" size="sm" loading={list.isFetchingNextPage} onClick={() => void list.fetchNextPage()}>{children}</Button>;
}
