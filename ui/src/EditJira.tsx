// Edit Jira access (rework handoff 4.2), on the Drive pattern: what Claude
// can do, what it can reach, and the same save bar.
import { useCallback, useEffect, useState } from "react";
import { Alert } from "@vector-im/compound-web";
import ChevronLeftIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-left";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";

import {
  jiraMarkOutsiders,
  jiraProjectFlags,
  saveProfile,
  type JiraFlags,
  type JiraScope,
  type JiraSite,
  type Profile,
  type Status,
} from "./api";
import { JiraProjectsPane, tidyJira } from "./JiraEditor";
import { SaveBar, useDraftRating, type Chip } from "./SaveBar";
import { YesNo } from "./Trifecta";

function chipsFor(saved: JiraScope | undefined, draft: JiraScope | undefined): Chip[] {
  const a = new Map((saved?.projects ?? []).map((p) => [p.id, p.key]));
  const b = new Map((draft?.projects ?? []).map((p) => [p.id, p.key]));
  const chips: Chip[] = [];
  for (const [id, key] of b) if (!a.has(id)) chips.push({ kind: "add", label: key });
  for (const [id, key] of a) if (!b.has(id)) chips.push({ kind: "removed", label: key });
  const [na, nb] = [saved?.narrow_jql ?? "", draft?.narrow_jql ?? ""];
  if (na.trim() !== nb.trim())
    chips.push(nb.trim() ? { kind: "add", label: na.trim() ? "Narrowing changed" : "Narrowing search" } : { kind: "removed", label: "Narrowing search" });
  if (saved && draft && saved.linked !== draft.linked)
    chips.push({ kind: "add", label: draft.linked === "hide" ? "Hide linked issues" : "Linked issues: key only" });
  return chips;
}

export function EditJira({
  profile,
  status,
  locked,
  onBack,
  onDirty,
  onSaved,
}: {
  profile: Profile;
  status: Status | null;
  locked: boolean;
  onBack: () => void;
  onDirty: (dirty: boolean) => void;
  onSaved: (p: Profile) => void;
}) {
  const saved = tidyJira(profile.services.jira);
  const [draft, setDraft] = useState<JiraScope | undefined>(saved);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [site, setSite] = useState<JiraSite | null>(null);
  const [flags, setFlags] = useState<Record<string, JiraFlags>>({});
  const live = status?.session?.profile_id === profile.id;
  const frozen = locked || !!profile.archived;
  const chips = chipsFor(saved, draft);
  const dirty = chips.length > 0;
  useEffect(() => onDirty(dirty), [dirty, onDirty]);
  const before = useDraftRating(profile.services);
  const draftServices = { ...profile.services, jira: draft };
  if (!draft) delete draftServices.jira;
  const after = useDraftRating(draftServices);

  // Flags are known once projects are sampled, which rating does: fetch
  // them again whenever a rating comes back.
  const loadFlags = useCallback(
    (cloudId: string, ids: string[]) => jiraProjectFlags(cloudId, ids).then(setFlags, () => {}),
    [],
  );
  const [ids, setIds] = useState<string[]>([]);
  useEffect(() => {
    if (site) void loadFlags(site.cloud_id, ids);
  }, [site, ids, after, loadFlags]);

  const mark = async (projectId: string, marked: boolean) => {
    if (!site) return;
    try {
      const f = await jiraMarkOutsiders(site.cloud_id, projectId, marked);
      setFlags((x) => ({ ...x, [projectId]: f }));
    } catch (e) {
      setError(String(e));
    }
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const services = { ...profile.services, jira: draft };
      if (!draft) delete services.jira;
      const p = await saveProfile({ ...profile, services });
      onDirty(false);
      onSaved(p);
      setDraft(tidyJira(p.services.jira));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const set = (patch: Partial<JiraScope>) => draft && setDraft(tidyJira({ ...draft, ...patch }));

  return (
    <div className="gh-editscreen">
      <button type="button" className="gh-back" onClick={onBack}>
        <ChevronLeftIcon width={20} height={20} aria-hidden="true" />
        {profile.name}
      </button>
      <h1 className="gh-ppage-name">Edit Jira access</h1>
      <p className="gh-ppage-sub">
        {profile.name}, version {profile.version}. Nothing changes for Claude until you save.
      </p>
      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}

      <section className="gh-edit-section" aria-labelledby="jcan-do-h">
        <h2 id="jcan-do-h" className="gh-h3">
          What Claude can do
        </h2>
        <div className="gh-cando gh-cando--edit">
          <span className="gh-cando-item">
            <YesNo yes />
            Read issues and comments
          </span>
          <span className="gh-cando-item gh-cando-item--no" title="Coming in a later version">
            <YesNo yes={false} />
            Add comments <span className="gh-secondary gh-small">(not available yet)</span>
          </span>
        </div>
        <p className="gh-secondary gh-small">
          Custom fields included. Attachments by name only. Never: create, edit, move, assign or delete issues.
        </p>
      </section>

      <section className="gh-edit-section" aria-labelledby="jcan-reach-h">
        <h2 id="jcan-reach-h" className="gh-h3">
          What Claude can reach
        </h2>
        <p className="gh-secondary">
          Tick the projects Claude can search and read. Issues in any other project are refused.
        </p>
        <JiraProjectsPane
          status={status}
          scope={draft}
          frozen={frozen}
          flags={flags}
          onMark={(id, m) => void mark(id, m)}
          onSite={setSite}
          onChange={setDraft}
          onProjects={(ps) => setIds(ps.map((p) => p.id))}
        />

        <h3 className="gh-h4" id="jnarrow-h">
          Narrow with a search
        </h3>
        <input
          className="gh-jira-input gh-mono"
          aria-labelledby="jnarrow-h"
          placeholder='For example: status != Done AND labels = "claude"'
          maxLength={1000}
          disabled={frozen || !draft}
          value={draft?.narrow_jql ?? ""}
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

        <h3 className="gh-h4" id="jlinked-h">
          Linked issues elsewhere
        </h3>
        <div role="group" aria-labelledby="jlinked-h" className="gh-pills">
          {(
            [
              ["key_only", "Key only"],
              ["hide", "Hidden"],
            ] as const
          ).map(([value, label]) => (
            <button
              key={value}
              type="button"
              className="gh-pill"
              aria-pressed={(draft?.linked ?? "key_only") === value}
              disabled={frozen || !draft}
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

      <SaveBar
        chips={chips}
        before={before}
        after={after}
        live={live}
        profileName={profile.name}
        version={profile.version}
        busy={busy || frozen}
        onSave={() => void save()}
        onDiscard={() => setDraft(saved)}
      />
    </div>
  );
}
