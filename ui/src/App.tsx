import { useEffect, useState } from "react";

import { getStatus, inTauri, onStatus, type Status } from "./api";
import { Sidebar, type Page } from "./Sidebar";
import { ConnectionPage } from "./ConnectionPage";
import { NotYetPage } from "./NotYetPage";
import { ProfilesPage } from "./ProfilesPage";
import { ReauthBanner } from "./GoogleAccount";

export function App() {
  const [page, setPage] = useState<Page>("connection");
  const [status, setStatus] = useState<Status | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!inTauri()) {
      setError("Open this page inside the Gatehouse app.");
      return;
    }
    let unlisten: (() => void) | undefined;
    getStatus().then(setStatus, (e) => setError(String(e)));
    onStatus(setStatus).then((u) => (unlisten = u));
    return () => unlisten?.();
  }, []);

  return (
    <div className="gh-app">
      <Sidebar page={page} onNavigate={setPage} />
      <main className="gh-main">
        <ReauthBanner status={status} />
        {page === "connection" && <ConnectionPage status={status} error={error} />}
        {page === "profiles" && <ProfilesPage status={status} />}
        {page === "activity" && (
          <NotYetPage title="Activity" body="The audit log and Activity screen come in milestone M4." />
        )}
        {page === "settings" && <NotYetPage title="Settings" body="There are no settings yet." />}
      </main>
    </div>
  );
}
