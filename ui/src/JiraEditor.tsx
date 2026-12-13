// "What Claude can reach" on the Jira edit screen (rework handoff 4.2): the
// site and a filter, the narrowing strip, then the project table with
// fixed columns. Outsider marks are global (per project, every profile)
// and wait for Save like the rest. The core checks it all again on save.
import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, Button, ToggleInput } from "@vector-im/compound-web";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check";
import LockIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock";
import SearchIcon from "@vector-im/compound-design-tokens/assets/web/icons/search";

import { jiraProjects, type JiraFlags, type JiraProject, type JiraScope, type JiraSite, type Status } from "./api";
import { startJiraSignIn } from "./JiraAccount";

const TYPES: Record<string, string> = {
  software: "Software",
  service_desk: "Service desk",
  business: "Business",
  product_discovery: "Product discovery",
};

/**
 * The same scope in the core's shape and field order, or `undefined` for one
 * with nothing in it (the core drops those), so drafts compare by JSON.
 */
export function tidyJira(j: JiraScope | undefined): JiraScope | undefined {
  if (!j) return undefined;
  const narrow = (j.narrow_jql ?? "").trim();
  if (j.projects.length === 0 && !narrow) return undefined;
  const a = j.access;
  const labels = a?.labels ?? [];
  const on = !!a && (a.comments || a.set_labels || labels.length > 0);
  return {
    site: { cloud_id: j.site.cloud_id, url: j.site.url },
    projects: j.projects.map((p) => ({ id: p.id, key: p.key })),
    ...(narrow ? { narrow_jql: j.narrow_jql } : {}),
    linked: j.linked,
    ...(on
      ? {
          access: {
            comments: !!a.comments,
            set_labels: !!a.set_labels,
            ...(labels.length ? { labels } : {}),
          },
        }
      : {}),
  };
}

/** Whether JQL could mention the labels field: the core's check, loosely. */
export const mentionsLabels = (jql: string | undefined): boolean => /\blabels\b/i.test(jql ?? "");

/** Why a project is or isn't flagged, for its row. */
function why(p: JiraProject, f: JiraFlags | undefined, marked: boolean): { text: string; flagged: boolean } {
  if (p.type_key === "service_desk" || f?.locked === "service_desk")
    return { text: "Service desk: customers raise issues here", flagged: true };
  if (f?.locked === "detected") return { text: f.reasons[0] ?? "Detected from recent authors", flagged: true };
  if (marked) return { text: "Marked by you", flagged: true };
  if (f?.sampled_at) return { text: "No customer or integration authors in the last 50 issues", flagged: false };
  return { text: "Not checked yet", flagged: false };
}

