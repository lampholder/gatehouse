// Activity (Activity handoff): the audit log, newest first, filtered by
// profile, service and result inside the log's own box, with the selected
// entry beside it. Filtering happens in Gatehouse, over the whole log, so
// "the latest 500" means the latest 500 that match.
import { useEffect, useMemo, useState, type KeyboardEvent, type ReactNode } from "react";
import { Alert } from "@vector-im/compound-web";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check";
import ErrorIcon from "@vector-im/compound-design-tokens/assets/web/icons/error-solid";
import ChevronDownIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-down";

import {
  activityEntry,
  exportActivityView,
  exportAudit,
  queryActivity,
  showAuditFolder,
  verifyAudit,
  type Activity,
  type ActivityQuery,
  type AuditView,
  type Found,
  type Profile,
  type Show,
  type Status,
} from "./api";
import {
  RESULT_LABEL,
  SHOWS,
  callTarget,
  callTitle,
  clock,
  dayWord,
  facts,
  markerText,
  markerTitle,
  serviceLog,
  serviceOf,
  whyBox,
} from "./activityText";
import { Menu } from "./Menu";
import { SERVICES } from "./services";

type Service = "drive" | "jira" | null;

export function ActivityPage({
  status,
  profiles,
  initialProfile,
  initialShow = "all",
  initialSince = null,
  onOpenVersion,
}: {
  status: Status | null;
  profiles: Profile[];
  /** Start on this profile's entries. */
  initialProfile: string | null;
  initialShow?: Show;
  /** Only entries from this time (ms) on: one session's, from the live card. */
  initialSince?: number | null;
  onOpenVersion: (profileId: string, version: number) => void;
}) {
  const [profile, setProfile] = useState<string | null>(initialProfile);
  const [service, setService] = useState<Service>(null);
  const [show, setShow] = useState<Show>(initialShow);
  const [since, setSince] = useState<number | null>(initialSince);
  const [found, setFound] = useState<Found | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  /** An entry outside the list, selected from the broken-log badge. */
  const [pinned, setPinned] = useState<Activity | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exported, setExported] = useState<string | null>(null);
  const [checking, setChecking] = useState(true);

  const query: ActivityQuery = useMemo(
    () => ({ profile_id: profile, service, show, since_ms: since }),
    [profile, service, show, since],
  );

  // Every new entry bumps the count in the status, which is the cue to reload.
  const audit = status?.audit;
  const entries = audit?.entries;
  useEffect(() => {
    let stale = false;
    queryActivity(query).then(
      (f) => !stale && setFound(f),
      (e) => setError(String(e)),
    );
    return () => {
      stale = true;
    };
  }, [entries, query]);

  // Check the whole chain on open (Activity handoff 7). Gatehouse checks it
  // again after new entries, and the status carries the result.
  useEffect(() => {
    verifyAudit()
      .catch((e) => setError(String(e)))
      .finally(() => setChecking(false));
  }, []);

  // A profile the log names that isn't in the list (deleted before versions
  // were kept): still choosable, by the name it last had. Remembered across
  // picks, so choosing one doesn't hide the rest.
  const [seen, setSeen] = useState<Map<string, string>>(() => new Map());
  useEffect(() => {
    setSeen((before) => {
      const next = new Map(before);
      for (const a of found?.entries ?? [])
        if (a.profile_id && !next.has(a.profile_id)) next.set(a.profile_id, a.profile_name ?? a.profile_id);
      return next.size === before.size ? before : next;
    });
  }, [found]);
  const others = useMemo(() => {
    const known = new Set(profiles.map((p) => p.id));
    return [...seen].filter(([id]) => !known.has(id));
  }, [seen, profiles]);
  const active = profiles.filter((p) => !p.archived);
  const archived = profiles.filter((p) => p.archived);

  const items = found?.entries ?? [];
  const current =
    selected === null
      ? items[0]
      : (items.find((a) => a.seq === selected) ?? (pinned?.seq === selected ? pinned : undefined));

  const choose = (f: () => void) => {
    setSelected(null);
    setPinned(null);
    f();
  };

  /** "Log broken at entry N": show everything, and select that entry. */
  const goToBreak = (seq: number) => {
    setProfile(null);
    setService(null);
    setShow("all");
    setSince(null);
    setSelected(seq);
    activityEntry(seq).then(setPinned, (e) => setError(String(e)));
  };

  const profileName =
    profile === null
      ? "All profiles"
      : (profiles.find((p) => p.id === profile)?.name ?? seen.get(profile) ?? "One profile");
  const viewWords = [
    profileName,
    service && SERVICES.find((s) => s.id === service)?.name,
    SHOWS.find((s) => s.value === show)?.label,
  ]
    .filter(Boolean)
    .join(" · ");
  const total = found?.total ?? 0;
  const done = (p: Promise<string>) =>
    p.then(
      (path) => {
        setExported(path);
        setError(null);
      },
      (e) => setError(String(e)),
    );

  return (
    <>
      <header className="gh-act-head">
        <div className="gh-act-title">
          <h1 className="gh-h1">Activity</h1>
          <div className="gh-act-tools">
            <LogBadge audit={audit} checking={checking} onBroken={goToBreak} />
            <Menu
              label="Export"
              className="gh-act-export"
              button={
                <>
                  Export <ChevronDownIcon width={20} height={20} aria-hidden />
                </>
              }
              disabled={!audit?.path}
              items={[
                {
                  label: "This view",
                  description: `What's shown now (${viewWords}), ${total.toLocaleString("en-GB")} ${total === 1 ? "entry" : "entries"}, as CSV. A report: it can't be checked against the hash chain on its own.`,
                  onSelect: () => void done(exportActivityView(query)),
                },
                {
                  label: "Full log",
                  description: "Every entry, as JSON lines. Anyone can check the hash chain on it.",
                  onSelect: () => void done(exportAudit()),
                },
              ]}
            />
          </div>
        </div>
        <p className="gh-secondary">
          Every call Claude made through Gatehouse, and whether it was allowed. Content is never logged.
          {audit?.path && (
            <>
              {" "}
              <button
                type="button"
                className="gh-link"
                title={audit.path}
                onClick={() => void showAuditFolder().catch((e) => setError(String(e)))}
              >
                Show log files in Finder
              </button>
            </>
          )}
        </p>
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

      <div className="gh-act-body">
        <section className="gh-act-log" aria-label="Log">
          <div className="gh-act-bar">
            <label className="gh-act-field">
              <span className="gh-secondary">Profile</span>
              <select
                className="gh-select gh-act-profile"
                value={profile ?? ""}
                onChange={(e) => choose(() => setProfile(e.target.value || null))}
              >
                <option value="">All profiles</option>
                {active.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
                {archived.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} (archived)
                  </option>
                ))}
                {others.map(([id, name]) => (
                  <option key={id} value={id}>
                    {name} (deleted)
                  </option>
                ))}
              </select>
            </label>
            <label className="gh-act-field">
              <span className="gh-secondary">Service</span>
              <select
                className="gh-select gh-act-service"
                value={service ?? ""}
                onChange={(e) => choose(() => setService((e.target.value || null) as Service))}
              >
                <option value="">All</option>
                {SERVICES.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </select>
            </label>
            <div role="group" aria-label="Show" className="gh-segmented gh-act-show">
              {SHOWS.map((s) => (
                <button
                  key={s.value}
                  type="button"
                  aria-pressed={show === s.value}
                  onClick={() => choose(() => setShow(s.value))}
                >
                  {s.label}
                </button>
              ))}
            </div>
            {since !== null && (
              <span className="gh-secondary gh-small">
                This session only ·{" "}
                <button type="button" className="gh-link" onClick={() => choose(() => setSince(null))}>
                  Show earlier
                </button>
              </span>
            )}
          </div>

          <div className="gh-act-scroll">
            <table className="gh-act-table">
              <colgroup>
                <col className="gh-act-col-time" />
                <col />
                <col className="gh-act-col-result" />
              </colgroup>
              <thead>
                <tr>
                  <th scope="col">Time</th>
                  <th scope="col">Event</th>
                  <th scope="col">Result</th>
                </tr>
              </thead>
              <tbody>
                {found && items.length === 0 && (
                  <tr>
                    <td colSpan={3} className="gh-secondary gh-act-empty">
                      Nothing matches.
                    </td>
                  </tr>
                )}
                {items.map((a, i) => {
                  const d = dayWord(a.ts);
                  const newDay = i === 0 || dayWord(items[i - 1].ts) !== d;
                  return (
                    <Row
                      key={a.seq}
                      day={newDay ? d : null}
                      a={a}
                      selected={a.seq === current?.seq}
                      onSelect={() => {
                        setSelected(a.seq);
                        setPinned(null);
                      }}
                    />
                  );
                })}
              </tbody>
            </table>
          </div>
          <p className="gh-secondary gh-small gh-act-foot">Showing the latest 500 entries. Export for the full log.</p>
        </section>

        {current ? (
          <Detail a={current} profiles={profiles} audit={audit} onOpenVersion={onOpenVersion} />
        ) : (
          audit &&
          selected !== null &&
          selected === audit.broken_at && (
            <aside className="gh-card gh-act-detail" aria-label="Selected entry">
              <span className="gh-result gh-result--blocked">Broken</span>
              <h2 className="gh-detail-title">Entry {selected.toLocaleString("en-GB")}</h2>
              <div className="gh-act-why gh-act-why--blocked">
                <h3>Why</h3>
                <p>{audit.problem}. The line can't be read as an entry.</p>
              </div>
            </aside>
          )
        )}
      </div>
    </>
  );
}

