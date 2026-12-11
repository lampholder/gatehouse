// A profile's saved versions (spec 9.2): newest first, what each changed,
// and Restore, which saves an old version as the next one. Old versions
// are never changed or deleted.
import { useEffect, useRef, useState } from "react";
import { Badge, Button } from "@vector-im/compound-web";

import { profileHistory, restoreProfile, type Profile } from "./api";
import { LENGTHS, access, changesFrom } from "./profileText";

function when(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime())
    ? ""
    : d.toLocaleString("en-GB", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}

export function ProfileHistory({
  profile,
  dirty,
  locked,
  show,
  onRestored,
}: {
  profile: Profile;
  /** Unsaved changes in the editor: restoring would lose them. */
  dirty: boolean;
  /** Can't restore: profiles.json is unreadable, or the profile is archived. */
  locked: boolean;
  /** Open at this version and scroll to it (from Activity). */
  show?: number;
  onRestored: (p: Profile) => void;
}) {
  const [open, setOpen] = useState(show !== undefined);
  const [versions, setVersions] = useState<Profile[] | null>(null);
  const [viewing, setViewing] = useState<number | null>(show ?? null);
  const card = useRef<HTMLElement>(null);

  useEffect(() => {
    if (show === undefined) return;
    setOpen(true);
    setViewing(show);
  }, [show]);
  // Once that version's row is drawn, bring it into view.
  useEffect(() => {
    if (show === undefined || !versions) return;
    card.current?.querySelector(`[data-version="${show}"]`)?.scrollIntoView({ block: "nearest" });
  }, [show, versions]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Reload when opened, and after every save while open.
  useEffect(() => {
    if (!open) return;
    profileHistory(profile.id).then(setVersions, (e) => setError(String(e)));
  }, [open, profile.id, profile.version]);

  const restore = async (version: number) => {
    setBusy(true);
    setError(null);
    try {
      const p = await restoreProfile(profile.id, version);
      setViewing(null);
      onRestored(p);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="gh-card" aria-labelledby="hist-h" ref={card}>
      <div className="gh-card-head">
        <h2 id="hist-h" className="gh-h2">
          History <span className="gh-secondary gh-small">(version {profile.version})</span>
        </h2>
        <button type="button" className="gh-link" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          {open ? "Hide" : "Show versions"}
        </button>
      </div>
      {!open && (
        <p className="gh-secondary gh-small">Every saved version is kept. The audit log says which one decided each call.</p>
      )}
      {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
      {open && versions === null && !error && <p className="gh-secondary gh-small">Loading…</p>}
      {open && versions && (
        <ol className="gh-versions">
          {versions.map((v, i) => {
            const current = v.version === profile.version;
            const shown = viewing === v.version;
            return (
              <li key={v.version} className="gh-version" data-version={v.version}>
                <button
                  type="button"
                  className="gh-version-row"
                  aria-expanded={shown}
                  onClick={() => setViewing(shown ? null : v.version)}
                >
                  <span className="gh-version-head">
                    <span className="gh-version-name">Version {v.version}</span>
                    {current && <Badge kind="green">Current</Badge>}
                    <span className="gh-secondary gh-small">{when(v.updated_at)}</span>
                  </span>
                  <span className="gh-secondary gh-small">{changesFrom(versions[i + 1], v)}</span>
                </button>
                {shown && (
                  <div className="gh-version-detail">
                    <p className="gh-small">
                      {v.name} · {access(v.services.drive.access.edits)}
                      {v.services.drive.access.edits &&
                        (v.services.drive.access.ask_before_edits ? ", asks first" : ", without asking")}{" "}
                      ·{" "}
                      {LENGTHS.find((l) => l.value === v.default_length)?.label}
                    </p>
                    {v.services.drive.rules.length === 0 ? (
                      <p className="gh-secondary gh-small">No rules.</p>
                    ) : (
                      <ul className="gh-rules">
                        {[...v.services.drive.rules]
                          .sort((a, b) => a.display_path.localeCompare(b.display_path, "en-GB"))
                          .map((r) => (
                            <li key={r.id}>
                              <span className={`gh-rule-sign gh-rule-sign--${r.effect}`}>
                                {r.effect === "include" ? "+" : "−"}
                              </span>
                              <span className="gh-rule-path">{r.display_path}</span>
                            </li>
                          ))}
                      </ul>
                    )}
                    {!current && (
                      <div className="gh-actions">
                        <Button
                          kind="secondary"
                          size="md"
                          disabled={busy || dirty || locked}
                          onClick={() => void restore(v.version)}
                        >
                          {busy ? "Restoring…" : `Restore version ${v.version}`}
                        </Button>
                        {dirty && <span className="gh-secondary gh-small">Save or undo your changes first.</span>}
                      </div>
                    )}
                    {!current && !dirty && !locked && (
                      <p className="gh-secondary gh-small">Restoring saves it as a new version. Nothing is lost.</p>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