export function JiraProjectsPane({
  status,
  scope,
  onChange,
  frozen,
  flags,
  marks,
  onMark,
  saved,
  onSite,
  onProjects,
}: {
  status: Status | null;
  scope: JiraScope | undefined;
  onChange: (s: JiraScope | undefined) => void;
  frozen: boolean;
  /** What Gatehouse knows about who writes where, by project id. */
  flags: Record<string, JiraFlags>;
  /** Unsaved marks, by project id. */
  marks: Record<string, boolean>;
  onMark: (projectId: string, marked: boolean) => void;
  /** The saved scope, for "Changed" tags. */
  saved: JiraScope | undefined;
  onSite: (site: JiraSite) => void;
  onProjects: (projects: JiraProject[]) => void;
}) {
  const j = status?.jira;
  const siteUrl = j?.state === "signed_in" ? j.site_url : null;
  const [site, setSite] = useState<JiraSite | null>(null);
  const [projects, setProjects] = useState<JiraProject[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [reload, setReload] = useState(0);
  const cb = useRef({ onSite, onProjects });
  cb.current = { onSite, onProjects };

  useEffect(() => {
    if (!siteUrl) return;
    let live = true;
    setError(null);
    setProjects(null);
    jiraProjects()
      .then((r) => {
        if (!live) return;
        setSite(r.site);
        cb.current.onSite(r.site);
        cb.current.onProjects(r.projects);
        setProjects(r.projects);
      })
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, [siteUrl, reload]);

  const shown = useMemo(() => {
    const f = filter.trim().toLowerCase();
    const all = projects ?? [];
    return f ? all.filter((p) => p.key.toLowerCase().includes(f) || p.name.toLowerCase().includes(f)) : all;
  }, [projects, filter]);

  if (!j || j.state === "not_configured")
    return (
      <Alert type="info" title="Jira isn't set up in this build">
        This copy of Gatehouse was built without an Atlassian client ID.
      </Alert>
    );
  if (j.state !== "signed_in")
    return (
      <Alert type="info" title="Sign in to Jira to choose projects">
        <div className="gh-banner-body">
          <span>
            {j.state === "signing_in"
              ? "Finish signing in in your browser."
              : "Gatehouse reads Jira as you, so it needs you to sign in first."}
          </span>
          {j.state !== "signing_in" && (
            <Button kind="primary" size="md" onClick={startJiraSignIn}>
              {j.state === "needs_sign_in" ? "Sign in again" : "Sign in to Jira"}
            </Button>
          )}
        </div>
      </Alert>
    );

  const otherSite = scope && site && scope.site.cloud_id !== site.cloud_id;
  const chosen = new Set(otherSite ? [] : (scope?.projects.map((p) => p.id) ?? []));
  const was = new Set(saved?.projects.map((p) => p.id) ?? []);
  const base = (): JiraScope | null =>
    scope && !otherSite
      ? scope
      : site
        ? { site: { cloud_id: site.cloud_id, url: site.url }, projects: [], linked: scope?.linked ?? "key_only" }
        : null;

  const toggle = (p: JiraProject) => {
    const b = base();
    if (!b) return;
    const projects = chosen.has(p.id)
      ? b.projects.filter((x) => x.id !== p.id)
      : [...b.projects, { id: p.id, key: p.key }];
    onChange(tidyJira({ ...b, projects }));
  };
  const setNarrow = (narrow_jql: string) => {
    const b = base();
    if (b) onChange({ ...b, narrow_jql });
  };

  return (
    <>
      {otherSite && (
        <Alert type="critical" title="This profile is for another Jira site">
          It includes projects on {scope.site.url}, and Gatehouse is signed in to {site.url}. Claude's Jira calls are
          refused until they match. Ticking a project here replaces the old site's projects.
        </Alert>
      )}
      <section aria-label="Jira projects" className="gh-jbox">
        <div className="gh-jbox-top">
          <span className="gh-secondary">{(site?.url ?? j.site_url).replace(/^https?:\/\//, "")}</span>
          <label className="gh-search">
            <SearchIcon width={20} height={20} aria-hidden="true" />
            <input
              type="search"
              placeholder="Filter projects"
              aria-label="Filter projects"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
            />
          </label>
        </div>

        <div className="gh-jbox-narrow">
          <label className="gh-jbox-label" htmlFor="jnarrow">
            Narrow with a search
          </label>
          <div className="gh-jbox-field">
            <input
              id="jnarrow"
              className="gh-jira-input gh-mono"
              placeholder='For example: status != Done AND component in ("Matrix 2.0", Calls)'
              maxLength={1000}
              disabled={frozen || !site}
              value={scope?.narrow_jql ?? ""}
              onChange={(e) => setNarrow(e.target.value)}
            />
            <span className="gh-secondary gh-small">
              Optional. Only narrows: it can never reach outside the ticked projects.
            </span>
          </div>
          <span className="gh-jbox-label">Linked issues elsewhere</span>
          <span className="gh-jbox-locked">
            <LockIcon width={16} height={16} aria-hidden="true" />
            {scope?.linked === "hide"
              ? "Hidden. Claude doesn't see that they exist."
              : "Key only. Claude never sees their content."}
          </span>
        </div>

        <div className="gh-jtable" role="table" aria-label="Projects">
          <div className="gh-jrow gh-jrow--head" role="row">
            <span role="columnheader">
              <span className="gh-visually-hidden">Included</span>
            </span>
            <span role="columnheader">Key</span>
            <span role="columnheader">Project</span>
            <span role="columnheader">Type</span>
            <span role="columnheader" className="gh-jnum">
              Issues
            </span>
            <span role="columnheader" className="gh-jcenter" title="Applies to every profile">
              Outsiders write here
            </span>
          </div>
          {error && (
            <div className="gh-jrow gh-jrow--status" role="row">
              <span role="cell">
                Couldn't load the projects: {error}{" "}
                <button type="button" className="gh-link" onClick={() => setReload((n) => n + 1)}>
                  Try again
                </button>
              </span>
            </div>
          )}
          {!error && projects === null && (
            <div className="gh-jrow gh-jrow--status" role="row">
              <span role="cell">Loading projects…</span>
            </div>
          )}
          {projects !== null && shown.length === 0 && (
            <div className="gh-jrow gh-jrow--status" role="row">
              <span role="cell">{filter ? "No projects match." : "No projects on this site."}</span>
            </div>
          )}
          {shown.map((p) => {
            const on = chosen.has(p.id);
            const f = flags[p.id];
            const marked = marks[p.id] ?? !!f?.marked;
            const w = why(p, f, marked);
            const lockedBy = p.type_key === "service_desk" ? "service_desk" : f?.locked;
            return (
              <div key={p.id} className={on ? "gh-jrow gh-jrow--on" : "gh-jrow"} role="row">
                <span role="cell">
                  <button
                    type="button"
                    role="checkbox"
                    className="gh-check-hit"
                    aria-checked={on}
                    aria-label={`${p.key} ${p.name}`}
                    disabled={frozen}
                    onClick={() => toggle(p)}
                  >
                    <span className={`gh-check gh-check--${on ? "included" : "off"}`}>
                      {on && <CheckIcon width={14} height={14} />}
                    </span>
                  </button>
                </span>
                <span role="cell">
                  <span className="gh-keypill">{p.key}</span>
                </span>
                <span role="cell" className="gh-jproject">
                  <span className="gh-jname">
                    {p.name}
                    {on !== was.has(p.id) && <span className="gh-tag gh-tag--accent">Changed</span>}
                  </span>
                  <span className={w.flagged ? "gh-jwhy gh-text-critical" : "gh-jwhy"}>{w.text}</span>
                </span>
                <span role="cell" className="gh-secondary">
                  {TYPES[p.type_key] ?? p.type_key}
                </span>
                <span role="cell" className="gh-jnum gh-secondary">
                  {p.issue_count !== null ? p.issue_count.toLocaleString("en-GB") : "–"}
                </span>
                <span role="cell" className="gh-jcenter">
                  {lockedBy ? (
                    <span
                      className="gh-cap-fixed gh-cap-fixed--critical"
                      title={
                        lockedBy === "service_desk"
                          ? "Service desks always count: customers write here"
                          : "Detected from recent authors. Locked so it can't be switched off by mistake."
                      }
                    >
                      <LockIcon width={16} height={16} aria-hidden="true" />
                      Always
                    </span>
                  ) : (
                    <span title="Applies to every profile">
                      <ToggleInput
                        aria-label={`Outsiders write in ${p.key}`}
                        checked={marked}
                        disabled={frozen}
                        onChange={(e) => onMark(p.id, e.target.checked)}
                      />
                    </span>
                  )}
                </span>
              </div>
            );
          })}
        </div>
      </section>
    </>
  );
}
