// Jira sign-in (Jira handoff 3): the Connection page's card.
import { useState } from "react";
import { Alert, Badge, Button } from "@vector-im/compound-web";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";

import { jiraCancelSignIn, jiraSignIn, jiraSignOut, type JiraStatus, type Status } from "./api";

/** Starts sign-in; errors come back through status, so this never throws. */
export const startJiraSignIn = () => void jiraSignIn().catch(() => {});

function StatusBadge({ j }: { j: JiraStatus }) {
  switch (j.state) {
    case "signed_in":
      return <Badge kind="green">Signed in</Badge>;
    case "needs_sign_in":
      return <Badge kind="red">Sign in again</Badge>;
    case "signing_in":
      return <Badge kind="blue">Waiting for the browser</Badge>;
    default:
      return <Badge kind="grey">Not signed in</Badge>;
  }
}

export function JiraAccountCard({ status }: { status: Status | null }) {
  const [busy, setBusy] = useState(false);
  const [signOutError, setSignOutError] = useState<string | null>(null);
  const j: JiraStatus = status?.jira ?? { state: "signed_out" };

  const doSignOut = async () => {
    setBusy(true);
    setSignOutError(null);
    try {
      await jiraSignOut();
    } catch (e) {
      setSignOutError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="gh-card" aria-labelledby="jira-h">
      <div className="gh-card-head">
        <h2 id="jira-h" className="gh-h2">
          Jira
        </h2>
        <StatusBadge j={j} />
      </div>

      {j.state === "signed_in" && (
        <div className="gh-account">
          <span className="gh-avatar" aria-hidden="true">
            {(j.name.trim().charAt(0) || "?").toUpperCase()}
          </span>
          <div className="gh-account-text">
            <span className="gh-account-name">
              {j.name} · {j.site_name}
            </span>
            <span className="gh-secondary gh-small">{j.site_url}</span>
          </div>
        </div>
      )}
      {j.state === "needs_sign_in" && (
        <p className="gh-body">
          Atlassian no longer accepts Gatehouse's sign-in for {j.name} on {j.site_url}. Until you sign in again, every
          Jira request from Claude is refused.
        </p>
      )}
      {j.state === "signed_out" && (
        <p className="gh-body">
          Sign in to the Jira site you want Claude to read. Atlassian's page opens in your browser: choose one site
          there.
        </p>
      )}
      {j.state === "signing_in" && (
        <p className="gh-body">Finish signing in in your browser. This page updates when you're done.</p>
      )}
      {j.state === "not_configured" && (
        <Alert type="info" title="Jira sign-in isn't set up in this build">
          This copy of Gatehouse was built without an Atlassian client ID. See docs/release.md.
        </Alert>
      )}

      {status?.jira_error && (
        <Alert type="critical" title="Jira sign-in didn't finish">
          {status.jira_error}
        </Alert>
      )}
      {signOutError && (
        <Alert type="critical" title="Couldn't sign out">
          {signOutError}
        </Alert>
      )}

      <ul className="gh-facts">
        <li>
          <span>Read Jira</span>
          <span className="gh-fact-value">
            <span>{j.state === "signed_in" ? "Granted" : "Asked for at sign-in"}</span>
            <span className="gh-mono gh-secondary gh-small">read:jira-work read:jira-user</span>
          </span>
        </li>
        <li>
          <span>Change Jira</span>
          <span className="gh-fact-value">
            <span>Not asked for</span>
            <span className="gh-secondary gh-small">Claude can only read Jira for now.</span>
          </span>
        </li>
        <li>
          <span>Token stored in</span>
          <span className="gh-secondary">macOS Keychain, this app only</span>
        </li>
      </ul>

      <div className="gh-note gh-note--info">
        <InfoIcon width={20} height={20} className="gh-note-icon" />
        <span className="gh-small">
          Atlassian's permission covers every project you can see on the site. Your profiles' projects are enforced by
          Gatehouse alone.
        </span>
      </div>

      <div className="gh-actions">
        {j.state === "signed_in" && (
          <Button kind="secondary" size="md" onClick={doSignOut} disabled={busy}>
            Sign out
          </Button>
        )}
        {(j.state === "signed_out" || j.state === "needs_sign_in") && (
          <Button kind="primary" size="md" onClick={startJiraSignIn}>
            {j.state === "needs_sign_in" ? "Sign in again" : "Sign in to Jira"}
          </Button>
        )}
        {j.state === "needs_sign_in" && (
          <Button kind="tertiary" size="md" onClick={doSignOut} disabled={busy}>
            Forget this account
          </Button>
        )}
        {j.state === "signing_in" && (
          <>
            <Button kind="secondary" size="md" onClick={startJiraSignIn}>
              Open the browser again
            </Button>
            <Button kind="tertiary" size="md" onClick={() => void jiraCancelSignIn()}>
              Cancel
            </Button>
          </>
        )}
      </div>
    </section>
  );
}
