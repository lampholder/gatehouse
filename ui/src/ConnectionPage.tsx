import { useCallback, useEffect, useState } from "react";
import { Alert, Badge, Button } from "@vector-im/compound-web";
import CheckCircleIcon from "@vector-im/compound-design-tokens/assets/web/icons/check-circle-solid";
import CopyIcon from "@vector-im/compound-design-tokens/assets/web/icons/copy";

import { inspectClaudeConfig, writeClaudeConfig, type ConfigInspection, type Status } from "./api";
import { ServicesCard } from "./ServicesList";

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
          Gatehouse signs in to each service as you, and only passes Claude what the live profile allows. Claude never
          gets a token of its own.
        </p>
      </header>

      {error && <Alert type="critical" title="Can't reach the Gatehouse core">{error}</Alert>}
      {status?.socket_error && (
        <Alert type="critical" title="Gatehouse isn't listening for Claude">
          {status.socket_error}
        </Alert>
      )}

      <ServicesCard status={status} />

      <div className="gh-conn-grid">
      <section className="gh-card" aria-labelledby="claude-h">
        <div className="gh-card-head">
          <h2 id="claude-h" className="gh-h2">2. Claude Desktop</h2>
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
      </div>

      <section className="gh-card" aria-labelledby="sock-h">
        <h2 id="sock-h" className="gh-h2">4. Local socket</h2>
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
  const [checkedAt, setCheckedAt] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(
    () =>
      inspectClaudeConfig().then(
        (i) => {
          setInspection(i);
          setCheckedAt(Date.now());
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
  return { inspection, checkedAt, error, reload };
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

const SERVICE_NAME: Record<string, string> = { drive: "Drive or Google", jira: "Jira or Atlassian" };
/** Where "I've turned them off" is remembered, on this Mac. */
const CONNECTORS_OFF = "gh-connectors-off";

/** Spec 9.4 card 3 and Jira handoff 7: the bypass check, and the built-in
 * connectors Gatehouse can't see. */
function OtherWays() {
  const { inspection: i, checkedAt } = useInspection();
  const found = i?.bypasses ?? [];
  const [off, setOff] = useState(() => localStorage.getItem(CONNECTORS_OFF) !== null);
  const setConnectorsOff = (v: boolean) => {
    if (v) localStorage.setItem(CONNECTORS_OFF, new Date().toISOString());
    else localStorage.removeItem(CONNECTORS_OFF);
    setOff(v);
  };
  const warn = found.length > 0 || !off;
  return (
    <section className={warn ? "gh-card gh-card--critical" : "gh-card"} aria-labelledby="other-h">
      <h2 id="other-h" className="gh-h2">3. Other ways in</h2>
      {i && i.state !== "no_claude" && i.state !== "unusable" && found.length === 0 && (
        <p className="gh-checked">
          <CheckCircleIcon width={20} height={20} className="gh-checked-icon" aria-hidden="true" />
          <span>
            <span className="gh-checked-title">No other Drive or Jira servers in Claude's config</span>
            {checkedAt && <span className="gh-secondary gh-small">Checked {formatTime(checkedAt)}</span>}
          </span>
        </p>
      )}
      {found.length > 0 && (
        <Alert type="critical" title={`${found.length === 1 ? "A server" : `${found.length} servers`} in Claude's config may reach Drive or Jira`}>
          <ul className="gh-list">
            {found.map((b) => (
              <li key={`${b.service}:${b.name}`}>
                <strong>{b.name}</strong>: {MATCHED[b.matched] ?? b.matched} mentions {SERVICE_NAME[b.service] ?? b.service}.
              </li>
            ))}
          </ul>
          Claude could use {found.length === 1 ? "it" : "them"} to reach things outside the profile, with nothing
          logged. Remove {found.length === 1 ? "it" : "them"} from Claude's config unless you're sure.
        </Alert>
      )}
      {off ? (
        <p className="gh-secondary gh-small">
          You said Claude's built-in Google Drive and Atlassian connectors are off. Gatehouse can't check that
          itself.{" "}
          <button type="button" className="gh-link" onClick={() => setConnectorsOff(false)}>
            Show the warnings again
          </button>
        </p>
      ) : (
        <>
          <Alert type="critical" title="Gatehouse can't see Claude's built-in Google Drive connector">
            If it's on, Claude can read your whole Drive as you, and none of these profiles apply. Turn it off in
            Claude's connector settings. To enforce this for everyone, an organisation Owner can turn it off for the
            whole organisation.
          </Alert>
          <Alert type="critical" title="Gatehouse can't see Claude's built-in Atlassian connector">
            Same problem for Jira. This one has an organisation-wide fix: an Atlassian admin can remove Claude from the
            Rovo MCP server's allowed domains, which leaves Gatehouse as the only way in.
          </Alert>
          <Button kind="secondary" size="md" onClick={() => setConnectorsOff(true)}>
            I've turned them off
          </Button>
        </>
      )}
    </section>
  );
}
