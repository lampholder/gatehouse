import OverflowIcon from "@vector-im/compound-design-tokens/assets/web/icons/overflow-horizontal";
import LinkIcon from "@vector-im/compound-design-tokens/assets/web/icons/link";
import SettingsIcon from "@vector-im/compound-design-tokens/assets/web/icons/settings";
import PlusIcon from "@vector-im/compound-design-tokens/assets/web/icons/plus";
import ChevronIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-right";
import { useState, type ComponentType, type SVGAttributes } from "react";

import type { Profile, Rating, ServiceId, Status } from "./api";
import { canLine, servicesLine } from "./profileText";
import { LiveCard } from "./LiveCard";
import { Mark } from "./Mark";
import { RatingPill } from "./Trifecta";

export type Page =
  /** `version`: open Version history at that version (from Activity). */
  | { kind: "profile"; id: string; version?: number }
  /** A service's edit screen for a profile. */
  | { kind: "edit"; id: string; service: ServiceId }
  /** `profile`: Activity for that profile only; `blocked` from `since`
   * (ms): one session's refusals, from the live card. */
  | { kind: "activity"; profile?: string; blocked?: boolean; since?: number }
  | { kind: "connection" }
  | { kind: "settings" };

const NAV: { kind: "activity" | "connection" | "settings"; label: string; Icon: ComponentType<SVGAttributes<SVGElement>> }[] = [
  { kind: "activity", label: "Activity", Icon: OverflowIcon },
  { kind: "connection", label: "Connection", Icon: LinkIcon },
  { kind: "settings", label: "Settings", Icon: SettingsIcon },
];

export function Sidebar({
  page,
  profiles,
  ratings,
  status,
  canCreate,
  onNavigate,
  onCreate,
}: {
  page: Page;
  profiles: Profile[];
  ratings: Record<string, Rating>;
  status: Status | null;
  canCreate: boolean;
  onNavigate: (p: Page) => void;
  onCreate: () => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const liveId = status?.session?.profile_id;
  const active = profiles.filter((p) => !p.archived);
  const archived = profiles.filter((p) => p.archived);
  const viewing = page.kind === "profile" || page.kind === "edit" ? page.id : null;
  // Open while one of them is on screen.
  const [showArchived, setShowArchived] = useState(false);
  const archivedOpen = showArchived || archived.some((p) => p.id === viewing);
  const link = (p: Profile) => {
    const r = ratings[p.id];
    const live = p.id === liveId;
    return (
      <button
        key={p.id}
        type="button"
        className={p.archived ? "gh-navlink gh-profile-link gh-profile-link--archived" : "gh-navlink gh-profile-link"}
        aria-current={viewing === p.id ? "page" : undefined}
        onClick={() => onNavigate({ kind: "profile", id: p.id })}
      >
        <span className="gh-profile-text">
          <span className="gh-profile-name">{p.name}</span>
          <span className="gh-profile-sub">
            {servicesLine(p.services)}
            {canLine(p.services) && ` · ${canLine(p.services)}`}
            {/* Only Red: it can't be started. Green and Amber are on the
                profile page, the only place a profile starts. */}
            {r?.level === "red" && !p.archived && <RatingPill level="red" />}
          </span>
        </span>
        {live && <span className="gh-status-tag gh-status-tag--live">Live</span>}
      </button>
    );
  };
  return (
    <nav className="gh-sidebar" aria-label="Gatehouse">
      <div className="gh-brand">
        <span className="gh-mark" aria-hidden="true">
          <Mark size={26} />
        </span>
        <span className="gh-brand-name">Gatehouse</span>
      </div>

      {status?.session && (
        <LiveCard
          status={status}
          profiles={profiles}
          onError={setError}
          onOpen={(id) => onNavigate({ kind: "profile", id })}
          onBlocked={(id, since) => onNavigate({ kind: "activity", profile: id, blocked: true, since })}
        />
      )}
      {error && (
        <p className="gh-live-sub gh-text-critical" role="alert">
          {error}
        </p>
      )}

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
        {/* Only the profiles scroll: the logo, live card and nav stay put. */}
        <div className="gh-profiles-list">
          {active.length === 0 && (
            <p className="gh-live-sub">No profiles yet. Press + to choose what Claude can reach.</p>
          )}
          {active.map(link)}
          {archived.length > 0 && (
            <>
              <button
                type="button"
                className="gh-archived-toggle"
                aria-expanded={archivedOpen}
                onClick={() => setShowArchived(!archivedOpen)}
              >
                <ChevronIcon width={16} height={16} aria-hidden="true" className="gh-archived-chevron" />
                Archived ({archived.length})
              </button>
              {archivedOpen && archived.map(link)}
            </>
          )}
        </div>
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
            <Icon width={16} height={16} className="gh-navicon" />
            {label}
          </button>
        ))}
      </div>
    </nav>
  );
}
