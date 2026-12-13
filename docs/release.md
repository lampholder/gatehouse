# Signed macOS releases

Releases are built by `.github/workflows/release.yml` when a `v*` tag is
pushed. The workflow builds Apple silicon and Intel bundles, signs the app
**and the `gatehouse-mcp` sidecar** with a Developer ID certificate and the
hardened runtime, notarises and staples them, verifies the result, and
attaches the `.dmg` files to a **draft** GitHub release.

`.github/workflows/ci.yml` runs fmt, clippy and tests on macOS and Linux for
every pull request. It never sees signing secrets.

## One-time setup

### 1. Apple Developer Program

You need a paid Apple Developer Program membership. A free account can sign
but can't notarise, so Gatehouse would still be blocked by Gatekeeper.

**Decision (2026-12-02): the proof of concept is signed with the owner's
personal Apple Developer account.** With an individual membership you are the
Account Holder, so you can do every step below yourself. The certificate
name, and so what macOS shows as the developer, will be your own name.

Moving to Element's organisation team later means:
- a new certificate and Team ID, and new values for the signing secrets;
- the Keychain entry holding the Google refresh token is tied to the signing
  identity, so after the switch macOS will ask for access once or users will
  need to sign in again;
- the spec 3.3 hardening (sidecar signature must match our Team ID) should
  read the Team ID from the app's own signature at runtime, not hard-code it,
  so the switch needs no code change.

### 2. Developer ID Application certificate

Only the team's **Account Holder** can create Developer ID certificates.

1. On a Mac: Keychain Access → Certificate Assistant → *Request a Certificate
   From a Certificate Authority*. Use a team email address, choose *Saved to
   disk*.
