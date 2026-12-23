// Connection, card 1 (Jira handoff 7, screen 06): every service Gatehouse
// signs in to, one row each, with the account, what Gatehouse may do there,
// and signing in and out.
import { useEffect, useState, type ReactNode } from "react";
import { Alert, Badge, Button } from "@vector-im/compound-web";
import InfoIcon from "@vector-im/compound-design-tokens/assets/web/icons/info";
import PlusIcon from "@vector-im/compound-design-tokens/assets/web/icons/plus";

import {
  findJiraGroups,
  jiraColleagueGroup,
  setJiraColleagueGroup,
  type ColleagueGroup,
  cancelSignIn,
  jiraCancelSignIn,
  jiraSignOut,
  signOut,
  type GoogleStatus,
  type JiraStatus,
  type Status,
} from "./api";
import { startSignIn } from "./GoogleAccount";
import { startJiraSignIn } from "./JiraAccount";
import { SERVICES } from "./services";

type State = GoogleStatus["state"] | JiraStatus["state"];

function StatusBadge({ state }: { state: State }) {
  switch (state) {
    case "signed_in":
      return <Badge kind="green">Signed in</Badge>;
    case "needs_sign_in":
      return <Badge kind="red">Sign in again</Badge>;
    case "signing_in":
      return <Badge kind="blue">Waiting for the browser</Badge>;
    case "not_configured":
      return <Badge kind="grey">Not in this build</Badge>;
    default:
      return <Badge kind="grey">Not signed in</Badge>;
  }
}

/** One service: a row, then anything about it that needs saying. */
function ServiceRow({
  id,
  state,
  account,
  scopes,
  scopesTitle,
  onSignIn,
  onSignOut,
  onCancel,
  busy,
  children,
}: {
  id: "drive" | "jira";
  state: State;
  account: string | null;
  scopes: string[];
  scopesTitle: string;
  onSignIn: () => void;
  onSignOut: () => void;
  onCancel: () => void;
  busy: boolean;
  children?: ReactNode;
}) {
  const svc = SERVICES.find((s) => s.id === id)!;
  return (
    <li className="gh-svc">
      <div className="gh-svc-row">
        <span className="gh-svc-icon" aria-hidden="true">
          {svc.icon}
        </span>
        <span className="gh-svc-name">{svc.name}</span>
        <span className="gh-svc-account gh-secondary">{account ?? ""}</span>
        <span className="gh-svc-scopes gh-mono gh-secondary gh-small" title={scopesTitle}>
          {scopes.join(" ")}
        </span>
        <span className="gh-svc-badge">
          <StatusBadge state={state} />
        </span>
        <span className="gh-svc-action">
          {state === "signed_in" && (
            <button type="button" className="gh-link" disabled={busy} onClick={onSignOut}>
              Sign out
            </button>
          )}
          {(state === "signed_out" || state === "needs_sign_in") && (
            <Button kind={state === "needs_sign_in" ? "primary" : "secondary"} size="md" onClick={onSignIn}>
              {state === "needs_sign_in" ? "Sign in again" : "Sign in"}
            </Button>
          )}
          {state === "signing_in" && (
            <button type="button" className="gh-link" onClick={onCancel}>
              Cancel
            </button>
          )}
        </span>
      </div>
      {children}
    </li>
  );
}

/** A sign-out that reports its own failure. */
function useSignOut(run: () => Promise<unknown>) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const go = async () => {
    setBusy(true);
    setError(null);
    try {
      await run();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, go };
}

