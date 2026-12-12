// Activity (spec 9.3): the audit log, newest first, and what Claude got.
// It can show one profile's entries, read from the files, so they reach back
// past the latest 500 overall.
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Alert, Button } from "@vector-im/compound-web";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check-circle-solid";
import ErrorIcon from "@vector-im/compound-design-tokens/assets/web/icons/error-solid";

import {
  exportAudit,
  showAuditFolder,
  getActivity,
  profileActivity,
  verifyAudit,
  type Activity,
  type Profile,
  type Status,
} from "./api";
import {
  FILTERS,
  callName,
  clock,
  day,
  matches,
  pill,
  serviceLog,
  serviceOf,
  target,
  tone,
  why,
  type Filter,
} from "./activityText";
import { SERVICES } from "./services";

export function ActivityPage({
  status,
  profiles,
  initialProfile,
  initialFilter = "all",
  initialSince = null,
  onOpenVersion,
}: {
  status: Status | null;
  profiles: Profile[];
  /** Start on this profile's entries. */
  initialProfile: string | null;
  initialFilter?: Filter;
  /** Only entries from this time (ms) on: one session's, from the live card. */
  initialSince?: number | null;
  onOpenVersion: (profileId: string, version: number) => void;
}) {
  const [items, setItems] = useState<Activity[]>([]);
  /** A profile id, or null for every entry. */
  const [profile, setProfile] = useState<string | null>(initialProfile);
  const [filter, setFilter] = useState<Filter>(initialFilter);
  const [since, setSince] = useState<number | null>(initialSince);
  const [selected, setSelected] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exported, setExported] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);

  // Every new entry bumps the count in the status, which is the cue to reload.
  const entries = status?.audit?.entries;
  useEffect(() => {
    let stale = false;
    (profile ? profileActivity(profile) : getActivity()).then(
      (l) => !stale && setItems(l),
      (e) => setError(String(e)),
    );
    return () => {
      stale = true;
    };
  }, [entries, profile]);

  const active = profiles.filter((p) => !p.archived);
  const archived = profiles.filter((p) => p.archived);
  // A profile the log names that isn't in the list (deleted before versions
  // were kept): still choosable, by the name it last had.
  // Remembered across picks, so choosing one doesn't hide the rest.
  const [seen, setSeen] = useState<Map<string, string>>(() => new Map());
  useEffect(() => {
    setSeen((before) => {
      const next = new Map(before);
      for (const a of items)
        if (a.profile_id && !next.has(a.profile_id)) next.set(a.profile_id, a.profile_name ?? a.profile_id);
      return next.size === before.size ? before : next;
    });
  }, [items]);
  const others = useMemo(() => {
    const known = new Set(profiles.map((p) => p.id));
    return [...seen].filter(([id]) => !known.has(id));
  }, [seen, profiles]);

  const shown = useMemo(
    () => items.filter((a) => matches(a, filter) && (since === null || Date.parse(a.ts) >= since)),
    [items, filter, since],
  );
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
            Every call Claude made through Gatehouse, and what it got back.{" "}
            {profile ? "The latest 500 events for this profile are shown." : "The latest 500 events are shown."}
          </p>
          {audit?.path && (
            <p className="gh-secondary gh-small">
              The log is also a set of files, one JSON line per event, for a log shipper or SIEM to collect.{" "}
              <button
                type="button"
                className="gh-link"
                title={audit.path}
                onClick={() => void showAuditFolder().catch((e) => setError(String(e)))}
              >
                Show in Finder
              </button>
            </p>
          )}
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
        <label className="gh-activity-profile">
          <span className="gh-secondary gh-small">Profile</span>
          <select
            className="gh-select"
            value={profile ?? ""}
            onChange={(e) => {
              setSelected(null);
              setProfile(e.target.value || null);
            }}
          >
            <option value="">All profiles</option>
            {active.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
            {archived.length > 0 && (
              <optgroup label="Archived">
                {archived.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </optgroup>
            )}
            {others.length > 0 && (
              <optgroup label="Deleted">
                {others.map(([id, name]) => (
                  <option key={id} value={id}>
                    {name}
                  </option>
                ))}
              </optgroup>
            )}
          </select>
        </label>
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
        {since !== null && (
          <span className="gh-secondary gh-small">
            This session only ·{" "}
            <button type="button" className="gh-link" onClick={() => setSince(null)}>
              Show earlier
            </button>
          </span>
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
                        <td>
                          <span className="gh-log-call">
                            <ServiceMark a={a} />
                            <span className="gh-mono">{callName(a)}</span>
                          </span>
                        </td>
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

        {current && <Detail a={current} profiles={profiles} onOpenVersion={onOpenVersion} />}
      </div>
    </>
  );
}

/** The service's icon, or the same space empty, so names line up. */
function ServiceMark({ a }: { a: Activity }) {
  const svc = SERVICES.find((s) => s.id === serviceOf(a));
  return (
    <span className="gh-log-icon" title={svc?.name}>
      {svc?.icon}
      {svc && <span className="gh-visually-hidden">{svc.name}: </span>}
    </span>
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

function Detail({
  a,
  profiles,
  onOpenVersion,
}: {
  a: Activity;
  profiles: Profile[];
  onOpenVersion: (profileId: string, version: number) => void;
}) {
  const t = target(a);
  const log = serviceLog(a);
  const jira = serviceOf(a) === "jira";
  const label = a.profile_name && (a.profile_version ? `${a.profile_name} v${a.profile_version}` : a.profile_name);
  // The version that decided it, in that profile's History.
  const id = a.profile_id;
  const version = a.profile_version;
  const profile =
    label && id && version && profiles.some((p) => p.id === id) ? (
      <button
        type="button"
        className="gh-link"
        title={`Open version ${version} in the profile's History`}
        onClick={() => onOpenVersion(id, version)}
      >
        {label}
      </button>
    ) : (
      label
    );
  const meta: ReactNode[] = [`${day(a.ts)} ${clock(a.ts)}`, a.tool, profile].filter(Boolean);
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
          <h3 className="gh-switch-label">
            {jira ? "Issue ID" : "Item ID"}
            {a.file_ids.length === 1 ? "" : "s"}
          </h3>
          <p className="gh-mono gh-small">{a.file_ids.join(", ")}</p>
        </>
      )}
      {a.project_ids?.length > 0 && (
        <>
          <h3 className="gh-switch-label">{a.project_ids.length === 1 ? "Project ID" : "Project IDs"}</h3>
          <p className="gh-mono gh-small">{a.project_ids.join(", ")}</p>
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

      {log && (
        <>
          <h3 className="gh-switch-label">{log.heading}</h3>
          <p className="gh-body">{log.text}</p>
        </>
      )}

      <p className="gh-secondary gh-small gh-detail-foot">
        Entry {a.seq} · <code className="gh-mono">{a.hash.slice(0, 4)}…{a.hash.slice(-4)}</code> · chained to the
        entry before
      </p>
    </aside>
  );
}
