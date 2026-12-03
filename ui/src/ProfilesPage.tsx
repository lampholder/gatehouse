import { Alert, Button } from "@vector-im/compound-web";

import type { Status } from "./api";
import { DriveTree } from "./DriveTree";
import { startSignIn } from "./GoogleAccount";

export function ProfilesPage({ status }: { status: Status | null }) {
  const g = status?.google;
  return (
    <>
      <header className="gh-page-header">
        <h1 className="gh-h1">Profiles</h1>
        <p className="gh-secondary">
          Creating and editing profiles comes in milestone M2. For now you can browse your Drive as Gatehouse sees it.
        </p>
      </header>
      {g?.state === "signed_in" ? (
        <DriveTree key={g.email} />
      ) : g?.state === "needs_sign_in" ? null : (
        <Alert type="info" title="Sign in to Google to browse your Drive">
          <div className="gh-banner-body">
            <span>Gatehouse reads your Drive as you, so it needs you to sign in first.</span>
            {g?.state === "signed_out" && (
              <Button kind="primary" size="md" onClick={startSignIn}>
                Sign in with Google
              </Button>
            )}
          </div>
        </Alert>
      )}
    </>
  );
}
