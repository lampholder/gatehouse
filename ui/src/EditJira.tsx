// Edit Jira access (Jira write handoff 1): what Claude can do, project by
// project, then how writing works, and the same save bar. Outsider marks
// apply to every profile, so they're saved with the rest but stored
// globally.
import { useCallback, useEffect, useState } from "react";
import { Alert, Button } from "@vector-im/compound-web";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";

import {
  jiraColleagueGroup,
  jiraMarkOutsiders,
  jiraProjectFlags,
  jiraSignIn,
  saveProfile,
  type ColleagueGroup,
  type JiraAccess,
  type JiraFlags,
  type JiraProject,
  type JiraProjectRef,
  type JiraScope,
  type JiraSite,
  type Profile,
  type Services,
  type Status,
  type WithApproval,
} from "./api";
import { CapList, CapRow, EditHeader, locked, switchControl } from "./EditParts";
import { JiraProjectsPane, NEW_ACCESS, mentionsLabels, tidyJira } from "./JiraEditor";
import { SaveBar, useDraftRating, type Chip } from "./SaveBar";

/** The approval-only options, in the handoff's order and words. */
const OPTIONS: { key: keyof WithApproval; name: string; desc: string; colleagues?: boolean; chip: string }[] = [
  {
    key: "assign_new",
    name: "Assign new issues",
    desc: "To colleagues only. They get notified.",
    colleagues: true,
    chip: "Assign new issues",
  },
  {
    key: "reassign",
    name: "Reassign existing issues",
    desc: "In projects where Claude can comment, to colleagues only. Never in service desks. The card shows who has it now; both get notified.",
    colleagues: true,
    chip: "Reassign",
  },
  {
    key: "mention",
    name: "@mention people",
    desc: "Colleagues only, in new issues and comments. Each one gets notified.",
    colleagues: true,
    chip: "@mentions",
  },
  {
    key: "link",
    name: "Link issues",
    desc: "Relates to, blocks, duplicates. Only to issues Claude can read; the link shows on both.",
    chip: "Link issues",
  },
  { key: "parent", name: "Set a parent", desc: "Put a new issue under an epic in a project Claude can create in.", chip: "Set a parent" },
  {
    key: "fields",
    name: "Set priority, components, fix version and due date",
    desc: "On new issues only.",
    chip: "Set fields",
  },
];

const WRITES: { key: "comment" | "labels" | "create"; label: string }[] = [
  { key: "comment", label: "Comment" },
  { key: "labels", label: "Labels" },
  { key: "create", label: "Create" },
];

function chipsFor(
  saved: JiraScope | undefined,
  draft: JiraScope | undefined,
  marks: Record<string, boolean>,
  keyOf: (id: string) => string,
): Chip[] {
  const a = new Map((saved?.projects ?? []).map((p) => [p.id, p]));
  const b = new Map((draft?.projects ?? []).map((p) => [p.id, p]));
  const chips: Chip[] = [];
  const ticks = (p: JiraProjectRef | undefined) => ({
    read: !!p,
    comment: !!p?.comment,
    labels: !!p?.labels,
    create: !!p?.create,
  });
  for (const id of new Set([...a.keys(), ...b.keys()])) {
    const [x, y] = [ticks(a.get(id)), ticks(b.get(id))];
    const key = b.get(id)?.key ?? a.get(id)?.key ?? keyOf(id);
    if (x.read !== y.read) chips.push({ kind: y.read ? "add" : "removed", label: `Read ${key}` });
    for (const w of WRITES)
      if (x[w.key] !== y[w.key]) chips.push({ kind: y[w.key] ? "add" : "removed", label: `${w.label} ${key}` });
  }
  const [na, nb] = [(saved?.narrow_jql ?? "").trim(), (draft?.narrow_jql ?? "").trim()];
  if (na !== nb)
    chips.push(
      nb ? { kind: "add", label: na ? "Narrowing changed" : "Narrowing search" } : { kind: "removed", label: "Narrowing search" },
    );
  if (saved && draft) {
    const [x, y] = [saved.access, draft.access];
    if ((x.labels ?? []).join() !== (y.labels ?? []).join()) chips.push({ kind: "add", label: "Labels changed" });
    if (x.create.types.join() !== y.create.types.join()) chips.push({ kind: "add", label: "Issue types changed" });
    if (x.create.max_per_session !== y.create.max_per_session)
      chips.push({ kind: "add", label: `At most ${y.create.max_per_session} per session` });
    if (x.ask !== y.ask) chips.push({ kind: y.ask ? "add" : "removed", label: "Ask before writing on" });
    for (const o of OPTIONS)
      if (x.with_approval[o.key] !== y.with_approval[o.key])
        chips.push({ kind: y.with_approval[o.key] ? "add" : "removed", label: o.chip });
  }
  for (const [id, on] of Object.entries(marks))
    chips.push({ kind: on ? "add" : "removed", label: `Outsiders: ${keyOf(id)}` });
  return chips;
}

/** Removable chips and an input: labels (no spaces; a space, Enter or a
 * comma ends one) or issue types (Enter or a comma ends one). */
