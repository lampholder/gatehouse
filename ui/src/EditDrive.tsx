// Edit Google Drive access (rework handoff 4.1). The tree is the main event;
// nothing changes for Claude until Save. The core checks and tidies the
// rules again on save, and refuses red or (while live) a higher rating.
import { useEffect, useState } from "react";
import { Alert, Button } from "@vector-im/compound-web";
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
import { CapList, CapRow, EditHeader, alwaysOn, switchControl } from "./EditParts";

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
      <EditHeader title="Edit Google Drive access" profile={profile} onBack={onBack} />
      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}

      <section className="gh-edit-section" aria-labelledby="can-do-h">
        <h2 id="can-do-h" className="gh-h3">
          What Claude can do
        </h2>
        <CapList>
          <CapRow name="Read files" description="Open and search the files ticked below." control={alwaysOn} />
          <CapRow
            name="Edit files"
            description="Only files ticked below, and never anything shared outside your organisation or with anyone who has the link."
            control={switchControl(draft.access.edits, frozen, (on) =>
              setAccess(on ? { edits: true, ask_before_edits: true } : { edits: false }),
            )}
          />
          {draft.access.edits && (
            <CapRow
              sub
              name="Ask me before each change"
              description="Gatehouse shows each change in the menu bar and waits for Allow."
              control={switchControl(draft.access.ask_before_edits, frozen, (on) => setAccess({ ask_before_edits: on }))}
            />
          )}
        </CapList>
        <p className="gh-secondary gh-small">Never: share, change permissions, move or delete.</p>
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