/** "Checking log…", "Log intact" or "Log broken at entry N" (Activity handoff 7). */
function LogBadge({
  audit,
  checking,
  onBroken,
}: {
  audit: AuditView | null | undefined;
  checking: boolean;
  onBroken: (seq: number) => void;
}) {
  if (!audit) return null;
  if (checking) return <span className="gh-logbadge">Checking log…</span>;
  if (audit.intact)
    return (
      <span className="gh-logbadge gh-logbadge--intact" title="Every entry is hash-chained to the one before.">
        <CheckIcon width={18} height={18} aria-hidden />
        Log intact
      </span>
    );
  const at = audit.broken_at;
  if (at === null)
    return (
      <span className="gh-logbadge gh-logbadge--broken" title={audit.problem ?? undefined}>
        <ErrorIcon width={18} height={18} aria-hidden />
        Log broken
      </span>
    );
  return (
    <button
      type="button"
      className="gh-logbadge gh-logbadge--broken"
      title={`${audit.problem ?? "The chain is broken"}. Show the entry.`}
      onClick={() => onBroken(at)}
    >
      <ErrorIcon width={18} height={18} aria-hidden />
      Log broken at entry {at.toLocaleString("en-GB")}
    </button>
  );
}

/** The service's icon in a tile. */
function ServiceTile({ a }: { a: Activity }) {
  const svc = SERVICES.find((s) => s.id === serviceOf(a));
  return (
    <span className="gh-act-tile" title={svc?.name}>
      {svc?.icon}
      {svc && <span className="gh-visually-hidden">{svc.name}: </span>}
    </span>
  );
}

