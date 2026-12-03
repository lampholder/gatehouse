import { Button } from "@vector-im/compound-web";
import LockSolidIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock-solid";
import OverflowIcon from "@vector-im/compound-design-tokens/assets/web/icons/overflow-horizontal";
import LinkIcon from "@vector-im/compound-design-tokens/assets/web/icons/link";
import SettingsIcon from "@vector-im/compound-design-tokens/assets/web/icons/settings";
import PlusIcon from "@vector-im/compound-design-tokens/assets/web/icons/plus";
import type { ComponentType, SVGAttributes } from "react";

import type { Profile } from "./api";
import { sidebarLine } from "./profileText";

export type Page = { kind: "profile"; id: string } | { kind: "activity" } | { kind: "connection" } | { kind: "settings" };

const NAV: { kind: "activity" | "connection" | "settings"; label: string; Icon: ComponentType<SVGAttributes<SVGElement>> }[] = [
  { kind: "activity", label: "Activity", Icon: OverflowIcon },
  { kind: "connection", label: "Connection", Icon: LinkIcon },
  { kind: "settings", label: "Settings", Icon: SettingsIcon },
];

export function Sidebar({
  page,
  profiles,
  canCreate,
  onNavigate,
  onCreate,
}: {
  page: Page;
  profiles: Profile[];
  canCreate: boolean;
  onNavigate: (p: Page) => void;
  onCreate: () => void;
}) {
  return (
    <nav className="gh-sidebar" aria-label="Gatehouse">
      <div className="gh-brand">
        <span className="gh-mark" aria-hidden="true">
          <LockSolidIcon width={18} height={18} />
        </span>
        <span className="gh-brand-name">Gatehouse</span>
      </div>

      <section className="gh-live gh-live--none" aria-label="Live session">
        <div className="gh-live-title">Nothing live</div>
        <p className="gh-live-sub">Claude can't see anything in your Drive.</p>
        <div>
          <Button kind="primary" size="md" disabled>
            Start session
          </Button>
        </div>
      </section>

      <div className="gh-profiles">
        <div className="gh-profiles-head">
          <h2 className="gh-profiles-title">Profiles</h2>
          <button
            type="button"
            className="gh-icon-button gh-icon-button--round"
            aria-label="New profile"
            disabled={!canCreate}
            onClick={onCreate}
          >
            <PlusIcon width={20} height={20} />
          </button>
        </div>
        {profiles.map((p) => (
          <button
            key={p.id}
            type="button"
            className="gh-navlink gh-profile-link"
            aria-current={page.kind === "profile" && page.id === p.id ? "page" : undefined}
            onClick={() => onNavigate({ kind: "profile", id: p.id })}
          >
            {/* Filled green when live (M3). */}
            <span className="gh-profile-dot" aria-hidden="true" />
            <span className="gh-profile-text">
              <span className="gh-profile-name">{p.name}</span>
              <span className={p.unrestricted ? "gh-profile-sub gh-profile-sub--critical" : "gh-profile-sub"}>
                {sidebarLine(p)}
              </span>
            </span>
          </button>
        ))}
      </div>

      <div className="gh-nav">
        {NAV.map(({ kind, label, Icon }) => (
          <button
            key={kind}
            type="button"
            className="gh-navlink"
            aria-current={page.kind === kind ? "page" : undefined}
            onClick={() => onNavigate({ kind })}
          >
            <Icon width={20} height={20} className="gh-navicon" />
            {label}
          </button>
        ))}
      </div>
    </nav>
  );
}
