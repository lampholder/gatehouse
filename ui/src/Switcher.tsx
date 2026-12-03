// The session switcher (spec 9.5): the tray popover's body, and the dialog
// behind the sidebar's "Start session".
import { useEffect, useState } from "react";
import { Button } from "@vector-im/compound-web";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";
import ErrorIcon from "@vector-im/compound-design-tokens/assets/web/icons/error";

import { endSession, extendSession, startSession, type Profile, type SessionLength, type Status } from "./api";
import { LENGTHS, sidebarLine } from "./profileText";
import { LENGTH_PHRASE, pastSix, remaining, timeLeft, useNow } from "./session";

/** The lengths a profile may run for, and whether each can start now. */
function lengthChoices(p: Profile | undefined, now: number) {
  return LENGTHS.map((l) => ({
    ...l,
    disabled: (p?.unrestricted && (l.value === "4h" || l.value === "until_18")) || (l.value === "until_18" && pastSix(now)),
  }));
}

/** The live card: profile, time left, progress, Add 30 min, End now. */
export function LiveCard({
  status,
  profiles,
  onError,
}: {
  status: Status;
  profiles: Profile[];
  onError: (e: string | null) => void;
}) {
  const now = useNow();
  const s = status.session;
  if (!s) return null;
  const name = profiles.find((p) => p.id === s.profile_id)?.name ?? "A deleted profile";
  const run = (f: () => Promise<void>) => {
    onError(null);
    f().catch((e) => onError(String(e)));
  };
  return (
    <section className={s.unrestricted ? "gh-live gh-live--on gh-live--critical" : "gh-live gh-live--on"} aria-label="Live session">
      <div className="gh-live-top">
        <span className="gh-live-kicker">Live now</span>
        <span className="gh-live-left">{timeLeft(s, now)}</span>
      </div>
      <div className="gh-live-title">{name}</div>
      <div
        className="gh-progress"
        role="progressbar"
        aria-label="Time left"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(remaining(s, now) * 100)}
      >
        <span style={{ width: `${remaining(s, now) * 100}%` }} />
      </div>
      <div className="gh-live-actions">
        <Button
          kind="secondary"
          size="md"
          disabled={!s.can_extend}
          title={s.can_extend ? undefined : "This session can't run any longer"}
          onClick={() => run(extendSession)}
        >
          Add 30 min
        </Button>
        <button type="button" className="gh-link gh-link--critical" onClick={() => run(endSession)}>
          End now
        </button>
      </div>
    </section>
  );
}

export function Switcher({
  status,
  profiles,
  onStarted,
}: {
  status: Status;
  profiles: Profile[];
  /** Called once a session has started (to close a dialog or the tray). */
  onStarted?: () => void;
}) {
  const now = useNow();
  const live = status.session;
  const choices = profiles.filter((p) => p.id !== live?.profile_id);
  const [picked, setPicked] = useState<string | null>(null);
  const [length, setLength] = useState<SessionLength | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Keep the selection on a profile that's still offered.
  const profile = choices.find((p) => p.id === picked) ?? choices[0];
  useEffect(() => {
    if (profile && profile.id !== picked) {
      setPicked(profile.id);
      setLength(null);
    }
  }, [profile, picked]);

  const lengths = lengthChoices(profile, now);
  const usable = (l: SessionLength | null) => lengths.find((x) => x.value === l && !x.disabled)?.value;
  // The chosen length, else the profile's default, else the first allowed.
  const chosen = usable(length) ?? usable(profile?.default_length ?? null) ?? lengths.find((x) => !x.disabled)?.value;
  const liveName = live && (profiles.find((p) => p.id === live.profile_id)?.name ?? "the last profile");

  const start = async () => {
    if (!profile || !chosen) return;
    setBusy(true);
    setError(null);
    try {
      await startSession(profile.id, chosen);
      onStarted?.();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="gh-switcher">
      <LiveCard status={status} profiles={profiles} onError={setError} />
      {error && (
        <p className="gh-note gh-note--critical gh-small" role="alert">
          <ErrorIcon width={20} height={20} className="gh-note-icon" />
          <span>{error}</span>
        </p>
      )}

      {choices.length === 0 ? (
        <p className="gh-secondary gh-small">There are no other profiles to switch to.</p>
      ) : (
        <>
          <div role="radiogroup" aria-labelledby="sw-to" className="gh-switch-list">
            <h2 id="sw-to" className="gh-switch-label">
              {live ? "Switch to" : "Start"}
            </h2>
            {choices.map((p) => (
              <button
                key={p.id}
                type="button"
                role="radio"
                aria-checked={p.id === profile?.id}
                className="gh-switch-option"
                onClick={() => {
                  setPicked(p.id);
                  setLength(null);
                }}
              >
                <span className="gh-radio" aria-hidden="true" />
                <span className="gh-profile-text">
                  <span className="gh-profile-name">{p.name}</span>
                  <span className={p.unrestricted ? "gh-profile-sub gh-profile-sub--critical" : "gh-profile-sub"}>
                    {sidebarLine(p)}
                  </span>
                </span>
              </button>
            ))}
          </div>

          <div>
            <h2 id="sw-for" className="gh-switch-label">
              For
            </h2>
            <div role="group" aria-labelledby="sw-for" className="gh-pills">
              {lengths.map((l) => (
                <button
                  key={l.value}
                  type="button"
                  className="gh-pill"
                  aria-pressed={chosen === l.value}
                  disabled={l.disabled}
                  title={
                    l.disabled
                      ? l.value === "until_18" && pastSix(now)
                        ? "It's already past 18:00"
                        : "Everything-you-can-open sessions are at most an hour"
                      : undefined
                  }
                  onClick={() => setLength(l.value)}
                >
                  {l.label}
                </button>
              ))}
            </div>
          </div>

          {live && (
            <p className="gh-note gh-note--info gh-small">
              <InfoIcon width={20} height={20} className="gh-note-icon" />
              <span>
                Open chats may still hold file names and text from {liveName}. Start a new chat after switching.
              </span>
            </p>
          )}
          {profile?.unrestricted && (
            <p className="gh-note gh-note--critical gh-small">
              <ErrorIcon width={20} height={20} className="gh-note-icon" />
              <span>Claude will be able to read anything you can open in Drive. Capped at 1 hour.</span>
            </p>
          )}
          <Button
            kind="primary"
            size="lg"
            destructive={profile?.unrestricted}
            disabled={busy || !chosen}
            onClick={start}
          >
            {`${live ? "Switch" : "Start"} for ${chosen ? LENGTH_PHRASE[chosen] : "…"}`}
          </Button>
        </>
      )}
    </div>
  );
}
