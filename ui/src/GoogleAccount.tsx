import { useState } from "react";
import { Alert, Badge, Button } from "@vector-im/compound-web";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";

import { cancelSignIn, signIn, signOut, type GoogleStatus, type Status } from "./api";

/** Starts sign-in; errors come back through status, so this never throws. */
export const startSignIn = () => void signIn().catch(() => {});
/** Signs in again, asking Google for edit access too. */
export const startEditSignIn = () => void signIn(true).catch(() => {});

function initial(s: { name: string; email: string }): string {
  return (s.name || s.email).trim().charAt(0).toUpperCase() || "?";
}

function StatusBadge({ g }: { g: GoogleStatus }) {
  switch (g.state) {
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

/** Connection screen, card 1 (spec 9.4). */
export function GoogleAccountCard({ status }: { status: Status | null }) {
  const [busy, setBusy] = useState(false);
  const [signOutError, setSignOutError] = useState<string | null>(null);
  const g: GoogleStatus = status?.google ?? { state: "signed_out" };

  const doSignOut = async () => {
    setBusy(true);
    setSignOutError(null);
    try {
      await signOut();
    } catch (e) {
      setSignOutError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="gh-card" aria-labelledby="google-h">
      <div className="gh-card-head">
        <h2 id="google-h" className="gh-h2">
          Google account
        </h2>
        <StatusBadge g={g} />
      </div>

      {g.state === "signed_in" && (
        <div className="gh-account">
          <span className="gh-avatar" aria-hidden="true">
            {initial(g)}
          </span>
          <div className="gh-account-text">
            <span className="gh-account-name">{g.name ? `${g.name} · ${g.email}` : g.email}</span>
            <span className="gh-secondary gh-small">
              Claude's calls run as you, so Google logs them under your name
            </span>
          </div>
        </div>
      )}

      {g.state === "needs_sign_in" && (
        <p className="gh-body">
          Google no longer accepts Gatehouse's sign-in for {g.email}. Until you sign in again, every Drive request from
          Claude is refused.
        </p>
      )}
      {g.state === "signed_out" && (
        <p className="gh-body">
          Sign in with the Google account whose Drive you want Claude to use. Gatehouse opens Google's page in your
          browser.
        </p>
      )}
      {g.state === "signing_in" && (
        <p className="gh-body">Finish signing in in your browser. This page updates when you're done.</p>
      )}
      {g.state === "not_configured" && (
        <Alert type="info" title="Sign-in isn't set up in this build">
          This copy of Gatehouse was built without a Google client ID. See docs/release.md.
        </Alert>
      )}

      {status?.google_error && (
        <Alert type="critical" title="Sign-in didn't finish">
          {status.google_error}
        </Alert>
      )}
      {signOutError && (
        <Alert type="critical" title="Couldn't sign out">
          {signOutError}
        </Alert>
      )}

      <ul className="gh-facts">
        <li>
          <span>Read Drive</span>
          <span className="gh-fact-value">
            <span>Granted</span>
            <span className="gh-mono gh-secondary gh-small">drive.readonly</span>
          </span>
        </li>
        <li>
          <span>Change Drive</span>
          {status?.google_can_edit ? (
            <span className="gh-fact-value">
              <span>Granted</span>
              <span className="gh-secondary gh-small">
                Gatehouse can change any file you can. Your profiles decide what Claude may change.
              </span>
              <span className="gh-mono gh-secondary gh-small">drive</span>
            </span>
          ) : (
            <span className="gh-fact-value">
              <span>Not granted</span>
              <span className="gh-secondary gh-small">Asked for when you let a profile edit.</span>
            </span>
          )}
        </li>
        <li>
          <span>Token stored in</span>
          <span className="gh-secondary">macOS Keychain, this app only</span>
        </li>
      </ul>

      <div className="gh-note gh-note--info">
        <InfoIcon width={20} height={20} className="gh-note-icon" />
        <span className="gh-small">
          Google's permission covers everything you can open. Your profiles are enforced by Gatehouse alone, and
          anything it can't place in a folder is refused.
        </span>
      </div>

      <div className="gh-actions">
        {g.state === "signed_in" && (
          <Button kind="secondary" size="md" onClick={doSignOut} disabled={busy}>
            Sign out
          </Button>
        )}
        {(g.state === "signed_out" || g.state === "needs_sign_in") && (
          <Button kind="primary" size="md" onClick={startSignIn}>
            {g.state === "needs_sign_in" ? "Sign in again" : "Sign in with Google"}
          </Button>
        )}
        {g.state === "needs_sign_in" && (
          <Button kind="tertiary" size="md" onClick={doSignOut} disabled={busy}>
            Forget this account
          </Button>
        )}
        {g.state === "signing_in" && (
          <>
            <Button kind="secondary" size="md" onClick={startSignIn}>
              Open the browser again
            </Button>
            <Button kind="tertiary" size="md" onClick={() => void cancelSignIn()}>
              Cancel
            </Button>
          </>
        )}
      </div>
    </section>
  );
}

/** Spec 4.1 step 7: shown on every page while the refresh token is dead. */
export function ReauthBanner({ status }: { status: Status | null }) {
  if (status?.google.state !== "needs_sign_in") return null;
  return (
    <Alert type="critical" title="Sign in to Google again">
      <div className="gh-banner-body">
        <span>
          Google no longer accepts Gatehouse's sign-in for {status.google.email}. Claude's Drive requests are refused
          until you sign in again.
        </span>
        <Button kind="primary" size="md" onClick={startSignIn}>
          Sign in again
        </Button>
      </div>
    </Alert>
  );
}