function Notes({
  state,
  needs,
  signingIn,
  notConfigured,
  error,
  signOutError,
  onForget,
  onReopen,
  busy,
}: {
  state: State;
  needs: string;
  signingIn: boolean;
  notConfigured: string;
  error: string | null | undefined;
  signOutError: string | null;
  onForget: () => void;
  onReopen: () => void;
  busy: boolean;
}) {
  return (
    <>
      {state === "needs_sign_in" && (
        <p className="gh-svc-note gh-small">
          {needs}{" "}
          <button type="button" className="gh-link" disabled={busy} onClick={onForget}>
            Forget this account
          </button>
        </p>
      )}
      {signingIn && (
        <p className="gh-svc-note gh-secondary gh-small">
          Finish signing in in your browser. This page updates when you're done.{" "}
          <button type="button" className="gh-link" onClick={onReopen}>
            Open the browser again
          </button>
        </p>
      )}
      {state === "not_configured" && <p className="gh-svc-note gh-secondary gh-small">{notConfigured}</p>}
      {error && (
        <Alert type="critical" title="Sign-in didn't finish">
          {error}
        </Alert>
      )}
      {signOutError && (
        <Alert type="critical" title="Couldn't sign out">
          {signOutError}
        </Alert>
      )}
    </>
  );
}

const domain = (email: string) => email.split("@")[1] ?? email;
const host = (url: string) => url.replace(/^https?:\/\//, "").replace(/\/$/, "");

function GoogleRow({ status }: { status: Status | null }) {
  const g: GoogleStatus = status?.google ?? { state: "signed_out" };
  const out = useSignOut(signOut);
  const signedIn = g.state === "signed_in" || g.state === "needs_sign_in";
  const edit = !!status?.google_can_edit;
  return (
    <ServiceRow
      id="drive"
      state={g.state}
      account={g.state === "signed_in" ? `${g.name || g.email} · ${domain(g.email)}` : g.state === "needs_sign_in" ? g.email : null}
      scopes={signedIn ? (edit ? ["drive.readonly", "drive"] : ["drive.readonly"]) : []}
      scopesTitle={
        edit
          ? "Gatehouse can read and change any file you can. Your profiles decide what Claude may do."
          : "Gatehouse can read any file you can. Changing files is asked for when you let a profile edit."
      }
      onSignIn={startSignIn}
      onSignOut={() => void out.go()}
      onCancel={() => void cancelSignIn()}
      busy={out.busy}
    >
      <Notes
        state={g.state}
        needs={`Google no longer accepts Gatehouse's sign-in${g.state === "needs_sign_in" ? ` for ${g.email}` : ""}. Until you sign in again, every Drive request from Claude is refused.`}
        signingIn={g.state === "signing_in"}
        notConfigured="This copy of Gatehouse was built without a Google client ID. See docs/release.md."
        error={status?.google_error}
        signOutError={out.error}
        onForget={() => void out.go()}
        onReopen={startSignIn}
        busy={out.busy}
      />
    </ServiceRow>
  );
}

function JiraRow({ status }: { status: Status | null }) {
  const j: JiraStatus = status?.jira ?? { state: "signed_out" };
  const out = useSignOut(jiraSignOut);
  const write = j.state === "signed_in" && j.can_write;
  return (
    <ServiceRow
      id="jira"
      state={j.state}
      account={j.state === "signed_in" || j.state === "needs_sign_in" ? `${j.name} · ${host(j.site_url)}` : null}
      scopes={
        j.state === "signed_in" || j.state === "needs_sign_in"
          ? write
            ? ["read:jira-work", "write:jira-work"]
            : ["read:jira-work"]
          : []
      }
      scopesTitle={
        write
          ? "Gatehouse can read and change anything you can see on the site. Your profiles decide what Claude may do."
          : "Gatehouse can read anything you can see on the site. Changing Jira is asked for when you let a profile write."
      }
      onSignIn={startJiraSignIn}
      onSignOut={() => void out.go()}
      onCancel={() => void jiraCancelSignIn()}
      busy={out.busy}
    >
      <Notes
        state={j.state}
        needs={
          j.state === "needs_sign_in"
            ? `Atlassian no longer accepts Gatehouse's sign-in for ${j.name} on ${host(j.site_url)}. Until you sign in again, every Jira request from Claude is refused.`
            : ""
        }
        signingIn={j.state === "signing_in"}
        notConfigured="This copy of Gatehouse was built without an Atlassian client ID. See docs/release.md."
        error={status?.jira_error}
        signOutError={out.error}
        onForget={() => void out.go()}
        onReopen={startJiraSignIn}
        busy={out.busy}
      />
      {j.state === "signed_in" && <ColleagueGroupPicker />}
    </ServiceRow>
  );
}

/** The Jira group whose members Claude may assign and @mention, with
 * approval (Jira write handoff 4.5). An email suffix isn't enough:
 * partners and guests have accounts too. */
function ColleagueGroupPicker() {
  const [group, setGroup] = useState<ColleagueGroup | null>(null);
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<{ group_id: string; name: string }[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    jiraColleagueGroup().then(setGroup, () => {});
  }, []);
  const search = () => {
    if (!query.trim()) return;
    setError(null);
    findJiraGroups(query).then(setFound, (e) => setError(String(e)));
  };
  const choose = async (g: { group_id: string; name: string } | null) => {
    setBusy(true);
    setError(null);
    try {
      await setJiraColleagueGroup(g);
      setGroup(await jiraColleagueGroup());
      setFound(null);
      setQuery("");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="gh-colleagues">
      <div className="gh-colleagues-head">
        <span className="gh-svc-name">Colleagues</span>
        <span className="gh-secondary gh-small">
          {group
            ? `Members of ${group.name}. Claude may assign and @mention only them, and only with your approval.`
            : "Choose the Jira group of your colleagues. Until you do, Claude can't assign, reassign or @mention anyone."}
        </span>
      </div>
      <div className="gh-colleagues-row">
        {group && (
          <button type="button" className="gh-link" disabled={busy} onClick={() => void choose(null)}>
            Clear
          </button>
        )}
        <input
          className="gh-jira-input"
          placeholder={group ? "Find another group" : "Find a group, such as staff"}
          aria-label="Find a Jira group"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && search()}
        />
        <Button kind="secondary" size="md" disabled={!query.trim()} onClick={search}>
          Find
        </Button>
      </div>
      {found && (
        <ul className="gh-colleagues-found">
          {found.length === 0 && <li className="gh-secondary gh-small">No group matches.</li>}
          {found.map((g) => (
            <li key={g.group_id}>
              <button type="button" className="gh-link" disabled={busy} onClick={() => void choose(g)}>
                {g.name}
              </button>
            </li>
          ))}
        </ul>
      )}
      {error && <p className="gh-note gh-note--critical gh-small">{error}</p>}
    </div>
  );
}

