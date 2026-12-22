// A Jira write waiting for the user (Jira write handoff 2, screen 04): what
// will be posted, exactly, and everyone who gets notified. Deny or the
// action; no "allow all". It's refused when the countdown runs out.
import { useEffect, useState } from "react";
import { Button } from "@vector-im/compound-web";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";

import { answerChange, type ChangeView, type JiraCard } from "./api";

const TITLE: Record<JiraCard["kind"], string> = {
  create: "Claude wants to create an issue",
  comment: "Claude wants to comment",
  reassign: "Claude wants to reassign an issue",
};

const ACTION: Record<JiraCard["kind"], string> = {
  create: "Create",
  comment: "Comment",
  reassign: "Reassign",
};

/** "1:52", counting down to `deadline`. */
function useCountdown(deadline: number | null): string | null {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (deadline === null) return;
    const t = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(t);
  }, [deadline]);
  if (deadline === null) return null;
  const s = Math.max(0, Math.ceil((deadline - now) / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function JiraChangeCard({
  c,
  waiting,
  onAnswered,
}: {
  c: ChangeView & { jira: JiraCard };
  /** How many requests wait, this one included. */
  waiting: number;
  onAnswered?: () => void;
}) {
  const card = c.jira;
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [all, setAll] = useState(false);
  const left = useCountdown(c.deadline_ms);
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
  const sub = [c.profile_name, "Jira", card.count].filter(Boolean).join(" · ");

  return (
    <section className="gh-jchange" aria-label={TITLE[card.kind]}>
      <header className="gh-jchange-top">
        <span className="gh-jchange-needs">
          <span className="gh-jchange-dot" aria-hidden="true" />
          Needs you
        </span>
        <span className="gh-secondary gh-small">
          {waiting > 1 && `1 of ${waiting} waiting · `}
          {left !== null && <span aria-live="off">Refused in {left}</span>}
        </span>
      </header>
      <div>
        <h1 className="gh-jchange-title">{TITLE[card.kind]}</h1>
        <p className="gh-secondary gh-small">{sub}</p>
      </div>
      <div className="gh-jchange-preview">
        <span className="gh-jchange-head">{card.head}</span>
        {card.summary && <span className="gh-jchange-summary">{card.summary}</span>}
        {card.body && (
          <>
            <p className={all ? "gh-jchange-body" : "gh-jchange-body gh-jchange-body--clamped"}>{card.body}</p>
            {!all && card.body.split("\n").length + card.body.length / 60 > 4 && (
              <button type="button" className="gh-link gh-small" onClick={() => setAll(true)}>
                Show all
              </button>
            )}
          </>
        )}
        {card.rows.length > 0 && (
          <dl className="gh-jchange-rows">
            {card.rows.map((r, i) => (
              <div key={i} className="gh-jchange-row">
                <dt>{r.label}</dt>
                <dd>
                  <span>{r.value}</span>
                  {r.note && <span className="gh-secondary gh-small">{r.note}</span>}
                </dd>
              </div>
            ))}
          </dl>
        )}
      </div>
      {card.tainted_by.length > 0 && (
        <p className="gh-jchange-taint gh-small">
          <InfoIcon width={16} height={16} aria-hidden="true" />
          This session has read issues written by customers ({card.tainted_by.join(", ")}). Make sure this is what you
          asked for.
        </p>
      )}
      {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
      <div className="gh-jchange-actions">
        <Button kind="secondary" size="lg" disabled={busy} onClick={() => answer(false)}>
          Deny
        </Button>
        <Button kind="primary" size="lg" disabled={busy} onClick={() => answer(true)}>
          {ACTION[card.kind]}
        </Button>
      </div>
    </section>
  );
}

/** Only shown requests can be answered; a timed-out one is over. */
export const answerable = (c: ChangeView): boolean =>
  c.answer === null && !c.timed_out && (c.jira === null || c.deadline_ms !== null);