function Row({
  a,
  day,
  selected,
  onSelect,
}: {
  a: Activity;
  /** A day header above this row. */
  day: string | null;
  selected: boolean;
  onSelect: () => void;
}) {
  const call = a.event === "tool_call";
  const sub = call ? callTarget(a) : "";
  const props = {
    className: call ? "gh-act-row" : "gh-act-row gh-act-row--marker",
    "aria-selected": selected,
    tabIndex: 0,
    onClick: onSelect,
    onKeyDown: (e: KeyboardEvent) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        onSelect();
      }
    },
  };
  const row = call ? (
    <tr {...props}>
      <td className="gh-mono gh-act-time">{clock(a.ts)}</td>
      <td>
        <div className="gh-act-event">
          <ServiceTile a={a} />
          <div className="gh-act-text">
            <span className="gh-act-name">{callTitle(a)}</span>
            {sub && <span className="gh-secondary gh-act-sub">{sub}</span>}
          </div>
        </div>
      </td>
      <td>{a.outcome && <span className={`gh-result gh-result--${a.outcome}`}>{RESULT_LABEL[a.outcome]}</span>}</td>
    </tr>
  ) : (
    <tr {...props}>
      <td className="gh-mono gh-act-time">{clock(a.ts)}</td>
      <td colSpan={2}>
        <div className="gh-act-marker">
          <span>{markerText(a)}</span>
        </div>
      </td>
    </tr>
  );
  return (
    <>
      {day && (
        <tr className="gh-act-day">
          <th scope="rowgroup" colSpan={3}>
            {day}
          </th>
        </tr>
      )}
      {row}
    </>
  );
}

