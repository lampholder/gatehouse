// Activity (spec 9.3): the audit log, newest first, and what Claude got.
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Alert, Button } from "@vector-im/compound-web";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check-circle-solid";
import ErrorIcon from "@vector-im/compound-design-tokens/assets/web/icons/error-solid";

import { exportAudit, getActivity, verifyAudit, type Activity, type Profile, type Status } from "./api";
import { FILTERS, callName, clock, day, matches, pill, target, tone, why, type Filter } from "./activityText";

export function ActivityPage({ status, profiles }: { status: Status | null; profiles: Profile[] }) {
  const [items, setItems] = useState<Activity[]>([]);
  const [filter, setFilter] = useState<Filter>("all");
  const [selected, setSelected] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exported, setExported] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);

  // Every new entry bumps the count in the status, which is the cue to reload.
  const entries = status?.audit?.entries;
  useEffect(() => {
    getActivity().then(setItems, (e) => setError(String(e)));
  }, [entries]);

  const shown = useMemo(() => items.filter((a) => matches(a, filter)), [items, filter]);
  const current = shown.find((a) => a.seq === selected) ?? shown[0];

  const audit = status?.audit;
  const check = async () => {
    setChecking(true);
    try {
      await verifyAudit();
    } catch (e) {
      setError(String(e));
    } finally {
      setChecking(false);
    }
  };
  const doExport = () =>
    exportAudit().then(
      (p) => {
        setExported(p);
        setError(null);
      },
      (e) => setError(String(e)),
    );

  return (
    <>
      <header className="gh-activity-head">
        <div className="gh-page-header">
          <h1 className="gh-h1">Activity</h1>
          <p className="gh-secondary">
            Every call Claude made through Gatehouse, and what it got back. The latest 500 events are shown.
          </p>
        </div>
        <div className="gh-actions gh-activity-tools">
          {audit && (
            <button
              type="button"
              className={audit.intact ? "gh-chain" : "gh-chain gh-chain--broken"}
              onClick={check}
              disabled={checking}
              title="Check the whole chain again"
            >
              {audit.intact ? <CheckIcon width={18} height={18} /> : <ErrorIcon width={18} height={18} />}
              {checking
                ? "Checking…"
                : audit.intact
                  ? `Hash chain intact · ${audit.entries.toLocaleString("en-GB")} entries`
                  : "Hash chain broken"}
            </button>
          )}
          <Button kind="secondary" size="md" onClick={doExport} disabled={!audit?.path}>
            Export
          </Button>
        </div>
      </header>

      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}
      {exported && (
        <Alert type="success" title="Exported">
          Saved to {exported}
        </Alert>
      )}

      <div className="gh-activity-bar">
        <div role="group" aria-label="Show" className="gh-pills">
          {FILTERS.map((f) => (
            <button
              key={f.value}
              type="button"
              className="gh-pill"
              aria-pressed={filter === f.value}
              onClick={() => setFilter(f.value)}
            >
              {f.label}
            </button>
          ))}
        </div>
        {audit?.path && (
          <p className="gh-secondary gh-small">
            Also written to <code className="gh-mono">{audit.path}</code> for your log shipper
          </p>
        )}
      </div>

      <div className="gh-activity">
        <div className="gh-log">
          {shown.length === 0 ? (
            <p className="gh-secondary gh-log-empty">Nothing here yet.</p>
          ) : (
            <table className="gh-log-table">
              <thead>
                <tr>
                  <th scope="col">Time</th>
                  <th scope="col">Call</th>
                  <th scope="col">Target</th>
                  <th scope="col">Decision</th>
                </tr>
              </thead>
              <tbody>
                {shown.map((a, i) => {
                  const t = target(a);
                  const newDay = i === 0 || day(shown[i - 1].ts) !== day(a.ts);
                  const select = () => setSelected(a.seq);
                  return (
                    <Row key={a.seq} newDay={newDay} a={a}>
                      <tr
                        className={`gh-log-row gh-log-row--${tone(a)}`}
                        aria-selected={a.seq === current?.seq}
                        tabIndex={0}
                        onClick={select}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            select();
                          }
                        }}
                      >
                        <td className="gh-mono gh-log-time">{clock(a.ts)}</td>
                        <td className="gh-mono">{callName(a)}</td>
                        <td className="gh-log-target">
                          <span className="gh-log-title">{t.title}</span>
                          {t.sub && <span className="gh-secondary gh-small gh-log-sub">{t.sub}</span>}
                        </td>
                        <td>
                          <span className={`gh-decision gh-decision--${tone(a)}`}>{pill(a)}</span>
                        </td>
                      </tr>
                    </Row>
                  );
                })}
              </tbody>
            </table>
          )}
        </div>

        {current && <Detail a={current} profiles={profiles} />}
      </div>
    </>
  );
}

/** A row, with a date line above it when the day changes. */
function Row({ newDay, a, children }: { newDay: boolean; a: Activity; children: ReactNode }) {
  return (
    <>
      {newDay && (
        <tr className="gh-log-day">
          <th scope="rowgroup" colSpan={4}>
            {day(a.ts)}
          </th>
        </tr>
      )}
      {children}
    </>
  );
}

function Detail({ a, profiles }: { a: Activity; profiles: Profile[] }) {
  const t = target(a);
  const meta = [`${day(a.ts)} ${clock(a.ts)}`, a.tool, a.profile_name].filter(Boolean);
  return (
    <aside className="gh-card gh-log-detail" aria-label="Selected entry">
      <span className={`gh-decision gh-decision--${tone(a)}`}>{pill(a)}</span>
      <h2 className="gh-detail-title">{t.title}</h2>
      <p className="gh-secondary gh-small">
        {meta.map((m, i) => (
          <span key={i}>
            {i > 0 && " · "}
            {m === a.tool ? <code className="gh-mono">{m}</code> : m}
          </span>
        ))}
      </p>

      <h3 className="gh-switch-label">Why</h3>
      <p className="gh-body">{why(a, profiles)}</p>

      {a.file_ids.length > 0 && a.event === "tool_call" && (
        <>
          <h3 className="gh-switch-label">{a.file_ids.length === 1 ? "Item ID" : "Item IDs"}</h3>
          <p className="gh-mono gh-small">{a.file_ids.join(", ")}</p>
        </>
      )}

      {a.sent !== null && (
        <>
          <h3 className="gh-switch-label">What Claude sent</h3>
          <pre className="gh-code gh-received">{a.sent}</pre>
        </>
      )}

      {a.event === "tool_call" && (
        <>
          <h3 className="gh-switch-label">What Claude received</h3>
          {a.received !== null ? (
            <>
              <pre className="gh-code gh-received">{a.received}</pre>
              {a.received_truncated && (
                <p className="gh-secondary gh-small">Cut short here; Claude got the rest too.</p>
              )}
            </>
          ) : (
            <p className="gh-secondary gh-small">
              Not kept. Replies are held in memory only, until Gatehouse quits; the log on disk never has them.
            </p>
          )}
        </>
      )}

      <p className="gh-secondary gh-small gh-detail-foot">
        Entry {a.seq} · <code className="gh-mono">{a.hash.slice(0, 4)}…{a.hash.slice(-4)}</code> · chained to the
        entry before
      </p>
    </aside>
  );
}
