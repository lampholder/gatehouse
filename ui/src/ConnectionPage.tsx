import { useState } from "react";
import { Alert, Badge, Button, ToggleInput } from "@vector-im/compound-web";
import CopyIcon from "@vector-im/compound-design-tokens/assets/web/icons/copy";

import type { Status } from "./api";
import { GoogleAccountCard } from "./GoogleAccount";

function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

export function ConnectionPage({ status, error }: { status: Status | null; error: string | null }) {
  const [copied, setCopied] = useState(false);

  const copy = async () => {
    if (!status) return;
    await navigator.clipboard.writeText(status.config_snippet);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  const connected = (status?.claude_connections ?? 0) > 0;

  return (
    <>
      <header className="gh-page-header">
        <h1 className="gh-h1">Connection</h1>
        <p className="gh-secondary">
          Gatehouse signs in to Drive as you, and only passes Claude what the live profile allows. Claude never gets a
          Google token of its own.
        </p>
      </header>

      {error && <Alert type="critical" title="Can't reach the Gatehouse core">{error}</Alert>}
      {status?.socket_error && (
        <Alert type="critical" title="Gatehouse isn't listening for Claude">
          {status.socket_error}
        </Alert>
      )}

      <GoogleAccountCard status={status} />

      <section className="gh-card" aria-labelledby="claude-h">
        <div className="gh-card-head">
          <h2 id="claude-h" className="gh-h2">Claude Desktop</h2>
          {connected ? (
            <Badge kind="green">Claude connected</Badge>
          ) : (
            <Badge kind="grey">Not connected</Badge>
          )}
        </div>
        <p className="gh-secondary">
          {status?.last_call_ms
            ? `Last call at ${formatTime(status.last_call_ms)}.`
            : "No calls from Claude since Gatehouse started."}
        </p>
        <p className="gh-body">
          Add this to Claude Desktop's config, then restart Claude Desktop. Claude starts a small helper that passes
          its requests to this app. If Gatehouse is closed, every request is refused.
        </p>
        <pre className="gh-code" aria-label="Claude Desktop config">
          {status?.config_snippet ?? "…"}
        </pre>
        {status && !status.sidecar_found && (
          <Alert type="info" title="Helper not found">
            There's no gatehouse-mcp next to this app at {status.sidecar_path}. Run npm run sidecar, or use a
            bundled build.
          </Alert>
        )}
        <div className="gh-actions">
          <Button kind="secondary" size="md" Icon={CopyIcon} onClick={copy} disabled={!status}>
            {copied ? "Copied" : "Copy config"}
          </Button>
          <Button kind="primary" size="md" disabled>
            Write it to Claude's config
          </Button>
        </div>
        <p className="gh-secondary gh-small">Writing the config for you comes in milestone M5.</p>
      </section>

      <section className="gh-card" aria-labelledby="audit-h">
        <h2 id="audit-h" className="gh-h2">Audit outputs</h2>
        <div className="gh-card-head">
          <span>Local log</span>
          <Badge kind="green">Always on</Badge>
        </div>
        <p className="gh-secondary gh-small">
          One JSON line per event, hash-chained, one file a day. A log shipper can collect it from here. File content
          and search terms are never written.
        </p>
        <code className="gh-mono">{status?.audit?.path ?? "Not available"}</code>
        <label className="gh-toggle-row">
          <ToggleInput disabled checked={false} readOnly />
          <span>
            Post to a Matrix room <span className="gh-secondary gh-small">· Coming later</span>
          </span>
        </label>
      </section>

      <section className="gh-card" aria-labelledby="sock-h">
        <h2 id="sock-h" className="gh-h2">Local socket</h2>
        <p className="gh-secondary">
          Only processes running as you can connect. Gatehouse doesn't listen on the network.
        </p>
        <code className="gh-mono">{status?.socket_path ?? "Not listening"}</code>
      </section>
    </>
  );
}
