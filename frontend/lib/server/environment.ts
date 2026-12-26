import type { NextRequest, NextResponse } from "next/server";
import { secureCookies, serverEnv } from "./env";
import { seal, unseal } from "./seal";
export interface SelectedEnvironment {
  v: 1;
  account: string;
  id: string;
  name: string;
  key: string;
}
export const environmentCookieName = () =>
  `${secureCookies() ? "__Host-" : ""}remind_environment`;
export const selectedEnvironment = (request: NextRequest, account: string) =>
  openEnvironment(request.cookies.get(environmentCookieName())?.value, account);

/** Environment administration and sharing stay in Production, whatever is selected. */
export const usesEnvironment = (path: string) =>
  !/^\/?(test-environments|viewers|allowed-accounts)(\/|$)/.test(path);

/** The test environment a cookie holds, if this account chose it. */
export function openEnvironment(
  cookie: string | undefined,
  account: string,
): SelectedEnvironment | null {
  const value = unseal<SelectedEnvironment & { backend?: string }>(cookie, "remind-environment");
  if (
    value?.v !== 1 ||
    value.account !== account ||
    typeof value.id !== "string" ||
    typeof value.name !== "string" ||
    !/^[A-Za-z0-9]{32}$/.test(value.key)
  )
    return null;
  // A test key belongs to the Remind backend that made it. Choices live one day, so an unmarked one is a recent one.
  const { backend, ...choice } = value;
  return backend === undefined || backend === serverEnv().appApiUrl ? choice : null;
}
export function writeEnvironment(
  response: NextResponse,
  value: SelectedEnvironment | null,
) {
  response.cookies.set(
    environmentCookieName(),
    value ? seal({ ...value, backend: serverEnv().appApiUrl }, "remind-environment") : "",
    {
      httpOnly: true,
      secure: secureCookies(),
      sameSite: "lax",
      path: "/",
      maxAge: value ? 86400 : 0,
    },
  );
}
