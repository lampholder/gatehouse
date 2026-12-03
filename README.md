# Gatehouse

A macOS desktop app that sits between Claude Desktop and Google Drive. Claude only
sees what the active profile allows, read-only, for a limited time. The full
design is in [`docs/HANDOFF.md`](docs/HANDOFF.md); progress is in
[`docs/progress.md`](docs/progress.md). Releases: [`docs/release.md`](docs/release.md).

## Layout

| Path | What |
|---|---|
| `crates/gatehouse-shared` | Socket path, static MCP tool list, fixed messages. Used by both processes. |
| `crates/gatehouse-core` | All logic and secrets: socket server, MCP server, state. No Tauri. |
| `crates/gatehouse-mcp` | The sidecar Claude Desktop launches (`--stdio`). No secrets, no network. |
| `src-tauri` | App shell: window, tray, Tauri commands. |
| `ui` | React + TypeScript + Vite, Compound design system. |
| `docs/design` | Design screenshots and source markup. |

## Develop

Needs Rust (stable) and Node 20+.

Google sign-in needs an OAuth client of type *Desktop app* (see
`docs/HANDOFF.md` 4.2). Copy `.env.local.example` to `.env.local` and fill it
in; it's gitignored and compiled into the app by `src-tauri/build.rs`.
Without it the app runs but sign-in is disabled.

```sh
npm install
npm run tauri dev          # builds the sidecar, starts Vite and the app
cargo test --workspace
cargo clippy --workspace --all-targets
```

Without a display (for example in the dev container), run the core alone and
talk to it through the sidecar:

```sh
cargo run -p gatehouse-core --example headless
npm run sidecar            # puts gatehouse-mcp in src-tauri/binaries/
```

## Connect Claude Desktop

Open Gatehouse → Connection → **Copy config**, add the snippet to
`~/Library/Application Support/Claude/claude_desktop_config.json`, and restart
Claude Desktop. With Gatehouse closed, every tool call is refused.

## Licence

AGPL-3.0. See `LICENSE`.