function ChipInput({
  values,
  disabled,
  onChange,
  placeholder,
  spaces = false,
  mono = false,
}: {
  values: string[];
  disabled: boolean;
  onChange: (l: string[]) => void;
  placeholder: string;
  spaces?: boolean;
  mono?: boolean;
}) {
  const [text, setText] = useState("");
  const add = () => {
    const l = text.trim().replace(/,$/, "").trim();
    if (l && !values.some((v) => v.toLowerCase() === l.toLowerCase())) onChange([...values, l]);
    setText("");
  };
  return (
    <div className={mono ? "gh-labelinput" : "gh-labelinput gh-labelinput--plain"}>
      {values.map((l) => (
        <span key={l} className="gh-labelchip">
          {l}
          <button
            type="button"
            aria-label={`Remove ${l}`}
            disabled={disabled}
            onClick={() => onChange(values.filter((x) => x !== l))}
          >
            <CloseIcon width={14} height={14} />
          </button>
        </span>
      ))}
      <input
        aria-label={placeholder}
        placeholder={placeholder}
        maxLength={spaces ? 60 : 255}
        disabled={disabled}
        value={text}
        onChange={(e) => setText(spaces ? e.target.value : e.target.value.replace(/\s/g, ""))}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === "," || (!spaces && e.key === " ")) {
            e.preventDefault();
            add();
          } else if (e.key === "Backspace" && !text && values.length) {
            onChange(values.slice(0, -1));
          }
        }}
        onBlur={add}
      />
    </div>
  );
}

