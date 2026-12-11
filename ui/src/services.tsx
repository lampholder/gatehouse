// The services a profile can include (Jira handoff 2.1). Each one has a tab
// in the profile editor, with a count from its part of the profile. Services
// are compiled in: adding one means adding it here and in the core.
import type { ReactNode } from "react";

import type { Profile, ServiceId } from "./api";

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

export interface ServiceDef {
  id: ServiceId;
  name: string;
  icon: ReactNode;
  /** "5 rules": what the profile has in this service. */
  count: (services: Profile["services"]) => string;
}

const driveIcon = (
  <svg
    width="18"
    height="18"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.8"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <rect x="3" y="13" width="18" height="7" rx="2" />
    <path d="M5 13 7.5 5h9l2.5 8" />
    <path d="M7 16.5h.01M10.5 16.5h.01" />
  </svg>
);

const jiraIcon = (
  <svg
    width="18"
    height="18"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.8"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <rect x="4" y="4" width="16" height="16" rx="3" />
    <path d="m8.5 12 2.5 2.5 4.5-5" />
  </svg>
);

export const SERVICES: ServiceDef[] = [
  {
    id: "drive",
    name: "Google Drive",
    icon: driveIcon,
    count: (s) => plural(s.drive.rules.length, "rule"),
  },
  {
    id: "jira",
    name: "Jira",
    icon: jiraIcon,
    count: (s) => plural(s.jira?.projects.length ?? 0, "project"),
  },
];
