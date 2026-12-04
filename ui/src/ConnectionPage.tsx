import { useCallback, useEffect, useState } from "react";
import { Alert, Badge, Button, ToggleInput } from "@vector-im/compound-web";
import CopyIcon from "@vector-im/compound-design-tokens/assets/web/icons/copy";

import { inspectClaudeConfig, writeClaudeConfig, type ConfigInspection, type Status } from "./api";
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
          Claude Desktop starts a small helper that passes its requests to this app. If Gatehouse is closed, every
          request is refused. Gatehouse can add the helper to Claude's config for you, or you can copy it.
        </p>
        <ClaudeConfig status={status} onCopy={copy} copied={copied} />
      </section>

      <OtherWays />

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

const STATE_BADGE: Record<ConfigInspection["state"], [string, "green" | "grey" | "red"]> = {
  up_to_date: ["Set up", "green"],
  not_set_up: ["Not set up", "grey"],
  outdated: ["Points at another copy", "red"],
  no_claude: ["Claude Desktop not found", "grey"],
  unusable: ["Can't change", "red"],
};

/** Reads Claude's config again when the window comes back into focus. */
function useInspection() {
  const [inspection, setInspection] = useState<ConfigInspection | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(
    () =>
      inspectClaudeConfig().then(
        (i) => {
          setInspection(i);
          setError(null);
        },
        (e) => setError(String(e)),
      ),
    [],
  );
  useEffect(() => {
    void reload();
    window.addEventListener("focus", reload);
    return () => window.removeEventListener("focus", reload);
  }, [reload]);
  return { inspection, error, reload };
}

function ClaudeConfig({ status, onCopy, copied }: { status: Status | null; onCopy: () => void; copied: boolean }) {
  const { inspection: i, error, reload } = useInspection();
  const [reviewing, setReviewing] = useState(false);
  const [writing, setWriting] = useState(false);
  const [done, setDone] = useState<{ backup: string | null } | null>(null);
  const [writeError, setWriteError] = useState<string | null>(null);

  const write = async () => {
    if (!i) return;
    setWriting(true);
    setWriteError(null);
    try {
      setDone(await writeClaudeConfig(i.fingerprint));
      setReviewing(false);
    } catch (e) {
      setWriteError(String(e));
      setReviewing(false);
    } finally {
      setWriting(false);
      void reload();
    }
  };

  const canWrite = !!i && (i.state === "not_set_up" || i.state === "outdated") && !!status?.sidecar_found;
  const [label, kind] = i ? STATE_BADGE[i.state] : ["…", "grey" as const];

  return (
    <>
      <div className="gh-card-head">
        <span>Claude's config</span>
        <Badge kind={kind}>{label}</Badge>
      </div>
      {i && <code className="gh-mono gh-small">{i.path}</code>}
      {error && <Alert type="critical" title="Couldn't read Claude's config">{error}</Alert>}
      {i?.state === "no_claude" && (
        <Alert type="info" title="Claude Desktop hasn't been set up here">
          There's no Claude Desktop settings folder yet. Install Claude Desktop and open it once, then come back.
        </Alert>
      )}
      {i?.state === "unusable" && i.problem && <Alert type="critical" title="Gatehouse won't change this file">{i.problem}</Alert>}
      {i?.state === "outdated" && (
        <p className="gh-secondary gh-small">
          Claude's config starts Gatehouse from somewhere else, perhaps an older copy. Update it to point here.
        </p>
      )}
      {writeError && <Alert type="critical" title="Not written">{writeError}</Alert>}
      {done && i?.state === "up_to_date" && (
        <Alert type="success" title="Added to Claude's config">
          Quit Claude Desktop completely (Claude › Quit, or ⌘Q) and open it again to pick it up.
          {done.backup && (
            <>
              {" "}
              The old file is backed up at <code className="gh-mono">{done.backup}</code>.
            </>
          )}
        </Alert>
      )}

      {reviewing && i && (
        <div className="gh-review" aria-label="The change to Claude's config">
          <p className="gh-body">
            This is the whole change. Everything else in the file stays as it is, and the old file is backed up first.
          </p>
          <pre className="gh-code gh-diff">
            {i.diff.map((l, n) => (
              <span key={n} className={`gh-diff-line gh-diff-line--${DIFF_CLASS[l.kind] ?? "same"}`}>
                <span className="gh-diff-mark" aria-hidden="true">
                  {l.kind === "…" ? " " : l.kind}
                </span>
                {l.text}
                {"\n"}
              </span>
            ))}
          </pre>
          <div className="gh-actions">
            <Button kind="primary" size="md" onClick={() => void write()} disabled={writing}>
              {writing ? "Writing…" : "Write it"}
            </Button>
            <Button kind="secondary" size="md" onClick={() => setReviewing(false)} disabled={writing}>
              Cancel
            </Button>
          </div>
        </div>
      )}

      {!reviewing && (
        <>
          <details className="gh-details">
            <summary>The config snippet</summary>
            <pre className="gh-code" aria-label="Claude Desktop config">
              {status?.config_snippet ?? "…"}
            </pre>
          </details>
          {status && !status.sidecar_found && (
            <Alert type="info" title="Helper not found">
              There's no gatehouse-mcp next to this app at {status.sidecar_path}. Run npm run sidecar, or use a
              bundled build.
            </Alert>
          )}
          <div className="gh-actions">
            <Button kind="secondary" size="md" Icon={CopyIcon} onClick={onCopy} disabled={!status}>
              {copied ? "Copied" : "Copy config"}
            </Button>
            <Button
              kind="primary"
              size="md"
              disabled={!canWrite}
              onClick={() => {
                setDone(null);
                setWriteError(null);
                void reload().then(() => setReviewing(true));
              }}
            >
              {i?.state === "up_to_date" ? "Claude's config is up to date" : "Write it to Claude's config…"}
            </Button>
          </div>
        </>
      )}
    </>
  );
}

