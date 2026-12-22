// "What Claude can do, project by project" on the Jira edit screen (Jira
// write handoff 1.1): the site and a filter, the narrowing strip, then the
// project table with Read, Comment, Labels and Create. Writing needs
// reading: unticking Read clears the row. Outsider marks are global (per
// project, every profile) and wait for Save like the rest. The core checks
// it all again on save.
import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, Button, ToggleInput } from "@vector-im/compound-web";
import CheckIcon from "@vector-im/compound-design-tokens/assets/web/icons/check";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";
import LockIcon from "@vector-im/compound-design-tokens/assets/web/icons/lock";
import SearchIcon from "@vector-im/compound-design-tokens/assets/web/icons/search";

import {
  jiraProjects,
  type JiraAccess,
  type JiraFlags,
  type JiraProject,
  type JiraProjectRef,
  type JiraScope,
  type JiraSite,
  type Status,
} from "./api";
import { startJiraSignIn } from "./JiraAccount";

const TYPES: Record<string, string> = {
  software: "Software",
  service_desk: "Service desk",
  business: "Business",
  product_discovery: "Product discovery",
};

/** A new scope's "how writing works" (Jira write handoff 1.2). */
export const NEW_ACCESS: JiraAccess = {
  create: { types: ["Task", "Bug"], max_per_session: 5 },
  ask: true,
  with_approval: { assign_new: true, reassign: false, mention: true, link: true, parent: false, fields: false },
};

/** The core's default, for scopes saved before writing was per project. */
const CORE_ACCESS: JiraAccess = {
  create: { types: ["Task", "Bug"], max_per_session: 5 },
  ask: true,
  with_approval: { assign_new: false, reassign: false, mention: false, link: false, parent: false, fields: false },
};

/** A project as the core stores it: write ticks only when on. */
const tidyProject = (p: JiraProjectRef): JiraProjectRef => ({
  id: p.id,
  key: p.key,
  ...(p.comment ? { comment: true } : {}),
  ...(p.labels ? { labels: true } : {}),
  ...(p.create ? { create: true } : {}),
});

/**
 * The same scope in the core's shape and field order, or `undefined` for one
 * with nothing in it (the core drops those), so drafts compare by JSON.
 */
export function tidyJira(j: JiraScope | undefined): JiraScope | undefined {
  if (!j) return undefined;
  const narrow = (j.narrow_jql ?? "").trim();
  if (j.projects.length === 0 && !narrow) return undefined;
  const a = { ...CORE_ACCESS, ...j.access };
  const labels = a.labels ?? [];
  const w = { ...CORE_ACCESS.with_approval, ...a.with_approval };
  return {
    site: { cloud_id: j.site.cloud_id, url: j.site.url },
    projects: j.projects.map(tidyProject),
    ...(narrow ? { narrow_jql: j.narrow_jql } : {}),
    linked: j.linked,
    access: {
      ...(labels.length ? { labels } : {}),
      create: { types: a.create.types, max_per_session: a.create.max_per_session },
      ask: a.ask,
      with_approval: {
        assign_new: w.assign_new,
        reassign: w.reassign,
        mention: w.mention,
        link: w.link,
        parent: w.parent,
        fields: w.fields,
      },
    },
  };
}

/** Whether JQL could mention the labels field: the core's check, loosely. */
export const mentionsLabels = (jql: string | undefined): boolean => /\blabels\b/i.test(jql ?? "");

