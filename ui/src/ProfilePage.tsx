// A profile's page (rework handoff 2.2): a read-only description of what
// Claude can reach. Nothing here changes access; each service's Edit access
// opens its edit screen. Start is the one place a session begins.
import { useEffect, useRef, useState } from "react";
import { Alert, Button } from "@vector-im/compound-web";
import OverflowIcon from "@vector-im/compound-design-tokens/assets/web/icons/overflow-horizontal";
import PlusIcon from "@vector-im/compound-design-tokens/assets/web/icons/plus";
import ChevronDownIcon from "@vector-im/compound-design-tokens/assets/web/icons/chevron-down";
import CloseIcon from "@vector-im/compound-design-tokens/assets/web/icons/close";

import {
  archiveProfile,
  duplicateProfile,
  rateServices,
  saveProfile,
  startSession,
  type Profile,
  type Rating,
  type ServiceId,
  type SessionLength,
  type Status,
} from "./api";
import { Menu } from "./Menu";
import { ProfileHistory } from "./ProfileHistory";
import { accessLine, hasDrive, hasJira, LENGTHS, servicesLine } from "./profileText";
import { DriveCard, JiraCard } from "./ServiceCards";
import { SERVICES } from "./services";
import { LENGTH_PHRASE, pastSix, useNow } from "./session";
import { TrifectaPanel } from "./Trifecta";

export function ProfilePage({
  profile,
  status,
  locked,
  showVersion,
  fresh,
  onEdit,
  onSaved,
  onDuplicated,
  onRated,
  onActivity,
}: {
  profile: Profile;
  status: Status | null;
  /** profiles.json couldn't be read: nothing can be changed. */
  locked: boolean;
  /** Open Version history at this version (from Activity). */
  showVersion?: number;
  /** Just created or duplicated: ask for a name straight away. */
  fresh: boolean;
  onEdit: (service: ServiceId) => void;
  onSaved: (p: Profile) => void;
  onDuplicated: (p: Profile) => void;
  /** A fresh rating came in: the sidebar's pills may be out of date. */
  onRated: () => void;
  onActivity: () => void;
}) {
  const now = useNow();
  const [rating, setRating] = useState<Rating | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [renaming, setRenaming] = useState(fresh && !locked);
  const [history, setHistory] = useState(showVersion !== undefined);
  const archived = !!profile.archived;
  const frozen = locked || archived;
  const liveId = status?.session?.profile_id ?? null;
  const live = liveId === profile.id;
  const otherLive = liveId !== null && !live;
  const s = profile.services;

  useEffect(() => {
    if (showVersion !== undefined) setHistory(true);
  }, [showVersion]);

  // Rated fresh (looking up owners and Jira authors) whenever access changes.
  const key = JSON.stringify(s);
  useEffect(() => {
    let current = true;
    setRating(null);
    rateServices(JSON.parse(key)).then(
      (r) => {
        if (!current) return;
        setRating(r);
        onRated();
      },
      (e) => current && setError(String(e)),
    );
    return () => {
      current = false;
    };
  }, [key, onRated]);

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

  const start = (length: SessionLength) => void run(() => startSession(profile.id, length));
  const red = rating?.level === "red";
  const empty = !hasDrive(s) && !hasJira(s);
  const startHint = otherLive
    ? "End the live session first"
    : red
      ? "A profile rated red can't be started"
      : empty
        ? "Add a service first"
        : undefined;
  const lengths = LENGTHS.map((l) => ({ ...l, disabled: l.value === "until_18" && pastSix(now) }));
  const missing = SERVICES.filter((svc) => (svc.id === "drive" ? !hasDrive(s) : !hasJira(s)));

  return (
    <>
      <header className="gh-ppage-head">
        <div className="gh-titlerow">
          <h1 className="gh-ppage-name">
            <span className="gh-ppage-name-text">{profile.name}</span>
            {live && <span className="gh-status-tag gh-status-tag--live">Live</span>}
            {archived && <span className="gh-status-tag gh-status-tag--archived">Archived</span>}
          </h1>
        <div className="gh-actions">
          {!live && !archived && (
            <div className="gh-split" title={startHint}>
              <Button
                kind="primary"
                size="md"
                disabled={busy || !!startHint || locked}
                onClick={() => start("1h")}
                aria-describedby={startHint ? "start-hint" : undefined}
              >
                Start for 1 hour
              </Button>
              <Menu
                label="Start for another length"
                className="gh-split-more"
                disabled={busy || !!startHint || locked}
                button={<ChevronDownIcon width={20} height={20} />}
                items={lengths.map((l) => ({
                  label: l.value === "until_18" ? "Start until 18:00" : `Start for ${LENGTH_PHRASE[l.value]}`,
                  disabled: l.disabled,
                  hint: l.disabled ? "It's already past 18:00" : undefined,
                  onSelect: () => start(l.value),
                }))}
              />
              {startHint && (
                <span id="start-hint" className="gh-visually-hidden">
                  {startHint}
                </span>
              )}
            </div>
          )}
          <Menu
            label="More"
            className="gh-icon-button gh-icon-button--round gh-icon-button--outline"
            button={<OverflowIcon width={20} height={20} />}
            items={[
              { label: "Rename", onSelect: () => setRenaming(true), disabled: frozen },
              {
                label: "Duplicate",
                disabled: locked,
                onSelect: () =>
                  void run(() => duplicateProfile(profile.id)).then((p) => p && onDuplicated(p)),
              },
              { label: "Version history", onSelect: () => setHistory(true) },
              { label: "Activity", onSelect: onActivity },
              archived
                ? {
                    label: "Unarchive",
                    divider: true,
                    disabled: locked,
                    onSelect: () => void run(() => archiveProfile(profile.id, false)).then((p) => p && onSaved(p)),
                  }
                : {
                    label: "Archive",
                    divider: true,
                    critical: true,
                    disabled: locked || live,
                    hint: live ? "End the session first" : undefined,
                    onSelect: () => void run(() => archiveProfile(profile.id, true)).then((p) => p && onSaved(p)),
                  },
            ]}
          />
        </div>
        </div>
        <p className="gh-ppage-sub">
          Version {profile.version} · {servicesLine(s)} · {accessLine(s)}
        </p>
      </header>

      {archived && (
        <Alert type="info" title="This profile is archived">
          Claude can't use it, and it can't be changed. Its versions and its activity are kept. Unarchive it from the
          menu to edit or start it again.
        </Alert>
      )}
      {error && (
        <Alert type="critical" title="That didn't work">
          {error}
        </Alert>
      )}
      {renaming && (
        <RenameDialog
          profile={profile}
          onClose={() => setRenaming(false)}
          onRenamed={(p) => {
            setRenaming(false);
            onSaved(p);
          }}
        />
      )}
      {history && (
        <HistoryDialog
          profile={profile}
          locked={frozen}
          show={showVersion}
          onClose={() => setHistory(false)}
          onRestored={(p) => {
            setHistory(false);
            onSaved(p);
          }}
        />
      )}

      <TrifectaPanel rating={rating} />

      <section className="gh-psection" aria-labelledby="services-h">
        <div className="gh-services-head">
          <h2 id="services-h" className="gh-h2">
            Services
          </h2>
        </div>
        {empty && (
          <p className="gh-secondary">
            Nothing yet. Add a service to choose what Claude can reach in it. Until then Claude can't see anything.
          </p>
        )}
        <div className="gh-scards">
          {hasDrive(s) && (
            <DriveCard profile={profile} rating={rating} frozen={frozen} onEdit={() => onEdit("drive")} />
          )}
          {hasJira(s) && (
            <JiraCard
              profile={profile}
              rating={rating}
              status={status}
              frozen={frozen}
              onEdit={() => onEdit("jira")}
            />
          )}
          {!frozen && missing.length > 0 && <AddServiceCard missing={missing} onEdit={onEdit} />}
        </div>
      </section>
    </>
  );
}

