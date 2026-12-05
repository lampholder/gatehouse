import { useEffect, useState } from "react";
import { Alert, Button } from "@vector-im/compound-web";

import { auditFolder, chooseAuditFolder, resetAuditFolder, showAuditFolder, type AuditFolder } from "./api";

export function SettingsPage() {
  const [folder, setFolder] = useState<AuditFolder | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [moved, setMoved] = useState(false);

  useEffect(() => {
    auditFolder().then(setFolder, (e) => setError(String(e)));
  }, []);

  const run = async (move: () => Promise<AuditFolder | null>) => {
    setBusy(true);
    setError(null);
    setMoved(false);
    try {
      const f = await move();
      if (f) {
        setFolder(f);
        setMoved(true);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <header className="gh-page-header">
        <h1 className="gh-h1">Settings</h1>
      </header>

      <section className="gh-card" aria-labelledby="audit-h">
        <h2 id="audit-h" className="gh-h2">Audit log folder</h2>
        <p className="gh-secondary">
          Gatehouse writes one JSON line per event, hash-chained, one file a day. Point a log shipper at this folder to
          collect it. File content and search terms are never written.
        </p>
        <code className="gh-mono">{folder?.path ?? "Not written to disk"}</code>
        {folder && !folder.is_default && folder.default_path && (
          <p className="gh-secondary gh-small">
            The default is <code className="gh-mono">{folder.default_path}</code>.
          </p>
        )}
        {error && (
          <Alert type="critical" title="The log didn't move">
            {error}
          </Alert>
        )}
        {moved && (
          <Alert type="success" title="Moved">
            The whole log is in the new folder, and Gatehouse writes there from now on.
          </Alert>
        )}
        <div className="gh-actions">
          <Button kind="secondary" size="md" disabled={busy || !folder?.path} onClick={() => run(chooseAuditFolder)}>
            {busy ? "Moving…" : "Change…"}
          </Button>
          {folder && !folder.is_default && (
            <Button kind="tertiary" size="md" disabled={busy} onClick={() => run(resetAuditFolder)}>
              Use the default
            </Button>
          )}
          <Button
            kind="tertiary"
            size="md"
            disabled={!folder?.path}
            onClick={() => void showAuditFolder().catch((e) => setError(String(e)))}
          >
            Show in Finder
          </Button>
        </div>
      </section>
    </>
  );
}
