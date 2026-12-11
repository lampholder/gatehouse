// The profile editor (spec 9.2). The draft lives here until "Save changes";
// the core checks and tidies it again on save. An archived profile shows
// read-only, with Unarchive.
import { useEffect, useRef, useState } from "react";
import { Alert, Badge, Button, ToggleInput } from "@vector-im/compound-web";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";
import EditIcon from "@vector-im/compound-design-tokens/assets/web/icons/edit";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";
import PlusIcon from "@vector-im/compound-design-tokens/assets/web/icons/plus";

import {
  archiveProfile,
  duplicateProfile,
  editorRemoveRule,
  editorToggle,
  saveProfile,
  type EditorNode,
  type JiraScope,
  type Profile,
  type Rule,
  type ServiceId,
  type Services,
  type SessionLength,
  type Status,
} from "./api";
import { DriveTree } from "./DriveTree";
import { ProfileHistory } from "./ProfileHistory";
import { startEditSignIn, startSignIn } from "./GoogleAccount";
import { LENGTHS, summaryLine } from "./profileText";
import { JiraProjectsPane, JiraSide, tidyJira } from "./JiraEditor";
import { SERVICES } from "./services";

interface Draft {
  name: string;
  default_length: SessionLength;
  rules: Rule[];
  allow_edits: boolean;
  ask_before_edits: boolean;
  jira: JiraScope | undefined;
}

const draftOf = (p: Profile): Draft => ({
  name: p.name,
  default_length: p.default_length,
  rules: p.services.drive.rules,
  allow_edits: p.services.drive.access.edits,
  ask_before_edits: p.services.drive.access.ask_before_edits,
  jira: tidyJira(p.services.jira),
});

const servicesOf = (d: Draft): Services => ({
  drive: { rules: d.rules, access: { edits: d.allow_edits, ask_before_edits: d.ask_before_edits } },
  ...(d.jira ? { jira: d.jira } : {}),
});

function sameDraft(a: Draft, b: Draft): boolean {
  return (
    a.name.trim() === b.name.trim() &&
    a.default_length === b.default_length &&
    a.allow_edits === b.allow_edits &&
    a.ask_before_edits === b.ask_before_edits &&
    JSON.stringify(a.rules) === JSON.stringify(b.rules) &&
    JSON.stringify(a.jira ?? null) === JSON.stringify(b.jira ?? null)
  );
}

