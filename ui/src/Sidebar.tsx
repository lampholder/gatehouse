import { Button } from "@vector-im/compound-web";
import LockSolidIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock-solid";
import OverflowIcon from "@vector-im/compound-design-tokens/assets/web/icons/overflow-horizontal";
import LinkIcon from "@vector-im/compound-design-tokens/assets/web/icons/link";
import SettingsIcon from "@vector-im/compound-design-tokens/assets/web/icons/settings";
import PlusIcon from "@vector-im/compound-design-tokens/assets/web/icons/plus";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";
import { useEffect, useRef, useState, type ComponentType, type SVGAttributes } from "react";

import type { Profile, Status } from "./api";
import { access, sidebarLine } from "./profileText";
import { LiveCard, Switcher } from "./Switcher";

export type Page = { kind: "profile"; id: string } | { kind: "activity" } | { kind: "connection" } | { kind: "settings" };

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
  return (
    <nav className="gh-sidebar" aria-label="Gatehouse">
      <div className="gh-brand">
        <span className="gh-mark" aria-hidden="true">
          <LockSolidIcon width={18} height={18} />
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
            <Button kind="primary" size="md" disabled={!status || profiles.length === 0} onClick={() => setStarting(true)}>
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
        <StartDialog status={status} profiles={profiles} onClose={() => setStarting(false)} />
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
        {profiles.length === 0 && (
          <p className="gh-live-sub">No profiles yet. Press + to choose what Claude can see.</p>
        )}
        {profiles.map((p) => (
          <button
            key={p.id}
            type="button"
            className="gh-navlink gh-profile-link"
            aria-current={page.kind === "profile" && page.id === p.id ? "page" : undefined}
            onClick={() => onNavigate({ kind: "profile", id: p.id })}
          >
            <span
              className={p.id === liveId ? "gh-profile-dot gh-profile-dot--live" : "gh-profile-dot"}
              aria-hidden="true"
            />
            <span className="gh-profile-text">
              <span className="gh-profile-name">{p.name}</span>
              <span className="gh-profile-sub">
                {p.id === liveId ? `Live · ${access(p.allow_edits)}` : sidebarLine(p)}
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
