/**
 * GET /og.png: the app's Open Graph image (1200 by 630): the mark and the name over the landing page's two-line headline,
 * in Allo on white. Everything comes from lib/app.config.ts, so it is drawn once at build time. The face is read from
 * assets/og (TrueType: next/og cannot read the site's WOFF2; SIL OFL 1.1).
 */
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { ImageResponse } from "next/og";
import { BRAND_NAME } from "@/components/foundation/brand/app-mark";
import { appConfig } from "@/lib/app.config";
import { markSvg, svgDataUri } from "@/lib/brand-svg";

export const dynamic = "force-static";

export async function GET() {
  const allo = await readFile(join(process.cwd(), "assets", "og", "Allo-Medium.ttf"));
  const [first, second] = appConfig.landing.headline.split("\n");
  return new ImageResponse(
    (
      <div style={{ width: "100%", height: "100%", display: "flex", flexDirection: "column", justifyContent: "space-between", padding: "80px 88px", background: "linear-gradient(#FFFFFF 45%, #EEF2FE)", color: "#1B1B1B", fontFamily: "Allo", letterSpacing: "-0.02em" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 18, fontSize: 34 }}>
          {/* eslint-disable-next-line @next/next/no-img-element -- next/og draws plain elements */}
          <img src={svgDataUri(markSvg())} width={56} height={56} alt="" style={{ borderRadius: 14 }} />
          <span>{BRAND_NAME}</span>
        </div>
        <div style={{ display: "flex", flexDirection: "column", fontSize: 98, lineHeight: 1.06, letterSpacing: "-0.04em" }}>
          <span>{first}</span>
          <span style={{ color: "#3460F0" }}>{second}</span>
          <span style={{ marginTop: 28, color: "#505050", fontSize: 32, letterSpacing: "-0.01em" }}>{appConfig.tagline}</span>
        </div>
      </div>
    ),
    { width: 1200, height: 630, fonts: [{ name: "Allo", data: allo, weight: 500, style: "normal" }], headers: { "Cache-Control": "public, max-age=3600, stale-while-revalidate=86400" } },
  );
}
