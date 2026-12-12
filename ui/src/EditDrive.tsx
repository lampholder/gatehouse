// Edit Google Drive access (rework handoff 4.1). The tree is the main event;
// nothing changes for Claude until Save. The core checks and tidies the
// rules again on save, and refuses red or (while live) a higher rating.
import { useEffect, useState } from "react";
import { Alert, Button, ToggleInput } from "@vector-im/compound-web";
import ChevronLeftIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-left";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";

import {
  editorToggle,
  saveProfile,
  type DriveScope,
  type EditorNode,
  type Profile,
  type Rule,
  type Status,
} from "./api";
import { DriveTree } from "./DriveTree";
import { startEditSignIn, startSignIn } from "./GoogleAccount";
import { SaveBar, useDraftRating, type Chip } from "./SaveBar";
import { YesNo } from "./Trifecta";

const leaf = (r: Rule) => r.display_path.split("›").pop()?.trim() || r.display_path;
const keyOf = (r: Rule) => `${r.effect}:${r.target_id}`;

/** The save bar's chips, from the saved scope to the draft. */
function chipsFor(saved: DriveScope, draft: DriveScope): Chip[] {
  const had = new Set(saved.rules.map(keyOf));
  const has = new Set(draft.rules.map(keyOf));
  const chips: Chip[] = [];
  for (const r of draft.rules)
    if (!had.has(keyOf(r)))
      chips.push(r.effect === "include" ? { kind: "add", label: leaf(r) } : { kind: "except", label: `Except ${leaf(r)}` });
  for (const r of saved.rules)
    if (!has.has(keyOf(r)))
      chips.push({ kind: "removed", label: r.effect === "include" ? leaf(r) : `Except ${leaf(r)}` });
  const [a, b] = [saved.access, draft.access];
  if (a.edits !== b.edits) chips.push({ kind: b.edits ? "add" : "removed", label: "Edit files on" });
  else if (b.edits && a.ask_before_edits !== b.ask_before_edits)
    chips.push({ kind: b.ask_before_edits ? "add" : "removed", label: "Ask before each change" });
  return chips;
}

export function EditDrive({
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
  const saved = profile.services.drive;
  const [draft, setDraft] = useState<DriveScope>(saved);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const live = status?.session?.profile_id === profile.id;
  const frozen = locked || !!profile.archived;
  const chips = chipsFor(saved, draft);
  const dirty = chips.length > 0;
  useEffect(() => onDirty(dirty), [dirty, onDirty]);
  const before = useDraftRating(profile.services);
  const after = useDraftRating({ ...profile.services, drive: draft });

  const changed = new Set<string>();
  {
    const had = new Set(saved.rules.map(keyOf));
    const has = new Set(draft.rules.map(keyOf));
    for (const r of draft.rules) if (!had.has(keyOf(r))) changed.add(r.target_id);
    for (const r of saved.rules) if (!has.has(keyOf(r))) changed.add(r.target_id);
  }

  const toggle = async (node: EditorNode) => {
    setError(null);
    try {
      const rules = await editorToggle(draft.rules, node);
      setDraft((d) => ({ ...d, rules }));
    } catch (e) {
      setError(String(e));
    }
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const p = await saveProfile({ ...profile, services: { ...profile.services, drive: draft } });
      onDirty(false);
      onSaved(p);
      setDraft(p.services.drive);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const g = status?.google;
  const setAccess = (a: Partial<DriveScope["access"]>) => setDraft((d) => ({ ...d, access: { ...d.access, ...a } }));

  return (
    <div className="gh-editscreen">
      <button type="button" className="gh-back" onClick={onBack}>
        <ChevronLeftIcon width={20} height={20} aria-hidden="true" />
        {profile.name}
      </button>
      <h1 className="gh-ppage-name">Edit Google Drive access</h1>
      <p className="gh-ppage-sub">
        {profile.name}, version {profile.version}. Nothing changes for Claude until you save.
      </p>
      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}

      <section className="gh-edit-section" aria-labelledby="can-do-h">
        <h2 id="can-do-h" className="gh-h3">
          What Claude can do
        </h2>
        <div className="gh-cando gh-cando--edit">
          <span className="gh-cando-item">
            <YesNo yes />
            Read files
          </span>
          <label className="gh-cando-item">
            <ToggleInput
              checked={draft.access.edits}
              disabled={frozen}
              onChange={(e) => setAccess({ edits: e.target.checked })}
            />
            Edit files
          </label>
        </div>
        {draft.access.edits && (
          <label className="gh-toggle-row gh-toggle-row--sub">
            <ToggleInput
              checked={draft.access.ask_before_edits}
              disabled={frozen}
              onChange={(e) => setAccess({ ask_before_edits: e.target.checked })}
            />
            <span>
              Ask me before each change
              <span className="gh-secondary gh-small gh-block">
                {draft.access.ask_before_edits
                  ? "Gatehouse shows each change in the menu bar and waits for Allow."
                  : "Changes go ahead straight away. Every one is in Activity, and Drive's version history can undo it."}
              </span>
            </span>
          </label>
        )}
        <p className="gh-secondary gh-small">
          Edits apply only to files ticked below, and never to anything shared outside your organisation or with anyone
          who has the link. Never: share, change permissions, move or delete.
        </p>
        {draft.access.edits && g?.state === "signed_in" && !status?.google_can_edit && (
          <Alert type="info" title="Gatehouse needs edit access">
            <div className="gh-alert-body">
              <span>Google gave Gatehouse read access only. Edits are refused until you give it more.</span>
              <Button kind="secondary" size="md" onClick={startEditSignIn}>
                Give edit access
              </Button>
            </div>
          </Alert>
        )}
      </section>

      <section className="gh-edit-section" aria-labelledby="can-reach-h">
        <h2 id="can-reach-h" className="gh-h3">
          What Claude can reach
        </h2>
        <p className="gh-secondary">Tick what Claude can open. Untick inside a ticked folder to make an exception.</p>
        {g?.state === "signed_in" ? (
          <DriveTree key={g.email} rules={draft.rules} onToggle={toggle} busy={busy || frozen} changed={changed} />
        ) : (
          <Alert type="info" title="Sign in to Google to choose what's in this profile">
            <div className="gh-banner-body">
              <span>Gatehouse reads your Drive as you, so it needs you to sign in first.</span>
              {(g?.state === "signed_out" || g?.state === "needs_sign_in") && (
                <Button kind="primary" size="md" onClick={startSignIn}>
                  Sign in with Google
                </Button>
              )}
            </div>
          </Alert>
        )}
        <p className="gh-inline-note">
          <InfoIcon width={16} height={16} />
          <span>
            Files added later inside an included folder are visible straight away. Exceptions win over the folder above
            them.
          </span>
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
