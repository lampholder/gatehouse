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

### 3. App Store Connect API key (for notarisation)

An API key is better than an Apple ID and app-specific password: it isn't tied
to one person and can be revoked on its own.

If your individual account doesn't offer team API keys, use an Apple ID
instead: an [app-specific password](https://account.apple.com) plus your Team
ID. The workflow then needs `APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID`
in place of the three `APPLE_API_*` values. Tell Claude and it will switch
the workflow over. Don't set both: the bundler prefers `APPLE_ID` whenever it
is set, even if it's empty.

1. [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api)
   → Users and Access → Integrations → *Team Keys* → generate a key with the
   **Developer** role.
2. Note the **Issuer ID** (above the table) and the **Key ID**.
3. Download the `.p8` file. Apple only lets you download it once.

### 4. GitHub environment and secrets

In the repository: Settings → Environments → **New environment** named
`release`.

- **Required reviewers**: add yourself (and whoever else may release). Every
  signed build then waits for an approval before it can read the secrets.
- **Deployment branches and tags**: *Selected branches and tags* → add a tag
  rule `v*`, so no other ref can use the environment.
- **Environment secrets** (not repository secrets):

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | Contents of `Gatehouse.p12.b64` |
| `APPLE_CERTIFICATE_PASSWORD` | The `.p12` export password |
| `APPLE_SIGNING_IDENTITY` | e.g. `Developer ID Application: Element Ltd (ABCDE12345)` |
| `APPLE_API_ISSUER` | Issuer ID from step 3 |
| `APPLE_API_KEY` | Key ID from step 3 |
| `APPLE_API_PRIVATE_KEY` | Full text of the `.p8` file, including the BEGIN/END lines |

Also add a tag ruleset (Settings → Rules → Rulesets → New tag ruleset,
target `v*`) that restricts creation, so only people allowed to release can
trigger the workflow.

### Why it's set up this way

- Secrets are scoped to an environment with required reviewers, so a PR or
  a stray workflow can't reach them.
- Third-party actions are pinned to commit SHAs, not tags. Update them on
  purpose, checking the diff.
- The release job has no build cache, so a cache written by a PR build can't
  end up in a signed binary.
- The bundler imports the certificate into a temporary keychain that is
  thrown away with the runner. The API key file is written with mode 0600 and
  deleted at the end.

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

Add `APPLE_API_ISSUER`, `APPLE_API_KEY` and `APPLE_API_KEY_PATH` to notarise
as well.

## Later

- **Google OAuth client (M1)**: the client ID and secret get compiled in from
  build-time environment variables. They'll be two more `release` environment
  secrets; the workflow will need them passed to the build step.
- **Universal binary**: one `.dmg` for both architectures needs `lipo` for the
  sidecar (`gatehouse-mcp-universal-apple-darwin`). Two `.dmg`s is simpler for now.
- **Auto-update**: Tauri's updater uses its own signing key
  (`TAURI_SIGNING_PRIVATE_KEY`), separate from Apple's. Not set up yet.
- **Windows and Linux**: separate signing setups, after macOS.
