// The profile editor's Jira tab (Jira handoff 2.2): tick projects on the
// signed-in site; optionally narrow with JQL; choose what Claude sees of
// linked issues elsewhere. The core checks all of it again on save.
import { useEffect, useMemo, useState } from "react";
import { Alert, Badge, Button } from "@vector-im/compound-web";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";
import LockIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock";

import { jiraProjects, type JiraProject, type JiraScope, type JiraSite, type Status } from "./api";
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
  return {
    site: { cloud_id: j.site.cloud_id, url: j.site.url },
    projects: j.projects.map((p) => ({ id: p.id, key: p.key })),
    ...(narrow ? { narrow_jql: j.narrow_jql } : {}),
    linked: j.linked,
  };
}

/** The left-hand pane: sign-in, or the site's projects to tick. */
export function JiraProjectsPane({
  status,
  scope,
  onChange,
  frozen,
}: {
  status: Status | null;
  scope: JiraScope | undefined;
  onChange: (s: JiraScope | undefined) => void;
  frozen: boolean;
}) {
  const j = status?.jira;
  const siteUrl = j?.state === "signed_in" ? j.site_url : null;
  const [site, setSite] = useState<JiraSite | null>(null);
  const [projects, setProjects] = useState<JiraProject[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [reload, setReload] = useState(0);

  useEffect(() => {
    if (!siteUrl) return;
    let live = true;
    setError(null);
    setProjects(null);
    jiraProjects()
      .then((r) => {
        if (!live) return;
        setSite(r.site);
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
      <div className="gh-editor-tree">
        <Alert type="info" title="Jira isn't set up in this build">
          This copy of Gatehouse was built without an Atlassian client ID.
        </Alert>
      </div>
    );
  if (j.state !== "signed_in")
    return (
      <div className="gh-editor-tree">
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
      </div>
    );

  const otherSite = scope && site && scope.site.cloud_id !== site.cloud_id;
  const chosen = new Set(otherSite ? [] : (scope?.projects.map((p) => p.id) ?? []));

  const toggle = (p: JiraProject) => {
    if (!site) return;
    const base: JiraScope =
      scope && !otherSite
        ? scope
        : { site: { cloud_id: site.cloud_id, url: site.url }, projects: [], linked: scope?.linked ?? "key_only" };
    const projects = chosen.has(p.id)
      ? base.projects.filter((x) => x.id !== p.id)
      : [...base.projects, { id: p.id, key: p.key }];
    onChange(tidyJira({ ...base, projects }));
  };

  return (
    <div className="gh-editor-tree">
      {otherSite && (
        <Alert type="critical" title="This profile is for another Jira site">
          It includes projects on {scope.site.url}, and Gatehouse is signed in to {site.url}. Claude's Jira calls are
          refused until they match. Ticking a project here replaces the old site's projects.
        </Alert>
      )}
      <section aria-label="Jira projects" className="gh-tree">
        <div className="gh-tree-head">
          <span className="gh-secondary gh-small">{site ? site.url : j.site_url}</span>
          <input
            className="gh-jira-input gh-jira-filter"
            type="search"
            placeholder="Filter projects"
            aria-label="Filter projects"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
          />
        </div>
        <div className="gh-tree-colhead">
          <span className="gh-tree-colhead-name">PROJECT</span>
        </div>
        <ul className="gh-tree-list">
          {error && (
            <li className="gh-tree-row gh-tree-status">
              <span className="gh-tree-meta">Couldn't load the projects: {error}</span>
              <Button kind="tertiary" size="md" onClick={() => setReload((n) => n + 1)}>
                Try again
              </Button>
            </li>
          )}
          {!error && projects === null && (
            <li className="gh-tree-row gh-tree-status">
              <span className="gh-tree-meta">Loading projects…</span>
            </li>
          )}
          {projects !== null && shown.length === 0 && (
            <li className="gh-tree-row gh-tree-status">
              <span className="gh-tree-meta">
                {projects.length === 0 ? "You can't see any projects on this site." : "No project matches."}
              </span>
            </li>
          )}
          {shown.map((p) => {
            const on = chosen.has(p.id);
            return (
              <li key={p.id} className="gh-tree-row">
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
                <span className="gh-jira-key gh-mono">{p.key}</span>
                <span className="gh-tree-name">{p.name}</span>
                {p.type_key === "service_desk" && (
                  <Badge kind="red">
                    Customers write here
                  </Badge>
                )}
                <span className="gh-tree-meta">
                  {TYPES[p.type_key] ?? p.type_key}
                  {p.issue_count !== null && ` · ${p.issue_count.toLocaleString("en-GB")} issues`}
                </span>
              </li>
            );
          })}
        </ul>
        <div className="gh-tree-foot">
          <LockIcon width={16} height={16} />
          <span>Browsing as you. Issues in projects that aren't ticked are refused.</span>
        </div>
      </section>
    </div>
  );
}

/** The side cards: access, narrowing and linked issues. */
export function JiraSide({
  scope,
  onChange,
  frozen,
}: {
  scope: JiraScope | undefined;
  onChange: (s: JiraScope | undefined) => void;
  frozen: boolean;
}) {
  const projects = scope?.projects ?? [];
  const set = (patch: Partial<JiraScope>) => scope && onChange(tidyJira({ ...scope, ...patch }));
  return (
    <>
      <section className="gh-card" aria-labelledby="jacc-h">
        <div className="gh-card-head">
          <h2 id="jacc-h" className="gh-h2">
            Access
          </h2>
          <Badge kind="green">Read-only</Badge>
        </div>
        <p className="gh-secondary gh-small">
          Claude can search and read issues and their comments in these projects, custom fields included. It can't
          change anything in Jira, and it never sees attachments, only their names.
        </p>
      </section>

      <section className="gh-card" aria-labelledby="jproj-h">
        <h2 id="jproj-h" className="gh-h2">
          Projects <span className="gh-secondary gh-small">({projects.length})</span>
        </h2>
        {projects.length === 0 ? (
          <p className="gh-secondary gh-small">None yet. Tick projects in the list.</p>
        ) : (
          <ul className="gh-rules">
            {projects.map((p) => (
              <li key={p.id}>
                <span className="gh-rule-sign gh-rule-sign--include" aria-label="Include">
                  +
                </span>
                <span className="gh-rule-path gh-mono">{p.key}</span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="gh-card" aria-labelledby="jnarrow-h">
        <h2 id="jnarrow-h" className="gh-h2">
          Narrow with a search
        </h2>
        <input
          className="gh-jira-input gh-mono"
          aria-labelledby="jnarrow-h"
          placeholder='For example: status != Done AND labels = "claude"'
          maxLength={1000}
          disabled={frozen || !scope}
          value={scope?.narrow_jql ?? ""}
          onChange={(e) => set({ narrow_jql: e.target.value })}
        />
        <p className="gh-secondary gh-small">
          Optional JQL, applied inside the ticked projects to searches and to single issues. It can only leave issues
          out.
        </p>
        <p className="gh-inline-note">
          <InfoIcon width={16} height={16} />
          <span>
            Labels and fields aren't access controls: anyone who can edit an issue can change them, and so move it in or
            out of this search.
          </span>
        </p>
      </section>

      <section className="gh-card" aria-labelledby="jlinked-h">
        <h2 id="jlinked-h" className="gh-h2">
          Linked issues in other projects
        </h2>
        <div role="group" aria-labelledby="jlinked-h" className="gh-pills">
          {(
            [
              ["key_only", "Show the key only"],
              ["hide", "Hide them"],
            ] as const
          ).map(([value, label]) => (
            <button
              key={value}
              type="button"
              className="gh-pill"
              aria-pressed={(scope?.linked ?? "key_only") === value}
              disabled={frozen || !scope}
              onClick={() => set({ linked: value })}
            >
              {label}
            </button>
          ))}
        </div>
        <p className="gh-secondary gh-small">
          Links, parents and sub-tasks in projects outside this profile. Keys mentioned in text are left as written.
        </p>
      </section>
    </>
  );
}
