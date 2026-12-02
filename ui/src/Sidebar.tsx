import { Button } from "@vector-im/compound-web";
import LockSolidIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock-solid";
import OverflowIcon from "@vector-im/compound-design-tokens/assets/web/icons/overflow-horizontal";
import LinkIcon from "@vector-im/compound-design-tokens/assets/web/icons/link";
import SettingsIcon from "@vector-im/compound-design-tokens/assets/web/icons/settings";
import DocumentIcon from "@vector-im/compound-design-tokens/assets/web/icons/document";
import type { ComponentType, SVGAttributes } from "react";

export type Page = "profiles" | "activity" | "connection" | "settings";

const NAV: { page: Page; label: string; Icon: ComponentType<SVGAttributes<SVGElement>> }[] = [
  { page: "profiles", label: "Profiles", Icon: DocumentIcon },
  { page: "activity", label: "Activity", Icon: OverflowIcon },
  { page: "connection", label: "Connection", Icon: LinkIcon },
  { page: "settings", label: "Settings", Icon: SettingsIcon },
];

export function Sidebar({ page, onNavigate }: { page: Page; onNavigate: (p: Page) => void }) {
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

      <div className="gh-nav">
        {NAV.map(({ page: p, label, Icon }) => (
          <button
            key={p}
            type="button"
            className="gh-navlink"
            aria-current={page === p ? "page" : undefined}
            onClick={() => onNavigate(p)}
          >
            <Icon width={20} height={20} className="gh-navicon" />
            {label}
          </button>
        ))}
      </div>
    </nav>
  );
}