/** Why a project is or isn't flagged, for its row: after its type. */
function why(p: JiraProject, f: JiraFlags | undefined, marked: boolean): { text: string; flagged: boolean } {
  if (p.type_key === "service_desk" || f?.locked === "service_desk")
    return { text: "customers raise issues here", flagged: true };
  if (f?.locked === "detected")
    return { text: `detected: ${f.reasons[0] ?? "outsiders among recent authors"}`, flagged: true };
  if (marked) return { text: "outsiders: marked by you", flagged: true };
  if (f?.sampled_at) return { text: "colleagues only", flagged: false };
  return { text: "not checked yet", flagged: false };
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
  const refs = new Map((otherSite ? [] : (scope?.projects ?? [])).map((p) => [p.id, p]));
  const was = new Map((saved?.projects ?? []).map((p) => [p.id, tidyProject(p)]));
  const base = (): JiraScope | null =>
    scope && !otherSite
      ? scope
      : site
        ? {
            site: { cloud_id: site.cloud_id, url: site.url },
            projects: [],
            linked: scope?.linked ?? "key_only",
            access: scope?.access ?? NEW_ACCESS,
          }
        : null;

  /** Read on or off. Off clears the row's write ticks with it. */
  const toggle = (p: JiraProject) => {
    const b = base();
    if (!b) return;
    const projects = refs.has(p.id)
      ? b.projects.filter((x) => x.id !== p.id)
      : [...b.projects, { id: p.id, key: p.key }];
    onChange(tidyJira({ ...b, projects }));
  };
  const setWrite = (p: JiraProject, what: "comment" | "labels" | "create", on: boolean) => {
    const b = base();
    if (!b) return;
    onChange(tidyJira({ ...b, projects: b.projects.map((x) => (x.id === p.id ? { ...x, [what]: on } : x)) }));
  };
  const labelsBlocked = mentionsLabels(scope?.narrow_jql);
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
            Narrow reading with a search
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
            <span role="columnheader" className="gh-jcenter">
              Read
            </span>
            <span role="columnheader" className="gh-jcenter">
              Comment
            </span>
            <span role="columnheader" className="gh-jcenter">
              Labels
            </span>
            <span role="columnheader" className="gh-jcenter">
              Create
            </span>
            <span role="columnheader" className="gh-jcenter" title="Applies to every profile">
              Outsiders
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
            const ref = refs.get(p.id);
            const on = !!ref;
            const desk = p.type_key === "service_desk";
            const before = was.get(p.id);
            const changed = JSON.stringify(ref ? tidyProject(ref) : null) !== JSON.stringify(before ?? null);
            const tick = (what: "comment" | "labels" | "create", label: string) => {
              const checked = !!ref?.[what];
              const blocked = what === "labels" && labelsBlocked && !checked;
              if (what === "create" && desk)
                return (
                  <span
                    className="gh-jlocked"
                    title="New issues in a service desk would reach customers."
                    aria-label={`${label} in ${p.key}: never in a service desk`}
                  >
                    <LockIcon width={16} height={16} aria-hidden="true" />
                  </span>
                );
              return (
                <button
                  type="button"
                  role="checkbox"
                  className="gh-check-hit"
                  aria-checked={checked}
                  aria-label={`${label} in ${p.key}`}
                  title={
                    !on
                      ? "Writing needs reading: tick Read first"
                      : blocked
                        ? "Unavailable while the narrowing search uses labels"
                        : what === "comment" && desk
                          ? "Internal notes only: customers never see them"
                          : undefined
                  }
                  disabled={frozen || !on || blocked}
                  onClick={() => setWrite(p, what, !checked)}
                >
                  <span className={`gh-check gh-check--${checked ? "included" : on ? "off" : "unavailable"}`}>
                    {checked && <CheckIcon width={14} height={14} />}
                  </span>
                </button>
              );
            };
            const f = flags[p.id];
            const marked = marks[p.id] ?? !!f?.marked;
            const w = why(p, f, marked);
            const lockedBy = p.type_key === "service_desk" ? "service_desk" : f?.locked;
            return (
              <div key={p.id} className={on ? "gh-jrow gh-jrow--on" : "gh-jrow"} role="row">
                <span role="cell">
                  <span className="gh-keypill">{p.key}</span>
                </span>
                <span role="cell" className="gh-jproject">
                  <span className="gh-jname">
                    {p.name}
                    {changed && <span className="gh-tag gh-tag--accent">Changed</span>}
                  </span>
                  <span className={w.flagged ? "gh-jwhy gh-text-critical" : "gh-jwhy"}>
                    {TYPES[p.type_key] ?? p.type_key} · {w.text}
                  </span>
                </span>
                <span role="cell" className="gh-jcenter">
                  <button
                    type="button"
                    role="checkbox"
                    className="gh-check-hit"
                    aria-checked={on}
                    aria-label={`Read ${p.key} ${p.name}`}
                    disabled={frozen}
                    onClick={() => toggle(p)}
                  >
                    <span className={`gh-check gh-check--${on ? "included" : "off"}`}>
                      {on && <CheckIcon width={14} height={14} />}
                    </span>
                  </button>
                </span>
                <span role="cell" className="gh-jcenter">
                  {tick("comment", "Comment")}
                </span>
                <span role="cell" className="gh-jcenter">
                  {tick("labels", "Labels")}
                </span>
                <span role="cell" className="gh-jcenter">
                  {tick("create", "Create")}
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
        <p className="gh-jbox-foot gh-secondary gh-small">
          <InfoIcon width={16} height={16} aria-hidden="true" />
          Writing to a project where outsiders write counts as a way out. Service desks can't be written to except as
          internal notes. They never get new issues, and their tickets are never reassigned.
        </p>
      </section>
    </>
  );
}
