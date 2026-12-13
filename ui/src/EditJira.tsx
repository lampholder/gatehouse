// Edit Jira access (rework handoff 4.2), on the Drive pattern: what Claude
// can do, what it can reach, and the same save bar. Outsider marks apply to
// every profile, so they're saved with the rest but stored globally.
import { useCallback, useEffect, useState } from "react";
import { Alert, Button } from "@vector-im/compound-web";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";

import {
  jiraMarkOutsiders,
  jiraProjectFlags,
  jiraSignIn,
  saveProfile,
  type JiraAccess,
  type JiraFlags,
  type JiraProject,
  type JiraScope,
  type JiraSite,
  type Profile,
  type Services,
  type Status,
} from "./api";
import { CapList, CapRow, EditHeader, alwaysOn, locked, switchControl } from "./EditParts";
import { JiraProjectsPane, mentionsLabels, tidyJira } from "./JiraEditor";
import { SaveBar, useDraftRating, type Chip } from "./SaveBar";

const OFF: JiraAccess = { comments: false, set_labels: false };

function chipsFor(
  saved: JiraScope | undefined,
  draft: JiraScope | undefined,
  marks: Record<string, boolean>,
  keyOf: (id: string) => string,
): Chip[] {
  const a = new Map((saved?.projects ?? []).map((p) => [p.id, p.key]));
  const b = new Map((draft?.projects ?? []).map((p) => [p.id, p.key]));
  const chips: Chip[] = [];
  for (const [id, key] of b) if (!a.has(id)) chips.push({ kind: "add", label: key });
  for (const [id, key] of a) if (!b.has(id)) chips.push({ kind: "removed", label: key });
  const [na, nb] = [(saved?.narrow_jql ?? "").trim(), (draft?.narrow_jql ?? "").trim()];
  if (na !== nb)
    chips.push(
      nb ? { kind: "add", label: na ? "Narrowing changed" : "Narrowing search" } : { kind: "removed", label: "Narrowing search" },
    );
  const [x, y] = [saved?.access ?? OFF, draft?.access ?? OFF];
  if (x.comments !== y.comments) chips.push({ kind: y.comments ? "add" : "removed", label: "Add comments on" });
  if (x.set_labels !== y.set_labels) chips.push({ kind: y.set_labels ? "add" : "removed", label: "Set labels on" });
  else if (y.set_labels && (x.labels ?? []).join() !== (y.labels ?? []).join())
    chips.push({ kind: "add", label: "Labels changed" });
  for (const [id, on] of Object.entries(marks))
    chips.push({ kind: on ? "add" : "removed", label: `Outsiders: ${keyOf(id)}` });
  return chips;
}

/** The allowed labels, as removable chips and an input. Jira labels have no
 * spaces, so a space (or Enter, or a comma) ends one. */
function LabelInput({
  labels,
  disabled,
  onChange,
}: {
  labels: string[];
  disabled: boolean;
  onChange: (l: string[]) => void;
}) {
  const [text, setText] = useState("");
  const add = () => {
    const l = text.trim().replace(/,$/, "");
    if (l && !labels.includes(l)) onChange([...labels, l]);
    setText("");
  };
  return (
    <div className="gh-labelinput">
      {labels.map((l) => (
        <span key={l} className="gh-labelchip">
          {l}
          <button
            type="button"
            aria-label={`Remove ${l}`}
            disabled={disabled}
            onClick={() => onChange(labels.filter((x) => x !== l))}
          >
            <CloseIcon width={14} height={14} />
          </button>
        </span>
      ))}
      <input
        aria-label="Add a label"
        placeholder="Add a label"
        maxLength={255}
        disabled={disabled}
        value={text}
        onChange={(e) => setText(e.target.value.replace(/\s/g, ""))}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " " || e.key === ",") {
            e.preventDefault();
            add();
          } else if (e.key === "Backspace" && !text && labels.length) {
            onChange(labels.slice(0, -1));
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

  const access = draft?.access ?? OFF;
  const setAccess = (patch: Partial<JiraAccess>) =>
    draft && setDraft(tidyJira({ ...draft, access: { ...OFF, ...draft.access, ...patch } }));
  const labelsBlocked = mentionsLabels(draft?.narrow_jql);
  const j = status?.jira;
  const needsWrite = (access.comments || access.set_labels) && j?.state === "signed_in" && !j.can_write;
  // Write access without the service desk scope: notes there will fail.
  const noNotes = j?.state === "signed_in" && j.can_write && !j.can_note;

  return (
    <div className="gh-editscreen">
      <EditHeader title="Edit Jira access" profile={profile} onBack={onBack} />
      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}

      <section className="gh-edit-section" aria-labelledby="jcan-do-h">
        <h2 id="jcan-do-h" className="gh-h3">
          What Claude can do
        </h2>
        <CapList>
          <CapRow
            name="Read issues and comments"
            description="In the projects ticked below, narrowed by the search if you set one."
            control={alwaysOn}
          />
          <CapRow
            name="Add comments"
            description="Claude can comment on issues it can read. Comments say they came from Claude."
            control={switchControl(access.comments, frozen || !draft, (on) => setAccess({ comments: on }))}
          />
          {access.comments && (
            <CapRow
              sub
              name="In service desks, internal notes only"
              description={
                noNotes
                  ? "Customers never see Claude's comments. Atlassian hasn't given Gatehouse permission to post internal notes, so comments in service desk projects fail and nothing is posted."
                  : "Customers never see Claude's comments. Gatehouse checks each one after posting."
              }
              control={() => locked("Always")}
            />
          )}
          <CapRow
            name="Set labels"
            description={
              labelsBlocked && !access.set_labels
                ? "Unavailable while the narrowing search uses labels: Claude could label issues into its own reach."
                : "Claude can add labels to issues it can read."
            }
            control={switchControl(
              access.set_labels,
              frozen || !draft || (labelsBlocked && !access.set_labels),
              (on) => setAccess({ set_labels: on }),
              labelsBlocked ? "Unavailable while the narrowing search uses labels" : undefined,
            )}
          />
          {access.set_labels && (
            <CapRow sub name="Only these labels" description="" control={() => null}>
              <div className="gh-cap-extra">
                <LabelInput
                  labels={access.labels ?? []}
                  disabled={frozen}
                  onChange={(labels) => setAccess({ labels })}
                />
                <p className={labelsBlocked ? "gh-small gh-text-critical" : "gh-secondary gh-small"}>
                  {labelsBlocked
                    ? "Your narrowing search uses labels, so this can't be saved: change the search or turn Set labels off."
                    : "Add only: Claude never removes labels. Refused if your narrowing search uses labels, so Claude can't pull issues into its own reach."}
                </p>
              </div>
            </CapRow>
          )}
        </CapList>
        <p className="gh-secondary gh-small">
          Never: create, move, assign or delete issues, remove labels, or change any other field.
        </p>
        {needsWrite && (
          <Alert type="info" title="Gatehouse needs permission to change Jira">
            <div className="gh-alert-body">
              <span>
                It signed in to read only. Comments and labels are refused until you sign in again and allow changes.
              </span>
              <Button kind="secondary" size="md" onClick={() => void jiraSignIn(true).catch(() => {})}>
                Give permission
              </Button>
            </div>
          </Alert>
        )}
      </section>

      <section className="gh-edit-section" aria-labelledby="jcan-reach-h">
        <div className="gh-section-title">
          <h2 id="jcan-reach-h" className="gh-h3">
            What Claude can reach
          </h2>
          <p className="gh-secondary">
            Tick the projects Claude can read. Projects are the boundary: labels and components aren't.
          </p>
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