2. In [Certificates, IDs & Profiles](https://developer.apple.com/account/resources/certificates/list),
   create a **Developer ID Application** certificate (G2 Sub-CA) from that
   request. Download the `.cer` and double-click it to install it.
3. In Keychain Access → *My Certificates*, expand the certificate to check its
   private key is there, then right-click → *Export…* → `.p12`. Set a strong
   password.
4. Encode it: `openssl base64 -A -in Gatehouse.p12 -out Gatehouse.p12.b64`
5. Find the signing identity:
   `security find-identity -v -p codesigning`. It looks like
   `Developer ID Application: Element Ltd (ABCDE12345)`.

Store the `.p12` and its password in the team password manager. Delete the
local copies once they're in GitHub.

### 3. Notarisation credentials (Apple ID)

Gatehouse notarises with an Apple ID and an app-specific password, the same
method as Wigwag.

1. At [account.apple.com](https://account.apple.com) → Sign-In and Security →
   App-Specific Passwords, create one labelled `Gatehouse CI`. Use a new one
   rather than Wigwag's, so either can be revoked on its own.
2. Your Team ID is on the [membership page](https://developer.apple.com/account#MembershipDetailsCard).
   It's the same as Wigwag's.

(An App Store Connect API key would also work and isn't tied to a person's
Apple ID. Switching needs `APPLE_API_ISSUER`, `APPLE_API_KEY` and
`APPLE_API_KEY_PATH` in the workflow instead. Never set both sets: the bundler
uses `APPLE_ID` whenever it is set, even if it's empty.)

### 4. GitHub environment and secrets

In the repository: Settings → Environments → **New environment** named
`release`.

- **Required reviewers**: add yourself (and whoever else may release). Every
  signed build then waits for an approval before it can read the secrets.
- **Deployment branches and tags**: *Selected branches and tags* → add a tag
  rule `v*`, so no other ref can use the environment.
- **Environment secrets** (not repository secrets):

| Secret | Value | Same as Wigwag? |
|---|---|---|
| `APPLE_CERTIFICATE` | Base64 of the Developer ID `.p12` | Yes |
| `APPLE_CERTIFICATE_PASSWORD` | The `.p12` export password | Yes |
| `APPLE_SIGNING_IDENTITY` | e.g. `Developer ID Application: Tom Lant (ABCDE12345)` | Yes |
| `APPLE_ID` | Your Apple ID email | Yes |
| `APPLE_PASSWORD` | The `Gatehouse CI` app-specific password | No, a new one |
| `APPLE_TEAM_ID` | Your Team ID | Yes |
| `GOOGLE_CLIENT_ID` | The OAuth client ID (`….apps.googleusercontent.com`) | No |
| `GOOGLE_CLIENT_SECRET` | The OAuth client secret | No |
| `ATLASSIAN_CLIENT_ID` | The Atlassian OAuth 2.0 (3LO) app's client ID | No |
| `ATLASSIAN_CLIENT_SECRET` | That app's secret | No |

The Google values come from the Desktop-app OAuth client (step 5). The workflow refuses to build a release without them. The Atlassian ones come from step 6; without them the workflow only warns, and that build can't sign in to Jira.

GitHub secrets can't be read back, so these come from wherever you kept the
originals (password manager, or Keychain Access for the `.p12`), not from the
Wigwag repo.

Don't copy Wigwag's `TAURI_SIGNING_PRIVATE_KEY`. That's the updater key, and
each app needs its own (see "Later").

Also add a tag ruleset (Settings → Rules → Rulesets → New tag ruleset,
target `v*`) that restricts creation, so only people allowed to release can
trigger the workflow.

### 5. Google OAuth client

Spec 4.2, done once:

1. In [Google Cloud Console](https://console.cloud.google.com), create a
   project (e.g. "Gatehouse PoC") and enable the **Google Drive API** and
   the **Google Sheets API** and the **Google Docs API**. `read_file` reads
   every tab of a Sheet through the Sheets API (Drive's CSV export only
   gives the first tab); `edit_doc` uses the Docs API. Neither needs a
   scope of its own.
2. **Google Auth Platform → Branding / Audience**: user type **External**,
   publishing status **Testing**. Add every person who will sign in as a
   **test user**.
3. **Data access**: optional while the app is in Testing. Gatehouse asks
   for `…/auth/drive.readonly` at sign-in, and `…/auth/drive` only when
   someone clicks "Give edit access"; test users can grant both without
   them being listed here (the proof of concept has run that way). List
   both before submitting the app for verification or making it Internal.
   If a sign-in is ever refused over a scope, adding it here is the fix.
4. **Clients → Create client**, type **Desktop app**. Copy the ID and secret.
5. Put them in the `release` environment as `GOOGLE_CLIENT_ID` and
   `GOOGLE_CLIENT_SECRET`, and in `.env.local` for local builds (copy
   `.env.local.example`).

In Testing mode Google expires refresh tokens after 7 days, so expect the
"Sign in to Google again" banner weekly. Only listed test users can sign in,
and they'll see an "unverified app" screen. Both are expected for the
proof of concept.

The client secret ends up in the app binary. That's normal for desktop
OAuth clients (PKCE protects the exchange), but it is still kept out of git.

### 6. Atlassian OAuth app (Jira)

Done once, in the [Atlassian developer console](https://developer.atlassian.com/console/myapps/):

1. **Create → OAuth 2.0 integration**. Keep it private (not distributed).
2. **Permissions → Jira API**: add the classic scopes `read:jira-work` and
   `read:jira-user`. Gatehouse also asks for `offline_access`, which needs no
   setting.
   - **Only to let profiles comment or set labels:** also `write:jira-work`.
     Gatehouse asks for it only from "Give permission" on a profile's Jira
     edit screen. Without it that sign-in fails and Claude can't change
     Jira; reading is unaffected.
   - **Only for comments in service desk projects:** under **Jira Service
     Management API**, `write:servicedesk-request`, and set the `release`
     environment's variable (not secret) `GATEHOUSE_JIRA_SERVICE_DESK` to
     `1`. Gatehouse then asks for it alongside `write:jira-work`. Both are
     needed: asking for a scope the app doesn't have makes the whole
     sign-in fail. Without them, comments in service desk projects fail
     (nothing is posted, never a public comment) and everything else works.
     Our own builds leave it off for now, out of caution.
3. **Authorization**: callback URL exactly `http://localhost:51735/callback`.
   Gatehouse listens on that port only while a sign-in is in progress.
4. **Settings**: copy the client ID and secret into the `release`
   environment as `ATLASSIAN_CLIENT_ID` and `ATLASSIAN_CLIENT_SECRET`. For a
   local build, `.env.local` takes them too, but needn't have them.

At sign-in, choose one site on Atlassian's consent page. Gatehouse works
with exactly one site per sign-in, and refuses a grant for none or several.
Atlassian has no PKCE for this flow, so the secret protects the exchange;
like Google's, it ends up in the app binary and stays out of git.

### Why it's set up this way

- Secrets are scoped to an environment with required reviewers, so a PR or
  a stray workflow can't reach them. (Wigwag uses repository secrets; an
  environment is worth it here because Gatehouse guards Drive access.)
- Third-party actions are pinned to commit SHAs, not tags. Update them on
  purpose, checking the diff.
- The release job has no build cache, so a cache written by a PR build can't
  end up in a signed binary.
- The bundler imports the certificate into a temporary keychain that is
  thrown away with the runner.

## Cutting a release

1. Bump the version in all three places, keeping them the same:
   `src-tauri/tauri.conf.json`, `Cargo.toml` (`[workspace.package]`), and
   `package.json`.
2. Merge to `main`, then tag and push:
   ```sh
   git tag v0.1.0
   git push origin v0.1.0
   ```
3. Approve the `release` deployment in the Actions tab.
4. The workflow fails early if the tag doesn't match `tauri.conf.json`. When
   it finishes, a draft release has a `.dmg` for each architecture.
5. On a Mac, download the `.dmg`, open the app, and check
   `spctl --assess --verbose /Applications/Gatehouse.app` says
   *accepted, source=Notarized Developer ID*. Then publish the draft.

## Checking a build locally

With the certificate in your login keychain:

```sh
APPLE_SIGNING_IDENTITY="Developer ID Application: …" npm run tauri build -- --target aarch64-apple-darwin
codesign --verify --deep --strict --verbose=2 target/aarch64-apple-darwin/release/bundle/macos/Gatehouse.app
```

Add `APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID` to notarise as well.

## Later

- **Universal binary**: one `.dmg` for both architectures needs `lipo` for the
  sidecar (`gatehouse-mcp-universal-apple-darwin`). Two `.dmg`s is simpler for now.
- **Auto-update**: Tauri's updater uses its own signing key
  (`TAURI_SIGNING_PRIVATE_KEY`), separate from Apple's. Not set up yet. When
  it is, generate a new key with `npm run tauri signer generate`; don't reuse
  Wigwag's. Its public key is built into the app, so a shared key would let
  anyone holding it ship updates to both apps.
- **Windows and Linux**: separate signing setups, after macOS.
