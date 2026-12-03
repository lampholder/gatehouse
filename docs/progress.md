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
