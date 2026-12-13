# Gatehouse

A macOS desktop app that sits between Claude Desktop and Google Drive. Claude
only sees what the active profile includes, for as long as its session lasts.
A profile is read-only unless it allows edits; then Claude can change Docs,
Sheets and text files in it and create new ones, and by default each change
waits for you to allow it. Every call is written to a hash-chained audit log.

The full design is in [`docs/HANDOFF.md`](docs/HANDOFF.md); progress is in
[`docs/progress.md`](docs/progress.md). Releases: [`docs/release.md`](docs/release.md).

## Layout

| Path | What |
|---|---|
| `crates/gatehouse-shared` | Socket and file paths, the static MCP tool list, fixed messages. Used by both processes. |
| `crates/gatehouse-core` | All logic and secrets: Google sign-in, the Drive client, profiles and rules, the gate every tool call goes through, approvals, the audit log, Claude Desktop's config, the socket and MCP servers. No Tauri. |
| `crates/gatehouse-mcp` | The sidecar Claude Desktop launches (`gatehouse-mcp --stdio`). No secrets, no network. |
| `src-tauri` | App shell: windows, tray, Tauri commands. |
| `ui` | React + TypeScript + Vite, Compound design system. |
| `docs/design` | Design screenshots and source markup. |

## Develop

Needs Rust (stable) and Node 22.12 or later (CI uses 24).

Google sign-in needs a Google Cloud project with the Drive, Sheets and Docs
APIs enabled and an OAuth client of type *Desktop app* (see
[`docs/release.md`](docs/release.md), step 5, "Google OAuth client"). Copy
`.env.local.example` to `.env.local` and fill it in; it's gitignored and
compiled into the app by `src-tauri/build.rs`. Without it the app runs but
sign-in is disabled.

```sh
npm install
npm run tauri dev          # builds the sidecar, starts Vite and the app
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
npm run build              # type-checks and builds the UI
```

Without a display (for example in the dev container), run the core alone and
talk to it through the sidecar:

```sh
cargo run -p gatehouse-core --example headless
npm run sidecar            # puts gatehouse-mcp in src-tauri/binaries/
```

## Connect Claude Desktop

Open Gatehouse → Connection → **Write it to Claude's config…**. It shows the
change, backs up the old file and writes
`~/Library/Application Support/Claude/claude_desktop_config.json`. (Or use
**Copy config** and add the snippet yourself.) Then quit Claude Desktop
completely (⌘Q) and open it again. Do the same after upgrading Gatehouse,
so Claude picks up any new tools.

With Gatehouse closed, every tool call is refused.

## Audit log

One JSON line per event, one file a day, in `~/Library/Logs/Gatehouse/` by
default; a log shipper can collect it from there. The folder can be changed
in Settings. Each entry is chained to the one before by a SHA-256 hash, so
a changed or missing line shows up; Activity checks the chain when it opens
and again after new entries.

What's written: times, profile and version, service, tool, IDs, **titles**
(a file's name, an issue's key and summary), the result and why, counts
and sizes, and session and app events. What's never written: file
content, issue text, comment text, search terms or JQL, or anything Claude
sent or got back. Gatehouse keeps those in memory until it quits, for the
Activity screen only.

If you ship the log to a SIEM: titles can be sensitive on their own (a
file called "Layoffs Q3" says plenty). Older entries have no titles.

Activity's Export offers the full log, exactly as stored (anyone can check
the chain on it), or the current view as CSV, which is a report and can't
be checked on its own.

## Licence

AGPL-3.0. See `LICENSE`.