/**
 * The next free place in the services grid, drawn as an outline: the
 * services fill the grid two wide, and this is where the next one goes.
 */
function AddServiceCard({
  missing,
  onEdit,
}: {
  missing: typeof SERVICES;
  onEdit: (service: ServiceId) => void;
}) {
  const inner = (
    <>
      <span className="gh-scard-ghost-plus" aria-hidden="true">
        <PlusIcon width={20} height={20} />
      </span>
      <span className="gh-scard-ghost-title">Add a service</span>
      <span className="gh-secondary gh-small">{missing.map((m) => m.name).join(" or ")}</span>
    </>
  );
  if (missing.length === 1)
    return (
      <button
        type="button"
        className="gh-scard-ghost"
        aria-label={`Add ${missing[0].name}`}
        onClick={() => onEdit(missing[0].id)}
      >
        {inner}
      </button>
    );
  return (
    <Menu
      label="Add a service"
      className="gh-scard-ghost"
      align="start"
      button={inner}
      items={missing.map((svc) => ({ label: svc.name, onSelect: () => onEdit(svc.id) }))}
    />
  );
}

function Dialog({
  title,
  onClose,
  children,
  wide,
}: {
  title: string;
  onClose: () => void;
  children: React.ReactNode;
  wide?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    d?.showModal();
    return () => d?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className={wide ? "gh-dialog gh-dialog--wide" : "gh-dialog"}
      aria-label={title}
      onClose={onClose}
    >
      <div className="gh-dialog-head">
        <h2 className="gh-h2">{title}</h2>
        <button type="button" className="gh-icon-button" aria-label="Close" onClick={onClose}>
          <CloseIcon width={20} height={20} />
        </button>
      </div>
      {children}
    </dialog>
  );
}

/** Renaming changes the name only: no new version, no restart. */
function RenameDialog({
  profile,
  onClose,
  onRenamed,
}: {
  profile: Profile;
  onClose: () => void;
  onRenamed: (p: Profile) => void;
}) {
  const [name, setName] = useState(profile.name);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      onRenamed(await saveProfile({ ...profile, name }));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Dialog title="Rename profile" onClose={onClose}>
      <form className="gh-form" onSubmit={save}>
        <input
          className="gh-jira-input"
          aria-label="Profile name"
          value={name}
          maxLength={80}
          autoFocus
          onChange={(e) => setName(e.target.value)}
        />
        <p className="gh-secondary gh-small">
          Only the name changes. It isn't a new version, and a live session carries on.
        </p>
        {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
        <div className="gh-actions">
          <Button kind="secondary" size="md" type="button" onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" size="md" type="submit" disabled={busy || !name.trim() || name === profile.name}>
            Rename
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function HistoryDialog({
  profile,
  locked,
  show,
  onClose,
  onRestored,
}: {
  profile: Profile;
  locked: boolean;
  show?: number;
  onClose: () => void;
  onRestored: (p: Profile) => void;
}) {
  return (
    <Dialog title="Version history" onClose={onClose} wide>
      <ProfileHistory profile={profile} dirty={false} locked={locked} show={show} onRestored={onRestored} />
    </Dialog>
  );
}
