// The live card (rework handoff 2.1): in the sidebar and the tray, while a
// session is live. Starting happens only on a profile's page.
import { Button } from "@vector-im/compound-web";

import { endSession, extendSession, type Profile, type Status } from "./api";
import { progress, timeLeft, useNow } from "./session";

/** The live card: time left, profile, progress, Add 30 min and End session. */
export function LiveCard({
  status,
  profiles,
  onError,
  onOpen,
}: {
  status: Status;
  profiles: Profile[];
  onError: (e: string | null) => void;
  /** Opens the live profile's page, from its name. */
  onOpen?: (id: string) => void;
}) {
  const now = useNow();
  const s = status.session;
  if (!s) return null;
  const name = profiles.find((p) => p.id === s.profile_id)?.name ?? "A profile";
  const run = (f: () => Promise<void>) => {
    onError(null);
    f().catch((e) => onError(String(e)));
  };
  return (
    <section className="gh-live gh-live--on" aria-label="Live session">
      <div className="gh-live-top">
        <span className="gh-live-kicker">
          <span className="gh-profile-dot gh-profile-dot--live" aria-hidden="true" /> Live for Claude
        </span>
        <span className="gh-live-left">{timeLeft(s, now)}</span>
      </div>
      {onOpen ? (
        <button type="button" className="gh-live-title gh-live-title--link" onClick={() => onOpen(s.profile_id)}>
          {name}
        </button>
      ) : (
        <div className="gh-live-title">{name}</div>
      )}
      <div
        className="gh-progress"
        role="progressbar"
        aria-label="Session used"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(progress(s, now) * 100)}
        aria-valuetext={timeLeft(s, now)}
      >
        <span style={{ width: `${progress(s, now) * 100}%` }} />
      </div>
      <div className="gh-live-actions">
        <Button kind="secondary" size="md" onClick={() => run(extendSession)}>
          Add 30 min
        </Button>
        <Button kind="secondary" size="md" destructive onClick={() => run(endSession)}>
          End session
        </Button>
      </div>
    </section>
  );
}
