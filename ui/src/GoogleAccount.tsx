import { Alert, Button } from "@vector-im/compound-web";

import { signIn, type Status } from "./api";

/** Starts sign-in; errors come back through status, so this never throws. */
export const startSignIn = () => void signIn().catch(() => {});
/** Signs in again, asking Google for edit access too. */
export const startEditSignIn = () => void signIn(true).catch(() => {});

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
