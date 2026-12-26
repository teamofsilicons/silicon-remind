"use client";

/**
 * The signed-in workspace's frame: Silicon UI's AppShell, as on Silicon Accounts. Beside the page a sidebar with the
 * brand, Search (⌘K), the sections, the account and the docs; on a phone the same behind the menu button. The layout has
 * already checked the session, so nothing here asks who is signed in.
 */
import { usePathname, useRouter } from "next/navigation";
import { ViewTransition, useCallback, useEffect, type ReactNode } from "react";
import { BookOpen, CircleUserRound, LogOut } from "lucide-react";
import { AccountMenu, AccountMenuItem } from "@teamofsilicons/silicon-ui/account-menu";
import { AppShell, type AppShellProps } from "@teamofsilicons/silicon-ui/app-shell";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { NavItem, NavList } from "@teamofsilicons/silicon-ui/nav-list";
import { SiliconAnchor, SiliconProvider } from "@teamofsilicons/silicon-ui/provider";
import { BRAND_NAME, Wordmark } from "@/components/foundation/brand/app-mark";
import type { SessionAccount } from "@/lib/account";
import { appConfig } from "@/lib/app.config";
import { useSignOut } from "@/lib/client/session";
import { setCommandPaletteOpen, useCommandPaletteOpen, useCommands, useRegisterCommands } from "@/lib/commands";
import { kindNoun } from "@/lib/format";
import { navigationType, navItemFor } from "@/lib/navigation";
import { notifyError } from "@/lib/notify";
import styles from "./shell.module.css";

const PAGE_CLASSES = { "nav-forward": "page-forward", "nav-back": "page-back", "nav-fade": "page-fade", default: "page-fade" };

/** Its own component, so a page registering commands re-renders only this. */
function CommandShell(props: AppShellProps) {
  const commands = useCommands();
  const open = useCommandPaletteOpen();
  return (
    <AppShell
      {...props}
      commands={commands}
      onCommand={item => commands.find(entry => entry.id === item.id)?.run()}
      commandsOpen={open}
      onCommandsOpenChange={setCommandPaletteOpen}
    />
  );
}

export function WorkspaceShell({ account, accountsUrl, docsUrl, storeUrl, testEnvironments, children }: { account: SessionAccount; accountsUrl: string; docsUrl: string; storeUrl: string; /** Off where the deployment has none: the section would only say so. */ testEnvironments: boolean; children: ReactNode }) {
  const pathname = usePathname();
  const router = useRouter();
  const { signOut, pending } = useSignOut();
  const active = navItemFor(pathname);
  const sections = appConfig.nav.filter(item => testEnvironments || item.href !== "/testing");

  /** Every move the shell starts slides the page the way the sidebar goes. */
  const go = useCallback((href: string) => {
    if (href !== window.location.pathname) router.push(href, { transitionTypes: [navigationType(window.location.pathname, href)] });
  }, [router]);
  const leave = useCallback(() => void signOut().catch(failure => notifyError(failure, "Could not sign out")), [signOut]);

  // From 900px the page box scrolls, not the window, so a new page starts at its top.
  useEffect(() => {
    document.getElementById("main")?.scrollTo({ top: 0 });
  }, [pathname]);

  useRegisterCommands(() => [
    ...sections.map(({ href, label, icon: Icon, keywords }) => ({ id: `go.${href}`, label, group: "Go to", icon: <Icon size={16} strokeWidth={2} />, keywords, run: () => go(href) })),
    { id: "go.docs", label: `${appConfig.name} docs`, description: "Opens in a new tab", group: "Go to", icon: <BookOpen size={16} strokeWidth={2} />, keywords: ["docs", "help", "guide"], run: () => void window.open(docsUrl, "_blank", "noopener") },
    { id: "go.account", label: "Your account", description: "Silicon Accounts, in a new tab", group: "Account", icon: <CircleUserRound size={16} strokeWidth={2} />, keywords: ["account", "profile", "photo"], run: () => void window.open(accountsUrl, "_blank", "noopener") },
    { id: "account.signout", label: "Sign out", description: `Sign this browser out of ${appConfig.name}`, group: "Account", icon: <LogOut size={16} strokeWidth={2} />, keywords: ["logout", "log out"], run: leave },
  ], [go, leave, accountsUrl, docsUrl, testEnvironments]);

  return (
    <CommandShell
      brand={<a href={appConfig.home} className={styles.brand} aria-label={`${BRAND_NAME}, home`}><Wordmark /></a>}
      nav={
        // Plain links: AppShell closes the phone menu and hands the address to `go`, which next/link would answer first.
        <SiliconProvider link={SiliconAnchor}>
          <NavList label={appConfig.name} className={styles.nav}>
            {sections.map(({ href, label, icon: Icon }) => (
              <NavItem key={href} href={href} icon={<Icon strokeWidth={2} aria-hidden="true" />} active={active?.href === href} onIntent={() => router.prefetch(href)}>{label}</NavItem>
            ))}
          </NavList>
        </SiliconProvider>
      }
      account={place => (
        <AccountMenu name={account.display_name} avatarSrc={account.pfp_url ?? undefined} detail={`${account.id} · ${kindNoun(account.kind)}`} label={`Account menu, ${account.display_name}`} presentation={place === "menu" ? "list" : "menu"}>
          <AccountMenuItem href={accountsUrl} target="_blank" rel="noopener" icon={<CircleUserRound size={16} strokeWidth={2} />}>Your account</AccountMenuItem>
          <AccountMenuItem icon={<LogOut size={16} strokeWidth={2} />} disabled={pending} onClick={leave}>{pending ? "Signing out" : "Sign out"}</AccountMenuItem>
        </AccountMenu>
      )}
      links={
        <>
          <ButtonLink href={docsUrl} variant="soft" size="xs" target="_blank" rel="noopener">Docs</ButtonLink>
          <ButtonLink href={storeUrl} variant="soft" size="xs" target="_blank" rel="noopener">Silicon Apps</ButtonLink>
        </>
      }
      sidebarLabel={`${appConfig.name} sidebar`}
      onNavigate={({ href, event }) => {
        if (!href.startsWith("/")) return;
        event.preventDefault();
        go(href);
      }}
      storageKey="remind.sidebar-step"
    >
      <ViewTransition key={active?.href ?? pathname} enter={PAGE_CLASSES} exit={PAGE_CLASSES} default="none">
        <div className={styles.page}>{children}</div>
      </ViewTransition>
    </CommandShell>
  );
}