export function ProfileEditor({
  profile,
  status,
  live,
  locked,
  fresh,
  showVersion,
  onDirty,
  onSaved,
  onDuplicated,
  onActivity,
}: {
  profile: Profile;
  status: Status | null;
  /** This profile is the live session's. */
  live: boolean;
  /** profiles.json couldn't be read: nothing can be saved. */
  locked: boolean;
  /** Just created or duplicated: its name is selected, ready to type over. */
  fresh: boolean;
  /** Open History at this version (from Activity). */
  showVersion?: number;
  onDirty: (dirty: boolean) => void;
  /** Saved, restored, archived or unarchived: the profile as stored now. */
  onSaved: (p: Profile) => void;
  onDuplicated: (p: Profile) => void;
  /** Show Activity for this profile. */
  onActivity: () => void;
}) {
  const [draft, setDraft] = useState<Draft>(() => draftOf(profile));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmArchive, setConfirmArchive] = useState(false);
  const [service, setService] = useState<ServiceId>("drive");
  const [addingService, setAddingService] = useState(false);
  const archived = !!profile.archived;
  // Nothing can change while profiles.json is unreadable, or while archived.
  const frozen = locked || archived;
  const nameRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (fresh) nameRef.current?.select();
  }, [fresh]);

  const dirty = !sameDraft(draft, draftOf(profile));
  useEffect(() => onDirty(dirty), [dirty, onDirty]);

  /** Runs one core call at a time and shows its error, if any. */
  const run = async <T,>(f: () => Promise<T>): Promise<T | undefined> => {
    setBusy(true);
    setError(null);
    try {
      return await f();
    } catch (e) {
      setError(String(e));
      return undefined;
    } finally {
      setBusy(false);
    }
  };

  const toggle = async (node: EditorNode) => {
    const rules = await run(() => editorToggle(draft.rules, node));
    if (rules) setDraft((d) => ({ ...d, rules }));
  };

  const removeRule = async (id: string) => {
    const rules = await run(() => editorRemoveRule(draft.rules, id));
    if (rules) setDraft((d) => ({ ...d, rules }));
  };

  const save = async () => {
    const saved = await run(() =>
      saveProfile({
        id: profile.id,
        name: draft.name,
        default_length: draft.default_length,
        services: servicesOf(draft),
      }),
    );
    if (saved) {
      setDraft(draftOf(saved));
      onSaved(saved);
    }
  };

  const duplicate = async () => {
    const copy = await run(() => duplicateProfile(profile.id));
    if (copy) onDuplicated(copy);
  };

  const setArchived = async (to: boolean) => {
    const p = await run(() => archiveProfile(profile.id, to));
    if (p) {
      setConfirmArchive(false);
      setDraft(draftOf(p));
      onSaved(p);
    }
  };

  const g = status?.google;
  const sortedRules = [...draft.rules].sort((a, b) => a.display_path.localeCompare(b.display_path, "en-GB"));

  return (
    <>
      <header className="gh-editor-head">
        <div className="gh-editor-title">
          <label className="gh-name">
            <input
              ref={nameRef}
              className="gh-name-input"
              aria-label="Profile name"
              value={draft.name}
              maxLength={80}
              disabled={frozen}
              size={Math.max(draft.name.length, 8)}
              onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
            />
            {!frozen && <EditIcon className="gh-name-icon" width={20} height={20} aria-hidden="true" />}
          </label>
          <p className="gh-secondary">
            {archived && "Archived · "}
            {summaryLine(draft.rules, draft.allow_edits, draft.jira?.projects.length)} · Version {profile.version}
            {dirty && " (unsaved changes)"} ·{" "}
            <button type="button" className="gh-link" onClick={onActivity}>
              Activity
            </button>
          </p>
          {live && (
            <p className="gh-live-line">
              <span className="gh-profile-dot gh-profile-dot--live" aria-hidden="true" />
              Live now
            </p>
          )}
        </div>
        <div className="gh-actions">
          {!archived && (
            <Button
              kind="tertiary"
              size="md"
              disabled={locked || busy || dirty}
              title={dirty ? "Save or discard your changes first" : undefined}
              onClick={() => setConfirmArchive(true)}
            >
              Archive
            </Button>
          )}
          <Button
            kind="secondary"
            size="md"
            disabled={locked || busy || dirty}
            title={dirty ? "Save or discard your changes first" : undefined}
            onClick={duplicate}
          >
            Duplicate
          </Button>
          {archived ? (
            <Button kind="primary" size="md" disabled={locked || busy} onClick={() => void setArchived(false)}>
              Unarchive
            </Button>
          ) : (
            <Button kind="primary" size="md" disabled={frozen || busy || !dirty} onClick={save}>
              Save changes
            </Button>
          )}
        </div>
      </header>

      {archived && (
        <Alert type="info" title="This profile is archived">
          Claude can't use it, and it can't be changed. Its versions and its activity are kept. Unarchive it to edit or
          start it again.
        </Alert>
      )}
      {confirmArchive && (
        <Alert type="info" title={`Archive "${profile.name}"?`}>
          <div className="gh-banner-body">
            <span>
              {live && "Its session ends now. "}
              It leaves the profile list and can't be started until you unarchive it. Every version and its activity
              are kept.
            </span>
            <div className="gh-actions">
              <Button kind="secondary" size="md" onClick={() => setConfirmArchive(false)}>
                Cancel
              </Button>
              <Button kind="primary" size="md" disabled={busy} onClick={() => void setArchived(true)}>
                Archive profile
              </Button>
            </div>
          </div>
        </Alert>
      )}
      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}

      <div className="gh-service-tabs" role="group" aria-label="Services in this profile">
        {SERVICES.map((svc) => (
          <button
            key={svc.id}
            type="button"
            className="gh-service-tab"
            aria-pressed={svc.id === service}
            onClick={() => setService(svc.id)}
          >
            {svc.icon}
            <span>{svc.name}</span>
            <span className="gh-service-tab-count">{svc.count(servicesOf(draft))}</span>
          </button>
        ))}
        <button
          type="button"
          className="gh-service-tab gh-service-tab--add"
          aria-expanded={addingService}
          onClick={() => setAddingService((v) => !v)}
        >
          <PlusIcon width={18} height={18} aria-hidden="true" />
          Add a service
        </button>
      </div>
      {addingService && (
        <Alert type="info" title="More services are planned" onClose={() => setAddingService(false)}>
          Google Drive and Jira so far. Every profile has a tab for each.
        </Alert>
      )}

      <div className="gh-editor">
        {service === "jira" && (
          <JiraProjectsPane
            status={status}
            scope={draft.jira}
            frozen={frozen}
            onChange={(jira) => setDraft((d) => ({ ...d, jira }))}
          />
        )}
        {service === "drive" && (
          <div className="gh-editor-tree">
            {g?.state === "signed_in" ? (
              <DriveTree key={g.email} rules={draft.rules} onToggle={toggle} busy={busy || frozen} />
            ) : g?.state === "needs_sign_in" ? null : (
              <Alert type="info" title="Sign in to Google to choose what's in this profile">
                <div className="gh-banner-body">
                  <span>Gatehouse reads your Drive as you, so it needs you to sign in first.</span>
                  {g?.state === "signed_out" && (
                    <Button kind="primary" size="md" onClick={startSignIn}>
                      Sign in with Google
                    </Button>
                  )}
                </div>
              </Alert>
            )}
          </div>
        )}

        <aside className="gh-editor-side">
          {service === "jira" && (
            <JiraSide
              scope={draft.jira}
              frozen={frozen}
              onChange={(jira) => setDraft((d) => ({ ...d, jira }))}
            />
          )}
          {service === "drive" && (
            <>
            <section className="gh-card" aria-labelledby="acc-h">
              <div className="gh-card-head">
                <h2 id="acc-h" className="gh-h2">
                  Access
                </h2>
                {draft.allow_edits ? <Badge kind="blue">Read and edit</Badge> : <Badge kind="green">Read-only</Badge>}
              </div>
              <label className="gh-toggle-row">
                <ToggleInput
                  checked={draft.allow_edits}
                  disabled={frozen}
                  onChange={(e) => {
                    const on = e.target.checked;
                    setDraft((d) => ({ ...d, allow_edits: on }));
                  }}
                />
                <span>Let Claude edit files in scope</span>
              </label>
              {draft.allow_edits && (
                <>
                  <label className="gh-toggle-row gh-toggle-row--sub">
                    <ToggleInput
                      checked={draft.ask_before_edits}
                      disabled={frozen}
                      onChange={(e) => {
                        const on = e.target.checked;
                        setDraft((d) => ({ ...d, ask_before_edits: on }));
                      }}
                    />
                    <span>
                      Ask me before each change
                      <span className="gh-secondary gh-small gh-block">
                        {draft.ask_before_edits
                          ? "Gatehouse shows each change in the menu bar and waits for Allow."
                          : "Changes go ahead straight away. Every one is in Activity, and Drive's version history can undo it."}
                      </span>
                    </span>
                  </label>
                  <p className="gh-secondary gh-small">
                    Claude can change Docs, Sheets and text files, and create new ones in included folders. It can't
                    write to anything shared outside your organisation or with anyone who has the link.
                  </p>
                  {status?.google.state === "signed_in" && !status.google_can_edit && (
                    <Alert type="info" title="Gatehouse needs edit access">
                      <div className="gh-alert-body">
                        <span>Google gave Gatehouse read access only. Edits are refused until you give it more.</span>
                        <Button kind="secondary" size="md" onClick={startEditSignIn}>
                          Give edit access
                        </Button>
                      </div>
                    </Alert>
                  )}
                </>
              )}
              <p className="gh-secondary gh-small">
                Sharing, permissions, moving and deleting are never exposed to Claude, in any profile.
              </p>
            </section>

            <section className="gh-card" aria-labelledby="rules-h">
              <h2 id="rules-h" className="gh-h2">
                Rules <span className="gh-secondary gh-small">({draft.rules.length})</span>
              </h2>
              {sortedRules.length === 0 ? (
                <p className="gh-secondary gh-small">Nothing yet. Tick drives, folders or files in the tree.</p>
              ) : (
                <ul className="gh-rules">
                  {sortedRules.map((r) => (
                    <li key={r.id}>
                      <span
                        className={`gh-rule-sign gh-rule-sign--${r.effect}`}
                        aria-label={r.effect === "include" ? "Include" : "Exclude"}
                      >
                        {r.effect === "include" ? "+" : "−"}
                      </span>
                      <span className="gh-rule-path">
                        {r.display_path}
                        {r.via_shortcut && <span className="gh-secondary"> (through a shortcut)</span>}
                      </span>
                      <button
                        type="button"
                        className="gh-icon-button"
                        aria-label={`Remove rule for ${r.display_path}`}
                        disabled={busy || frozen}
                        onClick={() => removeRule(r.id)}
                      >
                        <CloseIcon width={16} height={16} />
                      </button>
                    </li>
                  ))}
                </ul>
              )}
              <p className="gh-inline-note">
                <InfoIcon width={16} height={16} />
                <span>
                  Files added later to an included folder are visible straight away. Exclusions win over the folder
                  above them.
                </span>
              </p>
            </section>
            </>
          )}

            <section className="gh-card" aria-labelledby="len-h">
              <h2 id="len-h" className="gh-h2">
                Default session length
              </h2>
              <div role="group" aria-label="Default session length" className="gh-pills">
                {LENGTHS.map((l) => (
                  <button
                    key={l.value}
                    type="button"
                    className="gh-pill"
                    aria-pressed={draft.default_length === l.value}
                    disabled={frozen}
                    onClick={() => setDraft((d) => ({ ...d, default_length: l.value }))}
                  >
                    {l.label}
                  </button>
                ))}
              </div>
              <p className="gh-secondary gh-small">
                When time runs out, Claude's calls are refused with a message saying the session ended.
              </p>
            </section>
            <ProfileHistory
              profile={profile}
              dirty={dirty}
              locked={frozen}
              show={showVersion}
              onRestored={(p) => {
                setDraft(draftOf(p));
                onSaved(p);
              }}
            />
          </aside>
        </div>
    </>
  );
}
