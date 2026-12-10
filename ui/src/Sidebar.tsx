import { Button } from "@vector-im/compound-web";
import OverflowIcon from "@vector-im/compound-design-tokens/assets/web/icons/overflow-horizontal";
import LinkIcon from "@vector-im/compound-design-tokens/assets/web/icons/link";
import SettingsIcon from "@vector-im/compound-design-tokens/assets/web/icons/settings";
import PlusIcon from "@vector-im/compound-design-tokens/assets/web/icons/plus";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";
import ChevronIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-right";
import { useEffect, useRef, useState, type ComponentType, type SVGAttributes } from "react";

import type { Profile, Status } from "./api";
import { access, sidebarLine } from "./profileText";
import { LiveCard, Switcher } from "./Switcher";
import { Mark } from "./Mark";

export type Page =
  /** `version`: open History at that version (from Activity). */
  | { kind: "profile"; id: string; version?: number }
  /** `profile`: Activity for that profile only. */
  | { kind: "activity"; profile?: string }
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
  status,
  canCreate,
  onNavigate,
  onCreate,
}: {
  page: Page;
  profiles: Profile[];
  status: Status | null;
  canCreate: boolean;
  onNavigate: (p: Page) => void;
  onCreate: () => void;
}) {
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const liveId = status?.session?.profile_id;
  const active = profiles.filter((p) => !p.archived);
  const archived = profiles.filter((p) => p.archived);
  const viewing = page.kind === "profile" ? page.id : null;
  // Open while one of them is on screen.
  const [showArchived, setShowArchived] = useState(false);
  const archivedOpen = showArchived || archived.some((p) => p.id === viewing);
  const link = (p: Profile, sub: string) => (
    <button
      key={p.id}
      type="button"
      className="gh-navlink gh-profile-link"
      aria-current={viewing === p.id ? "page" : undefined}
      onClick={() => onNavigate({ kind: "profile", id: p.id })}
    >
      <span className={p.id === liveId ? "gh-profile-dot gh-profile-dot--live" : "gh-profile-dot"} aria-hidden="true" />
      <span className="gh-profile-text">
        <span className="gh-profile-name">{p.name}</span>
        <span className="gh-profile-sub">{sub}</span>
      </span>
    </button>
  );
  return (
    <nav className="gh-sidebar" aria-label="Gatehouse">
      <div className="gh-brand">
        <span className="gh-mark" aria-hidden="true">
          <Mark size={20} />
        </span>
        <span className="gh-brand-name">Gatehouse</span>
      </div>

      {status?.session ? (
        <LiveCard status={status} profiles={profiles} onError={setError} />
      ) : (
        <section className="gh-live gh-live--none" aria-label="Live session">
          <div className="gh-live-title">Nothing live</div>
          <p className="gh-live-sub">Claude can't see anything in your Drive.</p>
          <div>
            <Button kind="primary" size="md" disabled={!status || active.length === 0} onClick={() => setStarting(true)}>
              Start session
            </Button>
          </div>
        </section>
      )}
      {error && (
        <p className="gh-live-sub gh-text-critical" role="alert">
          {error}
        </p>
      )}
      {starting && status && (
        <StartDialog status={status} profiles={active} onClose={() => setStarting(false)} />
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
        {active.length === 0 && (
          <p className="gh-live-sub">No profiles yet. Press + to choose what Claude can see.</p>
        )}
        {active.map((p) => link(p, p.id === liveId ? `Live · ${access(p.services.drive.access.edits)}` : sidebarLine(p)))}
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
            {archivedOpen && archived.map((p) => link(p, `Archived · version ${p.version}`))}
          </>
        )}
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

/** "Start session" from the sidebar: the switcher in a dialog. */
function StartDialog({ status, profiles, onClose }: { status: Status; profiles: Profile[]; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    d?.showModal();
    return () => d?.close();
  }, []);
  return (
    <dialog ref={ref} className="gh-dialog" aria-labelledby="start-h" onClose={onClose}>
      <div className="gh-dialog-head">
        <h2 id="start-h" className="gh-h2">
          Start a session
        </h2>
        <button type="button" className="gh-icon-button" aria-label="Close" onClick={onClose}>
          <CloseIcon width={20} height={20} />
        </button>
      </div>
      <Switcher status={status} profiles={profiles} onStarted={onClose} />
    </dialog>
  );
}