export function EditJira({
  profile,
  status,
  locked: lockedProfiles,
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
  /** Unsaved outsider marks, by project id: only ones that differ. */
  const [marks, setMarks] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [site, setSite] = useState<JiraSite | null>(null);
  const [all, setAll] = useState<JiraProject[]>([]);
  const [flags, setFlags] = useState<Record<string, JiraFlags>>({});
  const [group, setGroup] = useState<ColleagueGroup | null>(null);
  useEffect(() => {
    jiraColleagueGroup().then(setGroup, () => {});
  }, []);
  const live = status?.session?.profile_id === profile.id;
  const frozen = lockedProfiles || !!profile.archived;
  const keyOf = (id: string) => all.find((p) => p.id === id)?.key ?? id;
  const chips = chipsFor(saved, draft, marks, keyOf);
  const dirty = chips.length > 0;
  useEffect(() => onDirty(dirty), [dirty, onDirty]);

  const servicesWith = (j: JiraScope | undefined): Services => {
    const s: Services = { ...profile.services, jira: j };
    if (!j) delete s.jira;
    return s;
  };
  const before = useDraftRating(profile.services);
  const after = useDraftRating(servicesWith(draft), marks);

  // Flags are known once projects are sampled, which rating does: fetch
  // them again whenever a rating comes back.
  const loadFlags = useCallback(
    (cloudId: string, ids: string[]) => jiraProjectFlags(cloudId, ids).then(setFlags, () => {}),
    [],
  );
  useEffect(() => {
    if (site && all.length) void loadFlags(site.cloud_id, all.map((p) => p.id));
  }, [site, all, after, loadFlags]);

  const mark = (id: string, on: boolean) =>
    setMarks((m) => {
      const next = { ...m };
      if (on === !!flags[id]?.marked) delete next[id];
      else next[id] = on;
      return next;
    });

  const save = async () => {
    if (!site && Object.keys(marks).length) return;
    setBusy(true);
    setError(null);
    const applied: [string, boolean][] = [];
    try {
      // Marks first, so the core rates the profile with them; undone if
      // the profile then can't be saved.
      for (const [id, on] of Object.entries(marks)) {
        await jiraMarkOutsiders(site!.cloud_id, id, on);
        applied.push([id, on]);
      }
      const p = await saveProfile({ ...profile, services: servicesWith(draft) });
      setMarks({});
      onDirty(false);
      onSaved(p);
      setDraft(tidyJira(p.services.jira));
    } catch (e) {
      for (const [id, on] of applied) await jiraMarkOutsiders(site!.cloud_id, id, !on).catch(() => {});
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const access: JiraAccess = draft?.access ?? NEW_ACCESS;
  const setAccess = (patch: Partial<JiraAccess>) =>
    draft && setDraft(tidyJira({ ...draft, access: { ...draft.access, ...patch } }));
  const setOption = (key: keyof WithApproval, on: boolean) =>
    setAccess({ with_approval: { ...access.with_approval, [key]: on } });
  const labelsBlocked = mentionsLabels(draft?.narrow_jql);
  const projects = draft?.projects ?? [];
  const writes = projects.some((p) => p.comment || p.labels || p.create);
  const j = status?.jira;
  const needsWrite = writes && j?.state === "signed_in" && !j.can_write;
  // Write access without the service desk scope: notes there will fail.
  const noNotes = j?.state === "signed_in" && j.can_write && !j.can_note;
  const noGroup = !group || (draft && group.cloud_id !== draft.site.cloud_id);
  const usesLabels = projects.some((p) => p.labels);
  const max = access.create.max_per_session;

  return (
    <div className="gh-editscreen">
      <EditHeader title="Edit Jira access" profile={profile} onBack={onBack} />
      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}

      <section className="gh-edit-section" aria-labelledby="jcan-do-h">
        <div className="gh-section-title">
          <h2 id="jcan-do-h" className="gh-h3">
            What Claude can do, project by project
          </h2>
          <p className="gh-secondary">Projects are the boundary. Writing needs reading.</p>
        </div>
        <JiraProjectsPane
          status={status}
          scope={draft}
          saved={saved}
          frozen={frozen}
          flags={flags}
          marks={marks}
          onMark={mark}
          onSite={setSite}
          onProjects={setAll}
          onChange={setDraft}
        />
        {needsWrite && (
          <Alert type="info" title="Gatehouse needs permission to change Jira">
            <div className="gh-alert-body">
              <span>It signed in to read only. Writes are refused until you sign in again and allow changes.</span>
              <Button kind="secondary" size="md" onClick={() => void jiraSignIn(true).catch(() => {})}>
                Give permission
              </Button>
            </div>
          </Alert>
        )}
      </section>

      <section className="gh-edit-section" aria-labelledby="jhow-h">
        <h2 id="jhow-h" className="gh-h3">
          How writing works
        </h2>
        <CapList>
          <CapRow
            name="Comments"
            description={
              noNotes
                ? "Attributed to Claude. In service desks, internal notes only: Atlassian hasn't given Gatehouse permission to post those, so comments there fail and nothing is posted."
                : "Attributed to Claude. In service desks, internal notes only, checked after posting."
            }
            control={() => locked("Always")}
          />
          <CapRow name="Labels Claude may add" description="" control={() => null}>
            <div className="gh-cap-extra">
              <ChipInput
                mono
                values={access.labels ?? []}
                disabled={frozen || !draft}
                placeholder="Add a label"
                onChange={(labels) => setAccess({ labels })}
              />
              <p className={labelsBlocked && usesLabels ? "gh-small gh-text-critical" : "gh-secondary gh-small"}>
                {labelsBlocked && usesLabels
                  ? "Your narrowing search uses labels, so this can't be saved: change the search or untick Labels."
                  : "Add only, never remove. Unavailable if your search above uses labels."}
              </p>
            </div>
          </CapRow>
          <CapRow name="New issues" description="" control={() => null}>
            <div className="gh-cap-extra gh-newissues">
              <span className="gh-secondary">Issue types</span>
              <ChipInput
                spaces
                values={access.create.types}
                disabled={frozen || !draft}
                placeholder="Add a type"
                onChange={(types) => setAccess({ create: { ...access.create, types } })}
              />
              <span className="gh-secondary">At most</span>
              <span className="gh-newissues-max">
                <input
                  type="number"
                  className="gh-jira-input gh-num-input"
                  aria-label="New issues per session, at most"
                  min={1}
                  max={50}
                  disabled={frozen || !draft}
                  value={max}
                  onChange={(e) => {
                    const n = Math.round(Number(e.target.value));
                    if (n >= 1 && n <= 50) setAccess({ create: { ...access.create, max_per_session: n } });
                  }}
                />
                per session
              </span>
            </div>
          </CapRow>
          <CapRow
            name="Ask me before each new issue or comment"
            description="Each one waits in the menu bar, exactly as it will be posted, until you approve it. Labels don't wait."
            control={switchControl(access.ask, frozen || !draft, (on) => setAccess({ ask: on }))}
          >
            <div className={access.ask ? "gh-approval-opts" : "gh-approval-opts gh-approval-opts--off"}>
              <div className="gh-approval-opts-head">
                <span className="gh-cap-name">Only with your approval, Claude may also</span>
                <span className="gh-secondary gh-small">
                  {access.ask
                    ? "Each one is shown on the approval card before anything is sent."
                    : "Off while Gatehouse doesn't ask first. Your choices are kept."}
                </span>
              </div>
              <CapList>
                {OPTIONS.map((o) => {
                  const unavailable = o.colleagues && noGroup;
                  return (
                    <CapRow
                      key={o.key}
                      name={o.name}
                      description={
                        unavailable
                          ? `${o.desc} Unavailable until you choose a colleague group (Connection).`
                          : o.desc
                      }
                      control={switchControl(
                        access.ask && access.with_approval[o.key],
                        frozen || !draft || !access.ask,
                        (on) => setOption(o.key, on),
                        unavailable ? "Choose a colleague group on the Connection page first" : undefined,
                      )}
                    />
                  );
                })}
              </CapList>
            </div>
          </CapRow>
        </CapList>
        <p className="gh-secondary gh-small">
          Issues Claude creates are labelled <code>gatehouse-created</code> and read back as untrusted. Web addresses
          Claude writes are always defanged; @mentions are made inert unless approved above. Never: web links, watchers,
          attachments, security level, any other change to existing issues, moving or deleting.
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
        onDiscard={() => {
          setDraft(saved);
          setMarks({});
        }}
      />
    </div>
  );
}
