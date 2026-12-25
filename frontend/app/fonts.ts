/**
 * Allo (SIL OFL 1.1, assets/fonts/allo/OFL.txt), the face of Silicon Accounts, cut to what this site uses: weights 400
 * to 600, optical sizes 14 to 32 and Accounts' roundness (ROND 20) baked in. allo-core is basic Latin and
 * punctuation (50 KB, preloaded); allo-ext is the rest of Latin, fetched only when a page shows such a letter.
 * Cut with fontTools from allo-font's AlloVariable.woff2; a new cut gets a new hashed address from next/font.
 */
import localFont from "next/font/local";

const allo = localFont({ src: "../assets/fonts/allo/allo-core.woff2", weight: "400 600", variable: "--font-allo", display: "swap" });

const alloExt = localFont({
  src: "../assets/fonts/allo/allo-ext.woff2",
  weight: "400 600",
  variable: "--font-allo-ext",
  display: "swap",
  preload: false,
  adjustFontFallback: false,
  declarations: [{ prop: "unicode-range", value: "U+00A1-00A8,U+00AA-00B6,U+00B8-00D6,U+00D8-024F,U+0300-0303,U+0309,U+0323,U+1E00-1EFF,U+2030,U+2039-203A,U+20AC,U+2122,U+2191,U+2193,U+2212" }],
});

export const fontVariables = `${allo.variable} ${alloExt.variable}`;