function markerPill(a: Activity): string {
  if (a.event.startsWith("session_")) return "Session";
  if (a.event.startsWith("profile_")) return "Profile";
  if (a.event.startsWith("auth_")) return "Sign-in";
  if (a.event === "audit_chain_broken") return "Log";
  return "Gatehouse";
}

function Detail({
  a,
  profiles,
  audit,
  onOpenVersion,
}: {
  a: Activity;
  profiles: Profile[];
  audit: AuditView | null | undefined;
  onOpenVersion: (profileId: string, version: number) => void;
}) {
  const call = a.event === "tool_call";
  const broken = !!audit && !audit.intact && audit.broken_at === a.seq;
  const why = broken ? `${audit?.problem}.` : whyBox(a, profiles);
  const blocked = broken || a.outcome === "blocked" || a.event === "audit_chain_broken";
  const log = serviceLog(a);
  const id = a.profile_id;
  const version = a.profile_version;
  const memory = call && (a.query !== null || a.sent !== null || a.received !== null);
  return (
    <aside className="gh-card gh-act-detail" aria-label="Selected entry">
      {call && a.outcome ? (
        <span className={`gh-result gh-result--${a.outcome}`}>{RESULT_LABEL[a.outcome]}</span>
      ) : (
        <span className="gh-result">{markerPill(a)}</span>
      )}
      <h2 className="gh-detail-title">{call ? callTitle(a) : markerTitle(a)}</h2>
      <dl className="gh-act-facts">
        <Fact label="When">
          {dayWord(a.ts)} {clock(a.ts)}
        </Fact>
        {facts(a).map((f) => (
          <Fact key={f.label} label={f.label}>
            {f.profile && id && version && profiles.some((p) => p.id === id) ? (
              <button
                type="button"
                className="gh-link"
                title={`Open version ${version} in the profile's History`}
                onClick={() => onOpenVersion(id, version)}
              >
                {f.value}
              </button>
            ) : f.mono ? (
              <span className="gh-mono gh-small">{f.value}</span>
            ) : (
              f.value
            )}
          </Fact>
        ))}
        {log && <Fact label={log.heading}>{log.text}</Fact>}
      </dl>

      {why && (
        <div className={blocked ? "gh-act-why gh-act-why--blocked" : "gh-act-why"}>
          <h3>Why</h3>
          <p>{why}</p>
        </div>
      )}

      {call && (
        <details className="gh-act-memory">
          <summary>What Claude sent and received</summary>
          {memory ? (
            <>
              {a.query !== null && (
                <>
                  <h3 className="gh-switch-label">{serviceOf(a) === "jira" ? "JQL" : "Search terms"}</h3>
                  <pre className="gh-code gh-received">{a.query || "(none)"}</pre>
                </>
              )}
              {a.sent !== null && (
                <>
                  <h3 className="gh-switch-label">What Claude sent</h3>
                  <pre className="gh-code gh-received">{a.sent}</pre>
                </>
              )}
              {a.received !== null && (
                <>
                  <h3 className="gh-switch-label">What Claude received</h3>
                  <pre className="gh-code gh-received">{a.received}</pre>
                  {a.received_truncated && (
                    <p className="gh-secondary gh-small">Cut short here; Claude got the rest too.</p>
                  )}
                </>
              )}
              <p className="gh-secondary gh-small">Held in memory only, until Gatehouse quits. Never logged.</p>
            </>
          ) : (
            <p className="gh-secondary gh-small">
              Not kept. Content is held in memory only, until Gatehouse quits; the log never has it.
            </p>
          )}
        </details>
      )}

      <p className="gh-secondary gh-small gh-detail-foot">
        Entry {a.seq.toLocaleString("en-GB")} ·{" "}
        <code className="gh-mono">
          {a.hash.slice(0, 4)}…{a.hash.slice(-4)}
        </code>{" "}
        · chained to the entry before
      </p>
    </aside>
  );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
  );
}
