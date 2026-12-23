import { useCallback, useEffect, useRef, useState } from "react";
import { Alert, Button } from "@vector-im/compound-web";

import {
  getStatus,
  inTauri,
  listProfiles,
  onNavigate,
  profileRatings,
  type Rating,
  onProfilesChanged,
  onStatus,
  type Profile,
  type Status,
} from "./api";
import { Sidebar, type Page } from "./Sidebar";
import { ConnectionPage } from "./ConnectionPage";
import { ActivityPage } from "./ActivityPage";
import { SettingsPage } from "./SettingsPage";
import { Changes } from "./ChangeCard";
import { ProfilePage } from "./ProfilePage";
import { EditDrive } from "./EditDrive";
import { EditJira } from "./EditJira";
import { ReauthBanner } from "./GoogleAccount";
import { NewProfileDialog } from "./NewProfileDialog";

/** The tray names pages as "profile:<id>", "activity" or "connection". */
function pageOf(name: string): Page {
  if (name.startsWith("profile:")) return { kind: "profile", id: name.slice(8) };
  if (name.startsWith("blocked:")) {
    const [, id, since] = name.split(":");
    return { kind: "activity", profile: id, blocked: true, since: Number(since) || undefined };
  }
  if (name === "activity" || name === "settings") return { kind: name };
  return { kind: "connection" };
}