export function ServicesCard({ status }: { status: Status | null }) {
  return (
    <section className="gh-card" aria-labelledby="services-h">
      <div className="gh-card-head gh-card-head--wrap">
        <h2 id="services-h" className="gh-h2">
          1. Services
        </h2>
        <span className="gh-secondary gh-small">
          Each service signs in as you, separately, with its own token in the macOS Keychain.
        </span>
      </div>
      <ul className="gh-svcs">
        <GoogleRow status={status} />
        <JiraRow status={status} />
      </ul>
      <div className="gh-svc-add" aria-disabled="true">
        <span className="gh-svc-add-icon" aria-hidden="true">
          <PlusIcon width={20} height={20} />
        </span>
        <span className="gh-svc-add-text">
          <span className="gh-svc-name">Add a service</span>
          <span className="gh-secondary gh-small">
            More are planned. Each service brings its own scope editor, tools and risk labels. Profiles pick from all
            of them.
          </span>
        </span>
      </div>
      <div className="gh-note gh-note--info">
        <InfoIcon width={20} height={20} className="gh-note-icon" />
        <span className="gh-small">
          Google and Atlassian permissions cover everything you can open. Your profiles are enforced by Gatehouse
          alone, and anything it can't place is refused.
        </span>
      </div>
    </section>
  );
}
