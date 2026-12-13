// The live card (rework handoff 2.1.1, a contract: same elements, order
// and tokens as the design). One component for the sidebar and the menu
// bar popup (2.6). The whole card opens the live profile; the blocked link
// and the buttons sit above that.
import ChevronRightIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-right";
import ErrorIcon from "@vector-im/compound-design-tokens/assets/web/icons/error";

import { endSession, extendSession, type Profile, type Status } from "./api";
import { progress, timeLeft, useNow } from "./session";

export function LiveCard({
  status,
  profiles,
  onError,
  onOpen,
  onBlocked,
  onEnded,
}: {
  status: Status;
  profiles: Profile[];
  onError: (e: string | null) => void;
  /** Opens the live profile. */
  onOpen: (id: string) => void;
  /** Opens Activity on this session's blocked calls. */
  onBlocked: (id: string, since: number) => void;
  /** After End session (the popup closes). */
  onEnded?: () => void;
}) {
  const now = useNow();
  const s = status.session;
  if (!s) return null;
  const name = profiles.find((p) => p.id === s.profile_id)?.name ?? "A profile";
  const connected = status.claude_connections > 0;
  const run = (f: () => Promise<void>, then?: () => void) => {
    onError(null);
    f().then(then, (e) => onError(String(e)));
  };
  return (
    <section className="gh-lc" aria-label="Live session">
      <div className="gh-lc-row1">
        <span className="gh-lc-status">
          <span className="gh-lc-dot" aria-hidden="true" />
          Live
        </span>
        <span className="gh-lc-left">{timeLeft(s, now)}</span>
      </div>
      <a
        href="#"
        className="gh-lc-name"
        onClick={(e) => {
          e.preventDefault();
          onOpen(s.profile_id);
        }}
      >
        <span className="gh-lc-name-text" title={name}>
          {name}
        </span>
        <ChevronRightIcon className="gh-lc-chevron" aria-hidden="true" />
      </a>
      <div
        className="gh-lc-bar"
        role="progressbar"
        aria-label="Session time used"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(progress(s, now) * 100)}
        aria-valuetext={timeLeft(s, now)}
      >
        <div style={{ width: `${progress(s, now) * 100}%` }} />
      </div>
      {connected ? (
        <div className="gh-lc-activity">
          <span>
            {s.items_read} {s.items_read === 1 ? "item" : "items"} read
          </span>
          <span aria-hidden="true">·</span>
          {s.blocked > 0 ? (
            <a
              href="#"
              className="gh-lc-blocked"
              onClick={(e) => {
                e.preventDefault();
                onBlocked(s.profile_id, s.started_at_ms);
              }}
            >
              {s.blocked} blocked
            </a>
          ) : (
            <span>0 blocked</span>
          )}
        </div>
      ) : (
        <div className="gh-lc-activity gh-lc-activity--off" role="status">
          <ErrorIcon width={16} height={16} aria-hidden="true" />
          Claude isn't connected
        </div>
      )}
      <div className="gh-lc-actions">
        <button type="button" className="gh-lc-button" onClick={() => run(extendSession)}>
          Add 30 min
        </button>
        <button
          type="button"
          className="gh-lc-button gh-lc-button--end"
          onClick={() => run(endSession, onEnded)}
        >
          End session
        </button>
      </div>
    </section>
  );
}

/** The menu bar popup with nothing live (rework handoff 2.6). */
export function NoSessionCard({ onOpen }: { onOpen: () => void }) {
  return (
    <section className="gh-lc gh-lc--idle" aria-label="No session">
      <span className="gh-lc-status gh-lc-status--idle">
        <span className="gh-lc-dot gh-lc-dot--idle" aria-hidden="true" />
        No session
      </span>
      <p className="gh-lc-idle-text">Claude can't reach anything through Gatehouse.</p>
      <a
        href="#"
        className="gh-lc-name"
        onClick={(e) => {
          e.preventDefault();
          onOpen();
        }}
      >
        <span className="gh-lc-name-text">Open Gatehouse to start a profile</span>
        <ChevronRightIcon className="gh-lc-chevron" aria-hidden="true" />
      </a>
    </section>
  );
}
