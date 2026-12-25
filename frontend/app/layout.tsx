/**
 * The root layout: <html> and <body>, Silicon UI's foundation with Silicon Accounts' tokens and face on top, and the
 * metadata every page shares. It ships no client code: the public pages stay server-rendered HTML, and the signed-in
 * workspace mounts its providers in app/(workspace)/layout.tsx. Every page renders per request (its CSP nonce changes).
 */
import "@teamofsilicons/silicon-ui/styles.css";
import "@/styles/tokens.css";
import "@/styles/base.css";
import type { Metadata, Viewport } from "next";
import { connection } from "next/server";
import type { ReactNode } from "react";
import { appConfig } from "@/lib/app.config";
import { publicOrigin } from "@/lib/server/site";
import { fontVariables } from "./fonts";

export async function generateMetadata(): Promise<Metadata> {
  const origin = publicOrigin();
  return {
    metadataBase: new URL(origin),
    title: { default: appConfig.name, template: `%s · ${appConfig.name}` },
    description: appConfig.description,
    applicationName: appConfig.name,
    referrer: "strict-origin-when-cross-origin",
    // The signed-in workspace is private; the landing page opens itself to search engines (app/page.tsx).
    robots: { index: false, follow: false },
    manifest: "/manifest.webmanifest",
    openGraph: { type: "website", siteName: appConfig.name, locale: "en_US", images: [{ url: `${origin}/og.png`, width: 1200, height: 630, alt: `${appConfig.name}: ${appConfig.tagline}` }] },
    twitter: { card: "summary_large_image" },
  };
}

export const viewport: Viewport = { width: "device-width", initialScale: 1, viewportFit: "cover", themeColor: "#FCFCFC", colorScheme: "light" };

export default async function RootLayout({ children }: { children: ReactNode }) {
  await connection();
  return (
    <html lang="en" data-theme="light" className={fontVariables}>
      <body>{children}</body>
    </html>
  );
}
