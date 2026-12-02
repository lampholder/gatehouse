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

GitHub secrets can't be read back, so these come from wherever you kept the
originals (password manager, or Keychain Access for the `.p12`), not from the
Wigwag repo.

Don't copy Wigwag's `TAURI_SIGNING_PRIVATE_KEY`. That's the updater key, and
each app needs its own (see "Later").

Also add a tag ruleset (Settings → Rules → Rulesets → New tag ruleset,
target `v*`) that restricts creation, so only people allowed to release can
trigger the workflow.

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

- **Google OAuth client (M1)**: the client ID and secret get compiled in from
  build-time environment variables. They'll be two more `release` environment
  secrets; the workflow will need them passed to the build step.
- **Universal binary**: one `.dmg` for both architectures needs `lipo` for the
  sidecar (`gatehouse-mcp-universal-apple-darwin`). Two `.dmg`s is simpler for now.
- **Auto-update**: Tauri's updater uses its own signing key
  (`TAURI_SIGNING_PRIVATE_KEY`), separate from Apple's. Not set up yet. When
  it is, generate a new key with `npm run tauri signer generate`; don't reuse
  Wigwag's. Its public key is built into the app, so a shared key would let
  anyone holding it ship updates to both apps.
- **Windows and Linux**: separate signing setups, after macOS.