export function App() {
  const [page, setPage] = useState<Page>({ kind: "connection" });
  const [status, setStatus] = useState<Status | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [profilesError, setProfilesError] = useState<string | null>(null);
  const [dirty, setDirty] = useState(false);
  /** Where to go once the user says to discard unsaved changes, or "new"
   * to create a profile then. */
  const [pending, setPending] = useState<Page | "new" | null>(null);
  /** A profile just created or duplicated, until the user moves on. */
  /** The "Name this profile" dialog is open. */
  const [naming, setNaming] = useState(false);
  const [ratings, setRatings] = useState<Record<string, Rating>>({});
  /** The sidebar's Red pills: the same ratings as the profile pages. */
  const loadRatings = useCallback(() => {
    profileRatings().then(setRatings, () => {});
  }, []);
  useEffect(() => {
    if (inTauri()) loadRatings();
  }, [profiles, status?.session?.profile_id, loadRatings]);

  useEffect(() => {
    if (!inTauri()) {
      setError("Open this page inside the Gatehouse app.");
      return;
    }
    const load = () =>
      listProfiles().then(
        (l) => {
          setProfiles(l.profiles);
          setProfilesError(l.error);
        },
        (e) => setProfilesError(String(e)),
      );
    getStatus().then(setStatus, (e) => setError(String(e)));
    void load();
    const unlisten = [
      onStatus(setStatus),
      // Another window (the tray) changed something: reload.
      onProfilesChanged(load),
      // An empty name (the popup's "Open Gatehouse") keeps the page as it was.
      onNavigate((p) => p && goRef.current(pageOf(p))),
    ];
    return () => unlisten.forEach((u) => u.then((f) => f()));
  }, []);

  const go = (next: Page) => {
    if (JSON.stringify(next) === JSON.stringify(page)) return;
    if (dirty) setPending(next);
    else setPage(next);
  };
  const goRef = useRef(go);
  goRef.current = go;

  // Ask for a name; the profile is made when you confirm.
  const create = () => setNaming(true);
  const created = (p: Profile) => {
    setNaming(false);
    setProfiles((ps) => [...ps, p]);
    setPage({ kind: "profile", id: p.id });
  };

  const discard = () => {
    const next = pending;
    setPending(null);
    setDirty(false);
    if (next === "new") void create();
    else if (next) setPage(next);
  };

  const onDirty = useCallback((d: boolean) => setDirty(d), []);
  const current =
    page.kind === "profile" || page.kind === "edit" ? profiles.find((p) => p.id === page.id) : undefined;
  const saved = (p: Profile) => setProfiles((ps) => ps.map((x) => (x.id === p.id ? p : x)));

  return (
    <div className="gh-app">
      <Sidebar
        page={page}
        profiles={profiles}
        ratings={ratings}
        status={status}
        canCreate={profilesError === null}
        onNavigate={go}
        onCreate={() => (dirty ? setPending("new") : void create())}
      />
      <main
        className={
          page.kind === "activity"
            ? "gh-main gh-main--wide gh-main--fill"
            : page.kind === "profile"
              ? "gh-main gh-main--wide"
              : page.kind === "edit"
                ? "gh-main gh-main--wide gh-main--edit"
                : "gh-main"
        }
      >
        <ReauthBanner status={status} />
        {status?.audit && !status.audit.intact && (
          <Alert type="critical" title="The audit log's hash chain is broken">
            <div className="gh-banner-body">
              <span>
                {status.audit.problem}. Entries from there on can't be trusted. Gatehouse keeps logging, and the break
                is recorded in the log itself.
              </span>
              {page.kind !== "activity" && (
                <Button kind="secondary" size="md" onClick={() => go({ kind: "activity" })}>
                  Open Activity
                </Button>
              )}
            </div>
          </Alert>
        )}
        {status && <Changes changes={status.approvals} />}
        {status?.audit?.write_error && (
          <Alert type="critical" title="Gatehouse can't write its audit log">
            {status.audit.write_error}. Every call from Claude is refused until it can. Check there's space on the disk
            and that {status.audit.path ?? "the audit folder"} can be written to.
          </Alert>
        )}
        {pending && (
          <Alert type="info" title="You have unsaved changes">
            <div className="gh-banner-body">
              <span>Leave without saving?</span>
              <div className="gh-actions">
                <Button kind="secondary" size="md" onClick={() => setPending(null)}>
                  Keep editing
                </Button>
                <Button kind="primary" size="md" destructive onClick={discard}>
                  Discard changes
                </Button>
              </div>
            </div>
          </Alert>
        )}
        {profilesError && (page.kind === "profile" || page.kind === "edit") && (
          <Alert type="critical" title="Profiles can't be changed">
            {profilesError}
          </Alert>
        )}
        {page.kind === "connection" && <ConnectionPage status={status} error={error} />}
        {page.kind === "profile" && current && (
          <ProfilePage
            key={current.id}
            profile={current}
            status={status}
            locked={profilesError !== null}
            showVersion={page.version}
            onEdit={(service) => go({ kind: "edit", id: current.id, service })}
            onSaved={saved}
            onRated={loadRatings}
            onActivity={() => go({ kind: "activity", profile: current.id })}
            onDuplicated={(p) => {
              setProfiles((ps) => [...ps, p]);
              setPage({ kind: "profile", id: p.id });
            }}
          />
        )}
        {page.kind === "edit" && current && page.service === "drive" && (
          <EditDrive
            key={current.id}
            profile={current}
            status={status}
            locked={profilesError !== null}
            onBack={() => go({ kind: "profile", id: current.id })}
            onDirty={onDirty}
            onSaved={saved}
          />
        )}
        {page.kind === "edit" && current && page.service === "jira" && (
          <EditJira
            key={current.id}
            profile={current}
            status={status}
            locked={profilesError !== null}
            onBack={() => go({ kind: "profile", id: current.id })}
            onDirty={onDirty}
            onSaved={saved}
          />
        )}
        {page.kind === "activity" && (
          <ActivityPage
            key={`${page.profile ?? ""}:${page.since ?? ""}`}
            status={status}
            profiles={profiles}
            initialProfile={page.profile ?? null}
            initialShow={page.blocked ? "blocked" : "all"}
            initialSince={page.since ?? null}
            onOpenVersion={(id, version) => go({ kind: "profile", id, version })}
          />
        )}
        {page.kind === "settings" && <SettingsPage />}
      </main>
      {naming && <NewProfileDialog onClose={() => setNaming(false)} onCreated={created} />}
    </div>
  );
}
