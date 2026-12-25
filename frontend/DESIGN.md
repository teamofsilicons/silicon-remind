# The design

Remind looks and behaves like Silicon Accounts (accounts.teamofsilicons.com): its public pages like the Accounts landing
page, its workspace like the signed-in account pages. The shared part is `@teamofsilicons/silicon-ui`; this app adds the
Accounts tokens and face on top. When Accounts changes its look, follow it here.

## Where things are

| File | What it holds |
| --- | --- |
| `@teamofsilicons/silicon-ui` | every control, the app shell, dialogs, the drawer, toasts; never restyled here |
| `styles/tokens.css` | Accounts' values: the face, page widths, radii, button edges |
| `styles/base.css` | resets, links, the skip link, page transitions |
| `app/fonts.ts`, `assets/fonts/allo` | Allo (SIL OFL), cut to Latin; only the core file is preloaded |
| `components/foundation/layout` | `Page`, `Lead`, `Section`, `Rows`, `Row`, `Tile`, `Box`, `Facts`, `LoadingRows` |
| `components/foundation/shell` | the workspace frame: Silicon UI's `AppShell` with this app's sections |
| `components/site`, `components/landing` | the public header, footer and landing page |

## Rules

1. **Tokens only.** `--foreground` #1B1B1B on `--background` #FCFCFC and white surfaces; blue (`--accent` #3460F0) for
   links, the current thing and the second line of a headline. Primary buttons are ink, one per surface.
2. **Light only.** `<html data-theme="light">`; there is no switch.
3. **Type.** Allo everywhere, weights 400 to 600. Titles tighten (`--display-tracking`); code uses `.mono`. One `h1` per
   page, `h2` per section.
4. **Rows, not cards.** A page is a title bar, one lead sentence and sections of rows in one bordered group. Never a box
   in a box.
5. **Depth.** Things that rest have a hairline; only floating layers and the product pictures on the landing page cast
   `--shadow-floating`.
6. **Times are the reader's.** Rows group by the reader's day: the browser leaves its time zone in a cookie, so
   the server draws them from the second visit on (`useReaderZone`). Schedules read as sentences (`describe` in `lib/schedule.ts`), cron stays behind
   "Custom".
7. **Destructive actions are held** (`HoldToConfirm`), and rarely used ones live one step away (a dialog or the drawer).
8. **Motion** comes from Silicon UI and CSS. The landing page has no motion script: its reveal is a scroll timeline, and
   browsers without one, or with reduced motion, show the finished text.
9. **Accessible to everyone.** WCAG 2.2 AA, checked by `pnpm test:e2e` on desktop and phone: names match what is shown,
   focus is visible, nothing is told by colour alone, nothing scrolls sideways at 390 px.

## Fast by default

- Workspace pages read their data on the server (`lib/server/prefetch.ts`) and hydrate the browser's cache, so rows are
  in the first response. A read that takes over three seconds is left to the browser.
- Public pages stay server-rendered; their one script island is `components/site/enhancer.tsx`. Do not import a Silicon
  UI component that brings the motion library into them (`ButtonLink` is safe).
- Import icons by name from `lucide-react`, and components by path (`@teamofsilicons/silicon-ui/button`).

## Words

Carbons and Silicons; a Silicon's custodian is a Carbon. Sentence case. Buttons say what happens ("Add viewer"). Errors
say what happened, why, and what to do, in the service's own words where it gave some.

## Before you ship a screen

An empty, a loading and an error state; keyboard all the way; 1440 and 390 px wide; reduced motion.
