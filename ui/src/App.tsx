import { useCallback, useEffect, useState } from "react";
import { Alert, Button } from "@vector-im/compound-web";

import { createProfile, getStatus, inTauri, listProfiles, onStatus, type Profile, type Status } from "./api";
import { Sidebar, type Page } from "./Sidebar";
import { ConnectionPage } from "./ConnectionPage";
import { NotYetPage } from "./NotYetPage";
import { ProfileEditor } from "./ProfileEditor";
import { ReauthBanner } from "./GoogleAccount";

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

  useEffect(() => {
    if (!inTauri()) {
      setError("Open this page inside the Gatehouse app.");
      return;
    }
    let unlisten: (() => void) | undefined;
    getStatus().then(setStatus, (e) => setError(String(e)));
    onStatus(setStatus).then((u) => (unlisten = u));
    listProfiles().then(
      (l) => {
        setProfiles(l.profiles);
        setProfilesError(l.error);
      },
      (e) => setProfilesError(String(e)),
    );
    return () => unlisten?.();
  }, []);

  const go = (next: Page) => {
    if (JSON.stringify(next) === JSON.stringify(page)) return;
    if (dirty) setPending(next);
    else setPage(next);
  };

  const create = () =>
    createProfile().then(
      (p) => {
        setProfiles((ps) => [...ps, p]);
        setPage({ kind: "profile", id: p.id });
      },
      (e) => setProfilesError(String(e)),
    );

  const discard = () => {
    const next = pending;
    setPending(null);
    setDirty(false);
    if (next === "new") void create();
    else if (next) setPage(next);
  };

  const onDirty = useCallback((d: boolean) => setDirty(d), []);
  const current = page.kind === "profile" ? profiles.find((p) => p.id === page.id) : undefined;

  return (
    <div className="gh-app">
      <Sidebar
        page={page}
        profiles={profiles}
        canCreate={profilesError === null}
        onNavigate={go}
        onCreate={() => (dirty ? setPending("new") : void create())}
      />
      <main className={page.kind === "profile" ? "gh-main gh-main--wide" : "gh-main"}>
        <ReauthBanner status={status} />
        {pending && (
          <Alert type="info" title="You have unsaved changes">
            <div className="gh-banner-body">
              <span>Leave this profile without saving?</span>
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
        {profilesError && page.kind === "profile" && (
          <Alert type="critical" title="Profiles can't be changed">
            {profilesError}
          </Alert>
        )}
        {page.kind === "connection" && <ConnectionPage status={status} error={error} />}
        {page.kind === "profile" && current && (
          <ProfileEditor
            key={current.id}
            profile={current}
            status={status}
            locked={profilesError !== null}
            onDirty={onDirty}
            onSaved={(p) => setProfiles((ps) => ps.map((x) => (x.id === p.id ? p : x)))}
            onDuplicated={(p) => {
              setProfiles((ps) => [...ps, p]);
              setPage({ kind: "profile", id: p.id });
            }}
            onDeleted={(id) => {
              setProfiles((ps) => ps.filter((x) => x.id !== id));
              setDirty(false);
              setPage({ kind: "connection" });
            }}
          />
        )}
        {page.kind === "activity" && (
          <NotYetPage title="Activity" body="The audit log and Activity screen come in milestone M4." />
        )}
        {page.kind === "settings" && <NotYetPage title="Settings" body="There are no settings yet." />}
      </main>
    </div>
  );
}
