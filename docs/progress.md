# Progress

One entry per milestone (see `HANDOFF.md` section 13).

## M0: scaffold (2026-12-02)

**Built**
- Cargo workspace: `gatehouse-shared` (socket path, tool list, fixed messages),
  `gatehouse-core` (state, socket server, rmcp server), `gatehouse-mcp` (sidecar),
  `src-tauri` (app shell). React + Vite + Compound UI in `ui/`.
- Socket server: directory 0700 (an existing looser one is tightened; a symlink or
  someone else's directory is refused), socket 0600, peer uid checked on every
  connection, stale sockets from a crash replaced, a live one never replaced.
- MCP server (rmcp 3.12) with `gatehouse_status` only. The tool list lives in
  `gatehouse-shared`, so the sidecar's fallback serves exactly the same list.
- Sidecar `gatehouse-mcp --stdio`: forwards newline-delimited JSON-RPC unchanged.
  It checks the socket is ours and that the listener runs as us. When the app
  isn't reachable it answers `initialize`, `ping` and `tools/list` itself, and
  every `tools/call` with `isError: true` and "Gatehouse isn't running…".
- Tray icon (template image) with "Open Gatehouse" and "Quit Gatehouse".
  Closing the window hides it; quitting stops the socket server and removes the socket.
- Single instance. Strict CSP. The capability file allows one command (`get_status`)
  plus event listening.
- UI: sidebar shell ("Nothing live"), Connection page with Claude connected status,
  last call time, the config snippet and "Copy config".

**Beyond the spec (please confirm)**
- Spec 3.2 only asks for fallback when the app is closed. The sidecar also
  **reconnects**: before answering a request in fallback it retries the socket, and
  if the app is back it replays the client's `initialize`, then forwards. So opening
  Gatehouse after Claude Desktop works without restarting Claude.
- Requests already forwarded when the app dies get the fallback answer, so
  Claude is never left waiting.

**Tests** (`cargo test --workspace`, 32 passing)
- Socket: permissions, loose dir tightened, symlinked dir refused, regular file
  refused, stale vs live socket, full MCP handshake and connection count.
- Sidecar end to end against the real core: app running, app closed, app opened
  later (reconnect), app quit mid-session, request in flight when the app dies.
- Tool list: read-only annotations, unique names, no share/permission/move/trash/
  delete/comment tool.

**Demo (done in the Linux dev container)**
- `cargo run -p gatehouse-core --example headless` runs the core without a window.
  The real `gatehouse-mcp` binary, fed initialize / tools/list / tools/call on stdin,
  returned the status text. With the core stopped it listed the same tool and
  refused the call with the spec text.
- The Tauri app compiles, but the container has no display, so the window and tray
  haven't been seen running yet.

**Verified on a Mac (2026-12-03), signed release v0.1.0**
- The release workflow built, signed, notarised and stapled both architectures on
  its first run. `spctl` reports *accepted, source=Notarized Developer ID*; the
  bundled `gatehouse-mcp` has the hardened runtime and the team's TeamIdentifier.
- Installed from the `.dmg`, config pasted into Claude Desktop: Claude connects,
  lists `gatehouse_status` and gets the status text.
- Gatehouse quit from the tray: the call returns "Gatehouse isn't running".
- Gatehouse reopened without restarting Claude: the call works again (reconnect).
- MCP Inspector through the installed sidecar (spec 12): lists `gatehouse_status`
  and calls it with Gatehouse open; with it quit, still lists it and the call
  returns `isError: true` with "Gatehouse isn't running".

M0's "done when" is met.

**Still open**
- Confirm the two beyond-spec sidecar behaviours above are wanted.

## M1: Google sign-in and browse (2026-12-03)

**Built**
- `auth` (core): authorisation code + PKCE (S256) + loopback redirect on
  `127.0.0.1:<random>`, opened in the system browser through
  `tauri-plugin-opener` (called from Rust only; the UI has no opener
  permission). `state` is checked before anything else in the redirect, the
  listener closes as soon as there's an outcome, and it times out after 5 min.
- Tokens: refresh token in the Keychain (service `io.element.gatehouse`,
  account = email), access token in memory only, refreshed on demand 60 s
  before expiry, one refresh at a time. `invalid_grant` deletes the stored
  token and sets `needs_sign_in`; `gatehouse_status` and every Drive call then
  say so. Sign-out revokes at Google (best effort), deletes the Keychain item
  and `account.json`.
- If the user unticks Drive on Google's consent screen, sign-in fails with a
  clear message and the token is revoked.
- `drive` (core): files.list / drives.list for the three tabs and folder
  children, `supportsAllDrives` and `includeItemsFromAllDrives` on every files
  call, minimal `fields`, `q` escaping, retries on 429/5xx with jitter (3
  attempts), one token refresh on 401. Logs status codes only.
- The OAuth client is compiled in by `src-tauri/build.rs` from
  `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET` or `.env.local`. Without them the
  app runs and shows "Sign-in isn't set up in this build". The release
  workflow refuses to build without them.
- UI: Google account card on Connection (spec 9.4 card 1), a "Sign in to
  Google again" banner on every page, and on Profiles a browse-only tree with
  the three tabs, lazy expand, "Show more" paging and retry on error.
  Shortcuts to folders expand to their target (a shortcut loop stops
  expanding).
- Capabilities: `get_status`, `sign_in`, `cancel_sign_in`, `sign_out`,
  `browse`. No command returns a token.

**Choices to confirm**
- `account.json` (email and display name, mode 0600) sits in the app support
  directory so the Keychain item can be found after a restart. Spec 10 doesn't
  list it. Nothing secret is in it.
- Keychain through `security-framework` directly rather than `keyring`:
  `keyring` v4 tells apps to link the store crates themselves, and this is the
  crate its macOS store wraps.
- OAuth by hand over `reqwest` rather than the `oauth2` crate: three POSTs,
  PKCE tested against the RFC 7636 vector.
- The loopback answers requests for anything but `/` (a browser fetching
  `/favicon.ico`) with a 404 and keeps waiting. The first request to `/`
  decides, and a wrong `state` ends the sign-in.
- The display name and email come from Drive's `about` call. `openid email`
  is still requested as the spec says.
- `drives.list` doesn't take `supportsAllDrives`. Children of a folder in a
  shared drive are listed with `corpora=allDrives`, so folders shared out of
  a drive you're not a member of still list.
- The Drive trait and in-memory fake (spec 12) arrive with `resolve` in M3.
  Audit events `auth_signed_in` / `auth_needs_sign_in` arrive with the log in
  M4.

**Tests** (`cargo test --workspace`, 59 passing)
- Against a fake Google on 127.0.0.1: full sign-in with the PKCE verifier
  checked, restart keeps the sign-in with no network call, refresh and
  near-expiry refresh, `invalid_grant` → `needs_sign_in` (and no more refresh
  attempts), other refresh errors keep the token, Drive scope unticked,
  sign-out, cancel, browser failure, no client configured.
- Loopback: right/wrong/missing state, user cancelled at Google, favicon
  ignored, an idle connection doesn't block, the port closes afterwards,
  timeout.
- Drive: `q` escaping including injection attempts, parameters for every
  listing, retry counts, 401 refresh, `needs_sign_in` stops calls.
- Secrets never appear in `Debug` output.

**Still to do for M1's "done when"** (on a Mac)
- Sign in, browse all three tabs, quit and reopen: still signed in.
- Dev builds aren't signed the same way twice, so macOS may ask for Keychain
  access after a rebuild. "Always Allow" is fine for dev.
