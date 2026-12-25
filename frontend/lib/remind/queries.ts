/**
 * What the workspace reads, named once: the server fetches these with the page (lib/server/prefetch.ts) and the
 * browser keeps them fresh (components/remind/common.tsx), under the same cache key.
 */
import type { Allowance, Environment, Execution, Grant, Identity, PageResult, Schedule, Silicon, Subscription, Ting } from "./types";

export interface Read<T> {
  key: readonly unknown[];
  path: string;
  query?: Record<string, string | number | boolean | undefined>;
  /** The query parameter that asks for the next page; set on lists that have pages. */
  cursor?: string;
  /** Never set: carries the answer's type. */
  answer?: T;
}

/** The environment id, or "production". */
export type Scope = string;
const LIMIT = 100;

export const reads = {
  identity: (scope: Scope): Read<Identity> => ({ key: ["remind", scope, "identity"], path: "/auth/me" }),
  silicons: (scope: Scope): Read<PageResult<Silicon>> => ({ key: ["remind", scope, "silicons"], path: "/silicons", query: { limit: LIMIT }, cursor: "after" }),
  schedules: (scope: Scope, archived: boolean, silicon = "all", status = "all"): Read<PageResult<Schedule>> => ({
    key: ["remind", scope, "schedules", archived, silicon, status],
    path: "/schedules",
    query: { section: archived ? "archived" : "current", silicon_id: silicon === "all" ? undefined : silicon, status: status === "all" ? undefined : status, limit: LIMIT },
    cursor: "cursor",
  }),
  executions: (scope: Scope, id: string): Read<PageResult<Execution>> => ({ key: ["remind", scope, "executions", id], path: `/schedules/${id}/executions`, query: { limit: 20 }, cursor: "cursor" }),
  viewers: (): Read<{ granted: Grant[]; received: Grant[] }> => ({ key: ["remind", "production", "viewers"], path: "/viewers" }),
  allowed: (silicon: string): Read<{ items: Allowance[] }> => ({ key: ["remind", "production", "allowed", silicon], path: "/allowed-accounts", query: { silicon_id: silicon } }),
  webhooks: (scope: Scope): Read<{ items: Subscription[] }> => ({ key: ["remind", scope, "webhooks"], path: "/webhooks" }),
  ting: (scope: Scope): Read<Ting> => ({ key: ["remind", scope, "ting"], path: "/ting" }),
  environments: (retired: boolean): Read<PageResult<Environment>> => ({ key: ["remind", "production", "environments", retired], path: "/test-environments", query: { include_deleted: retired }, cursor: "after" }),
  health: (): Read<unknown> => ({ key: ["remind", "health"], path: "/health/ready" }),
};
