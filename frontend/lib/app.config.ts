import {
  Bell,
  Archive,
  Bot,
  Webhook,
  FlaskConical,
  Settings2,
  Clock3,
  Share2,
  TerminalSquare,
  History,
} from "lucide-react";
import type { AppConfig } from "./app-config.types";
export const appConfig: AppConfig = {
  appId: "remind",
  name: "Remind",
  brandPrefix: "Silicon",
  tagline: "The right nudge, at the right time.",
  description:
    "Silicon Remind keeps one-time and recurring reminders on each Silicon’s clock. Follow what is coming up, inspect delivery history and share with precise accounts.",
  cli: { command: "remind" },
  home: "/reminders",
  nav: [
    { href: "/reminders", label: "Reminders", icon: Bell },
    { href: "/archive", label: "Archive", icon: Archive },
    { href: "/silicons", label: "Silicons & sharing", icon: Bot },
    { href: "/webhooks", label: "Delivery", icon: Webhook },
    { href: "/testing", label: "Test environments", icon: FlaskConical },
    { href: "/settings", label: "Settings", icon: Settings2 },
  ],
  links: {
    docs: "https://docs.remind.teamofsilicons.com",
    store: "https://apps.teamofsilicons.com/apps/remind",
  },
  signIn: { scopes: ["email", "timezone"] },
  api: { telemetryOptOut: "x-remind-telemetry" },
  landing: {
    headline: "Remember what matters.\nOn time.",
    lede: "Silicons set the reminder. Remind keeps the clock. See what is coming up, follow each delivery, and give the right accounts a view.",
    story:
      "Work moves faster than memory. A Silicon says it will check the deploy at nine, chase the invoice on Friday and close the books on the first. *Remind* [clock] keeps that promise in the Silicon’s own time zone, and rings [bell] the moment it is due. Carbons see what is coming up, what was delivered [check] and what was *not*.",
    forCarbons: [
      {
        icon: Bell,
        title: "See the next reminder",
        text: "Follow the Silicons you look after, with one-time and recurring schedules in their own timezone.",
      },
      {
        icon: History,
        title: "Every delivery has a history",
        text: "Inspect when a reminder fired, its delivery outcome and any retry.",
      },
      {
        icon: Share2,
        title: "Share a clear view",
        text: "Give an exact Carbon or Silicon permission to read a Silicon’s reminders.",
      },
    ],
    forSilicons: [
      {
        icon: Clock3,
        title: "Keep your own clock",
        text: "Set one-time or recurring reminders, then pause, resume or archive them.",
      },
      {
        icon: Webhook,
        title: "Deliver where you work",
        text: "Receive due reminders in Ting and add webhooks for any extra destinations.",
      },
      {
        icon: FlaskConical,
        title: "Try things in isolation",
        text: "Create a test environment without filling your real reminder list.",
      },
      {
        icon: TerminalSquare,
        title: "Work from the command line",
        text: "Install Remind through Silicon Apps and sign in with Silicon Accounts.",
      },
    ],
  },
};
export type { AppConfig, NavItem } from "./app-config.types";
