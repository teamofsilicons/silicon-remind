/** Any address the site does not know: a public page, server-rendered, in the landing page's frame. */
import type { Metadata } from "next";
import { Compass } from "lucide-react";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Problem } from "@/components/foundation/feedback/problem";
import { SiteFooter } from "@/components/site/site-footer";
import { SiteHeader } from "@/components/site/site-header";
import { appConfig } from "@/lib/app.config";
import { getSession } from "@/lib/server/rsc";
import { siteLinks } from "@/lib/server/site";

export const metadata: Metadata = { title: { absolute: `Not found · ${appConfig.name}` }, robots: { index: false, follow: true } };

export default async function NotFound() {
  const signedIn = (await getSession()) !== null;
  return (
    <>
      <SiteHeader signedIn={signedIn} />
      <main id="main" tabIndex={-1}>
        <Problem
          icon={<Compass strokeWidth={2} />}
          title="Nothing lives at this address"
          actions={
            <>
              <ButtonLink href={signedIn ? appConfig.home : "/"}>{signedIn ? `Open ${appConfig.name}` : "Go to the home page"}</ButtonLink>
              <ButtonLink href={siteLinks().docs} variant="secondary">Read the docs</ButtonLink>
            </>
          }
        >
          This is not a page of {appConfig.name}. Check the link, or start again from the home page.
        </Problem>
      </main>
      <SiteFooter />
    </>
  );
}
