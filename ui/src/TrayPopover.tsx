// The tray window (spec 9.5): status, the live card (Add 30 min, End
// session), links. Starting happens only on a profile's page in the main
// window, with its rating in view (rework handoff 6.3). While Claude
// is waiting for a change to be allowed, it shows only that change.
import { useEffect, useRef, useState } from "react";

import { closeTray, sizeTray, getStatus, listProfiles, onProfilesChanged, onStatus, openMain, type Profile, type Status } from "./api";
import { ChangeCard, Changes } from "./ChangeCard";
import { LiveCard } from "./Switcher";
import { Mark } from "./Mark";

export function TrayPopover() {
  const [status, setStatus] = useState<Status | null>(null);
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const load = () =>
      listProfiles().then(
        (l) => {
          setProfiles(l.profiles);
          setError(l.error);
        },
        (e) => setError(String(e)),
      );
    const unlisten: Promise<() => void>[] = [onStatus(setStatus), onProfilesChanged(load)];
    getStatus().then(setStatus, (e) => setError(String(e)));
    void load();
    const esc = (e: KeyboardEvent) => e.key === "Escape" && void closeTray();
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("keydown", esc);
      unlisten.forEach((u) => u.then((f) => f()));
    };
  }, []);

  const connected = (status?.claude_connections ?? 0) > 0;
  const waiting = (status?.approvals ?? []).filter((c) => c.answer === null);
  const asking = waiting.length > 0;

  // The window fits what it shows; a waiting change gets the full height.
  const body = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (asking) {
      void sizeTray(10_000);
      return;
    }
    const el = body.current;
    if (!el) return;
    const fit = () => void sizeTray(el.getBoundingClientRect().height);
    const watch = new ResizeObserver(fit);
    watch.observe(el);
    fit();
    return () => watch.disconnect();
  }, [asking]);

  if (waiting.length > 0) {
    // Oldest first, one at a time: just the change and Allow or Decline.
    const [c, ...more] = waiting;
    return (
      <div className="gh-tray gh-tray--asking">
        <header className="gh-tray-head">
          <span className="gh-brand-name">Claude wants to make a change</span>
          {more.length > 0 && <span className="gh-secondary gh-small">{more.length} more waiting</span>}
        </header>
        <ChangeCard key={c.id} c={c} onAnswered={() => more.length === 0 && void closeTray()} />
      </div>
    );
  }

  return (
    <div className="gh-tray" ref={body}>
      <header className="gh-tray-head">
        <div className="gh-brand">
          <span className="gh-mark gh-mark--small" aria-hidden="true">
            <Mark size={18} />
          </span>
          <span className="gh-brand-name">Gatehouse</span>
        </div>
        <span className={connected ? "gh-claude gh-claude--on" : "gh-claude"}>
          <span className="gh-claude-dot" aria-hidden="true" />
          {connected ? "Claude connected" : "Claude not connected"}
        </span>
      </header>

      {status && <Changes changes={status.approvals} />}
      {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
      {status?.google.state !== "signed_in" && status && (
        <p className="gh-note gh-note--info gh-small">
          Sign in to Google in Gatehouse before Claude can read anything.
        </p>
      )}
      {status?.session ? (
        <LiveCard status={status} profiles={profiles} onError={setError} />
      ) : (
        status && (
          <section className="gh-live" aria-label="No session">
            <div className="gh-live-title">Nothing live</div>
            <p className="gh-secondary gh-small">Claude can't reach anything. Start a profile in Gatehouse.</p>
          </section>
        )
      )}

      <footer className="gh-tray-links">
        <button type="button" className="gh-link" onClick={() => void openMain("connection")}>
          Open Gatehouse
        </button>
        <button type="button" className="gh-link" onClick={() => void openMain("activity")}>
          Activity
        </button>
      </footer>
    </div>
  );
}