const DIFF_CLASS: Record<string, string> = { "+": "add", "-": "remove", " ": "same", "…": "fold" };

const MATCHED: Record<string, string> = {
  name: "its name",
  command: "the program it runs",
  args: "its arguments",
};

/** Spec 9.4 card 3: the bypass check. */
function OtherWays() {
  const { inspection: i } = useInspection();
  const found = i?.bypasses ?? [];
  return (
    <section className="gh-card" aria-labelledby="other-h">
      <h2 id="other-h" className="gh-h2">Other ways into Drive</h2>
      <p className="gh-secondary">
        Profiles only hold if Claude has no other way to reach your Drive. Gatehouse checks Claude's config for
        servers that look like one.
      </p>
      {i && i.state !== "no_claude" && i.state !== "unusable" && found.length === 0 && (
        <p className="gh-body">No other servers in Claude's config mention Drive or Google.</p>
      )}
      {found.length > 0 && (
        <Alert type="critical" title={`${found.length === 1 ? "A server" : `${found.length} servers`} in Claude's config may reach Drive`}>
          <ul className="gh-list">
            {found.map((b) => (
              <li key={b.name}>
                <strong>{b.name}</strong>: {MATCHED[b.matched] ?? b.matched} mentions Drive or Google.
              </li>
            ))}
          </ul>
          Claude could use {found.length === 1 ? "it" : "them"} to read files outside the profile, with nothing logged.
          Remove {found.length === 1 ? "it" : "them"} from Claude's config unless you're sure.
        </Alert>
      )}
      <Alert type="critical" title="Turn off Claude's own Google Drive connector">
        Gatehouse can't see Claude's built-in Google Drive connector. If it's on, Claude can read your Drive
        without any profile. In Claude, open Settings › Connectors and disconnect Google Drive.
      </Alert>
    </section>
  );
}
