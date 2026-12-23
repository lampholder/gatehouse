// A change Claude asked to make, waiting for Allow (phase 6). Shown at the
// top of the tray popover and of the main window.
import { useState } from "react";
import { Button } from "@vector-im/compound-web";

import { answerChange, openChange, type ChangeView } from "./api";
import { clock } from "./activityText";
import { JiraChangeCard } from "./JiraChangeCard";

export function ChangeCard({ c, onAnswered }: { c: ChangeView; onAnswered?: () => void }) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const answer = (allow: boolean) => {
    setBusy(true);
    setError(null);
    answerChange(c.id, allow).then(
      () => {
        setBusy(false);
        onAnswered?.();
      },
      (e) => {
        setBusy(false);
        setError(String(e));
      },
    );
  };

  return (
    <section className="gh-change" aria-label={`Claude wants to: ${c.action}`}>
      <div className="gh-change-head">
        <span className="gh-change-action">{c.action}</span>
        <span className="gh-secondary gh-small">
          {c.profile_name} · {clock(new Date(c.requested_at_ms).toISOString())}
        </span>
      </div>
      <p className="gh-change-target">{c.target}</p>
      {c.detail && <p className="gh-secondary gh-small">{c.detail}</p>}
      {c.removed !== null && (
        <div>
          <span className="gh-change-label">Takes out</span>
          <pre className="gh-change-text gh-change-text--out">{c.removed}</pre>
        </div>
      )}
      {c.added !== null && (
        <div>
          <span className="gh-change-label">Puts in</span>
          <pre className="gh-change-text gh-change-text--in">{c.added}</pre>
        </div>
      )}
      {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
      {c.answer === null ? (
        <div className="gh-change-actions">
          {c.link && (
            <button type="button" className="gh-link" onClick={() => void openChange(c.id).catch(() => {})}>
              Open in Drive
            </button>
          )}
          <span className="gh-spacer" />
          <Button kind="secondary" size="md" disabled={busy} onClick={() => answer(false)}>
            Decline
          </Button>
          <Button kind="primary" size="md" disabled={busy} onClick={() => answer(true)}>
            Allow
          </Button>
        </div>
      ) : (
        <p className="gh-secondary gh-small">
          {c.answer
            ? "Allowed. Claude makes the change when it asks again."
            : "Declined. Claude is told when it asks again."}
        </p>
      )}
    </section>
  );
}

/** Every waiting change, newest first. Jira requests show one at a time,
 * so only the one being shown is here. */
export function Changes({ changes }: { changes: ChangeView[] }) {
  const shown = changes.filter((c) => !c.timed_out && (c.jira === null || c.deadline_ms !== null || c.answer !== null));
  if (shown.length === 0) return null;
  const jiraWaiting = changes.filter((c) => c.jira && c.answer === null && !c.timed_out).length;
  return (
    <div className="gh-changes">
      {[...shown].reverse().map((c) =>
        c.jira && c.answer === null ? (
          <JiraChangeCard key={c.id} c={{ ...c, jira: c.jira }} waiting={jiraWaiting} />
        ) : (
          <ChangeCard key={c.id} c={c} />
        ),
      )}
    </div>
  );
}
