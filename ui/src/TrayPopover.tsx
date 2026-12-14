// The menu bar popup (rework handoff 2.6): only the live card, or a quiet
// "No session" card. Starting happens only on a profile's page, next to
// its rating. A change waiting for Allow comes first, on its own: without
// it nothing Claude asked to change could go ahead.
import { useEffect, useRef, useState } from "react";

import {
  closeTray,
  sizeTray,
  getStatus,
  listProfiles,
  onProfilesChanged,
  onStatus,
  openMain,
  quitApp,
  type Profile,
  type Status,
} from "./api";
import { ChangeCard } from "./ChangeCard";
import { LiveCard, NoSessionCard } from "./LiveCard";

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
    // Each time the popup opens, nothing in it has focus until you Tab:
    // focus left on a button from last time shouldn't greet you.
    const fresh = () => (document.activeElement as HTMLElement | null)?.blur();
    window.addEventListener("focus", fresh);
    return () => {
      window.removeEventListener("keydown", esc);
      window.removeEventListener("focus", fresh);
      unlisten.forEach((u) => u.then((f) => f()));
    };
  }, []);

  const waiting = (status?.approvals ?? []).filter((c) => c.answer === null);
  const asking = waiting.length > 0;

  // The window fits what it shows; a waiting change gets the full height.
  const body = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (asking) {
      void sizeTray(10_000, true);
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

  const open = (page: string) => void openMain(page);
  return (
    <div className="gh-tray" ref={body}>
      {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
      {status?.session ? (
        <LiveCard
          status={status}
          profiles={profiles}
          onError={setError}
          onOpen={(id) => open(`profile:${id}`)}
          onBlocked={(id, since) => open(`blocked:${id}:${since}`)}
          onEnded={() => void closeTray()}
        />
      ) : (
        status && <NoSessionCard onOpen={() => open("connection")} />
      )}
      {/* The menu bar icon has no menu of its own: Open and Quit live here. */}
      <footer className="gh-tray-foot">
        <button type="button" className="gh-tray-link" onClick={() => open("")}>
          Open Gatehouse
        </button>
        <button type="button" className="gh-tray-link" onClick={() => void quitApp()}>
          Quit Gatehouse
        </button>
      </footer>
    </div>
  );
}
