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

**Beyond the spec** (confirmed by the owner, 2026-12-03)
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

**Choices** (decided by the owner, 2026-12-03)
- `account.json` (email and display name, mode 0600) sits in the app support
  directory so the Keychain item can be found after a restart. Agreed; added
  to spec 10.
- Keychain through `security-framework` directly rather than `keyring`. Fine
  while Gatehouse is macOS-only; other platforms would add a `SecretStore`.
- OAuth through the `oauth2` crate (v5), not by hand. Its HTTP goes through
  Gatehouse's `reqwest` 0.13 client via a small adapter (the crate's own
  `reqwest` feature is for 0.12), and that client doesn't follow redirects,
  as the crate advises. The crate also refuses a non-https revoke URL; the
  test fake is plain HTTP, so test builds alone rewrite `https://127.0.0.1:`
  to `http://`.
- The loopback 404s anything but `/` and keeps waiting; the first request to
  `/` decides. Agreed.
- Name and email come from Drive's `about` call, and the only scope requested
  is `drive.readonly` (spec 4.1 updated). If Google omits `scope` in a token
  reply, that means the requested scope (RFC 6749 5.1), so it counts as
  granted.
- `drives.list` doesn't take `supportsAllDrives`. Children of a folder in a
  shared drive are listed with `corpora=allDrives`, so folders shared out of
  a drive you're not a member of still list.
- The Drive trait and in-memory fake (spec 12) arrive with `resolve` in M3.
  Audit events `auth_signed_in` / `auth_needs_sign_in` arrive with the log in
  M4.

**UI fix after testing**
- The sidebar stays in place while the page scrolls, so the nav is always at
  the bottom left. Below 780px wide the sidebar still wraps above the page.

**Tests** (`cargo test --workspace`, 57 passing)
- Authorize URL has every spec parameter, a fresh `state` and verifier per
  sign-in, and a challenge matching the verifier.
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

**Status:** done. Sign-in was checked on the Mac with v0.2.0 (Claude and
Google both connect); the owner waived the remaining manual checks.

Dev builds aren't signed the same way twice, so macOS may ask for Keychain
access after a rebuild. "Always Allow" is fine for dev.

## M2: Profiles and the policy engine (2026-12-03)

**Built**
- `policy` (core, pure): `decide` (spec 5.2: nearest rule up the chain wins,
  no rule means deny, the unrestricted flag allows) and the stable deny codes
  for the audit log. The editor's tree logic is ported from the design's
  reference script: `effective` (effOf), `has_below` (descHas), `row`,
  `toggle` and `normalise`.
- `profiles` (core): `profiles.json` (version 1, 0600, atomic writes). Create,
  save, duplicate, delete. Every save is validated (name 1–80 characters, no
  control characters, unique ignoring case; at most 500 rules; no rule inside
  itself) and its rules tidied, whatever the UI sent. The first run creates
  "Everything I can open".
- Commands: `list_profiles`, `create_profile`, `save_profile`,
  `duplicate_profile`, `delete_profile`, and three pure editor commands,
  `editor_rows`, `editor_toggle` and `editor_remove_rule`. All the tree
  logic runs in Rust, so it's tested once; the UI only draws.
- UI: profiles list in the sidebar with "+"; the editor (spec 9.2) with an
  editable name, summary line, Delete, Duplicate and Save changes; the tree
  with the six checkbox looks, `role="checkbox"` and `aria-checked`, 44px
  targets and the "Claude can see" column; and the side panel (Access with
  the disabled edit switch, Rules with remove buttons, Default session
  length). Leaving a profile with unsaved changes asks first.
- "Everything I can open": no tree, a critical note, lengths 30 min or
  1 hour only, and it can't be deleted or duplicated.

**Choices to confirm**
- Rules record `ancestor_ids`, where the target sat in the tree when it was
  ticked. The editor can't show "Partly" or tidy rules without knowing what
  sits under what, and it has no Drive calls of its own. Enforcement never
  uses it: `decide` takes a fresh chain from Drive (M3). If an item moves,
  only the editor's display can be stale. Added to spec 10.
- `default_minutes` became `default_length` (`30m`, `1h`, `4h`,
  `until_18`), because "Until 18:00" isn't a number of minutes. Spec 10
  updated.
- A rule on a shortcut targets the shortcut's target, and the tree under a
  shortcut starts a fresh chain at the target. That matches how M3 decides
  (on the target, with the target's own ancestry). The catch: a rule above
  the target's real location doesn't show as inherited when you browse to
  it through a shortcut.
- The tree's search box is left for M3, which brings Drive search and the
  folder walk that search results need for their path and their rules.
- Beyond the design: a Delete button (with a confirmation) and an editable
  name. The design has neither, and profiles need both.
- "Everything I can open" can't be deleted, so there's always a way back to
  it. It can be renamed.
- No profile is live until M3, so the "Live now" header line, the green dot
  in the sidebar and "Start session" aren't wired yet.

**Tests** (`cargo test --workspace`, 92 passing)
- Policy, table-driven on the design's example tree: each spec 9.2
  transition (off → include, included → removed, inherited → exclude,
  excluded → removed, excluded with parent → include, partly → include),
  every status label, nested include/exclude/include, a rule on a drive
  root, a file rule, the unrestricted flag, empty rules, tidying (including
  a cascade), duplicate targets, and that `decide` ignores recorded
  ancestry.
- Property tests: with no include in the chain, always deny; excludes alone
  never allow; tidying never changes a decision; after any clicks the rules
  are tidy, one per target, and every checkbox agrees with `decide`; every
  click changes the clicked row.
- Profiles: first run, restart, tidy on save, every refused save leaves the
  profile unchanged, the unrestricted profile's limits, duplicate (new rule
  ids, unique names), delete, and an unreadable or future-version file is
  never overwritten.
- Not checked: how the editor looks. The UI builds and type-checks, but it
  has only run in the Tauri webview on a Mac, not here.


## M3: Sessions and the read-only tools (2026-12-03)

**Built**
- `resolve` (core, spec 5.3): the item is always fetched fresh; folders
  above it are cached for 10 minutes; shortcuts are decided on their target.
  Multiple parents, more than 50 levels, lookup errors and orphans are
  refused with their own deny codes. An expired Google sign-in is passed up,
  not turned into a denial.
- `session` (core, spec 7.1): nothing is live at launch. Lengths are 30 min,
  1 hour, 4 hours and until 18:00 (local). "Add 30 min" extends a session;
  the unrestricted profile stops at 60 minutes in total. Expiry is checked on
  every call and by a timer, which refreshes the UI. Deleting the live
  profile ends the session. Saving it takes effect on the next call.
- `gate` (core): the five read-only tools (`list_roots`, `list_folder`,
  `search`, `get_metadata`, `read_file`) plus `status`, behind the session
  and sign-in checks. Each result starts with the stamp line
  "[Gatehouse] profile: … · read-only · ends HH:MM". After a switch, each
  Claude connection sees a one-off line saying the profile changed. File
  content sits between BEGIN/END markers; an END marker inside the content
  is neutralised. Docs come as Markdown, Slides as text, Sheets as CSV per
  tab, and text files up to 2 MB. `max_chars` paging uses `offset`. Search
  over-fetches up to five Drive pages, filters each hit through the policy,
  and keeps its own cursor.
- Calls are recorded in memory (tool, decision, reason, counts, query
  length — no query text, names or content), ready for M4's audit log.
- UI:
  - The tray icon opens a popover window (spec 9.5): Claude status, the live
    card (time left, progress, Add 30 min, End now), "Switch to", "For"
    chips, the open-chats note, the critical note for "Everything I can
    open", and links to the main window.
  - Main window: the sidebar shows the live card, or "Start session", which
    opens the same switcher in a dialog. The live profile has a green dot
    and "Live · read-only". The editor says "Live now. Saved changes reach
    Claude on its next call."
- Spec updated: 5.3 (orphans), 5.4 (Sheets via the Sheets API, paging),
  6.1 (limits) and 14 (Q1–Q3 answered).

**Choices to confirm**
- Every refusal reads the same: "<id> isn't in the active profile, or
  Gatehouse couldn't confirm that it is, so it's refused." Claude can't tell
  "excluded" from "doesn't exist" from "lookup failed", so a refusal
  reveals nothing. The real reason goes in the audit log.
- Search is narrowed to one shared drive only when the profile is exactly
  one drive rule. Otherwise it searches all drives and filters each hit.
  Narrowing to several folders in the `q` string would mean very long
  queries and awkward paging.
- Q2's partial-chain rule applies to folders as well as files. A parent
  Drive won't show you (404) is treated like no parent: Gatehouse decides on
  the part of the chain it can see, and refuses as `orphan` if no rule
  covers it.
- Sheets need the Google Sheets API enabled in the Cloud project
  (`docs/release.md` updated). Without it, reading a Sheet fails as a lookup
  error; nothing else is affected.
- The tray is a small frameless window (400 × 640) placed under the tray
  icon. It hides when it loses focus or on Escape. Right-click still opens
  the old menu, including Quit.
- "Start session" in the main window opens the switcher as a dialog. The
  design doesn't show this.
- The call records live in memory only until M4 writes them to disk.
- In an unrestricted session, `list_roots` returns My Drive and the first
  page of shared drives. "Shared with me" isn't a root: items there are
  reachable by search and id.
- After a session expires, the next call says "The session ended at HH:MM.
  Ask the user to start a new session in Gatehouse." With no session ever
  started, it just says no profile is live.
- The tree's search box (left over from M2) is still not built.

**Tests** (`cargo test --workspace`, 146 passing)
- An in-memory Drive fake with shared drives, shortcuts, multiple parents,
  trash, hidden parents and failures.
- Resolve: fresh fetch of the item on every call, the folder cache, moves
  between calls, shortcuts, orphans, hidden parents, ambiguity, depth,
  lookup errors.
- Sessions: lengths, until 18:00 refused after 18:00, extend, the 60-minute
  cap, expiry, the profile being deleted or saved.
- Gate: every tool allowed and refused, the stamp line, the once-per-connection
  change line, the same refusal for every denial, wrapping and marker
  neutralising, paging, search filtering and cursors, sheets with several
  tabs, unsupported types, no session, an expired sign-in, and that records
  hold no query text.
- Sidecar end to end: `read_file` with no session.
- Not checked: the tray popover, the dialog and the live card. The UI builds
  and type-checks but hasn't run here; it needs a look on a Mac.

## Decision: no unrestricted profile (2026-12-03)

The M3 choices were confirmed, except unrestricted sessions, which aren't
wanted. "Everything I can open" is gone:
- `policy::decide` has no unrestricted flag; every allow is an include
  rule. The `unrestricted` audit reason is gone.
- Profiles have no `unrestricted` field. First run starts with no profiles.
  Loading a `profiles.json` that has an unrestricted profile drops it and
  rewrites the file.
- Sessions have no 60-minute cap, so "Add 30 min" always works and the
  session view lost `unrestricted` and `can_extend`.
- UI: no red profile, critical note or destructive Switch button. The
  sidebar and switcher say what to do when there are no profiles.
- Spec 5.2, 7.1, 7.2, 9.1, 9.5, 10 and 11 updated. Design screen 07 is
  marked as out of date.

## M4: Audit log and Activity (2026-12-03)

**Built**
- `audit` (core, spec 7.2): `audit/YYYY-MM-DD.jsonl`, one canonical (RFC
  8785) line per event, hash-chained across files and restarts. The chain
  is checked at startup and when you click the chain pill. A break shows a
  red banner on every page and is logged once as `audit_chain_broken`.
  New entries carry on from the last readable one, so later entries still
  verify against each other.
- Events: every tool call (decision, reason, rule, ids, counts, query
  length), every session change, profile saves and deletes, Google sign-in
  changes, app start and quit.
- The Activity screen (spec 9.3): filters, the chain pill, Export, the table
  with red and blue edges, day separators, and the detail panel (Why, item
  ids, What Claude received, entry hash). The Connection page has the
  "Audit outputs" card, with the Matrix toggle disabled.
- Commands: `get_activity`, `verify_audit`, `export_audit`.
- Spec 7.2 updated with the extra events, `detail` and the `counts` shapes.

**Choices to confirm**
- New events beyond spec 7.2's list: `session_extended`, `profile_deleted`,
  `auth_signed_out` and `audit_chain_broken`. Switching profile logs
  `session_end` (detail `switched`) then `session_start`, like the design.
- A `detail` key for short codes (session length, why it ended, where the
  chain broke). Never names or content.
- Kept in memory only, for the Activity screen, and lost on quit: an
  allowed item's name, the search text (the design shows it) and the exact
  reply, cut to 20,000 characters. Rows read back from disk after a restart
  say the reply wasn't kept. Refused items never get a name, even in memory.
- The Activity screen shows the latest 500 events (across days, with a
  date line), not just today's.
- If a write fails, Claude's calls are refused until the log works again
  (decided after review; see below).
- Export writes the whole log to `~/Downloads/gatehouse-audit-<time>.jsonl`
  and shows it in Finder. The path is chosen in Rust, not by the page, and
  an existing file is never overwritten. (A save dialog would need another
  plugin.)
- File dates are UTC, matching `ts`. Nothing is ever deleted; there's no
  retention limit yet.
- The design's "Google audit log" section is left out: it isn't in spec
  9.3, and a refusal after the metadata check did reach Google.

**Tests** (`cargo test --workspace`, 156 passing)
- The hash matches a separate Python implementation of the spec's formula;
  JCS key order (UTF-16) and escaping.
- Chaining, file modes, a new file each day, carrying on after a restart.
- Tampering: a changed field, a deleted line, swapped lines, a re-hashed
  but unlinked line, an added key and a garbled line are each caught with
  the right line number, and logged once. A check on demand sees damage
  done after startup.
- Memory-only details never reach the file; the Activity list is capped.
- Every session change logs the right event; every M3 gate test now checks
  the audit entry; refused items have no name; the sidecar end-to-end test
  checks its refusal is logged.
- Not checked: the Activity screen and the Connection card. They build and
  type-check but haven't run here.

## Decision: no log, no access (2026-12-03)

The M4 choices were confirmed except one: if the audit log can't be
written, Claude's calls are now refused until it can.
- A tool call's result reaches Claude only after its entry is on disk. If
  that write fails, Claude gets "Gatehouse can't write its audit log…"
  instead.
- While the log is failing, every Drive call is refused without calling
  Drive. Each refusal tries to log itself; once one is written, the next
  call goes through.
- A failed write changes nothing in the chain, so it still verifies once
  the log works again.
- `gatehouse_status` says the log can't be written. The UI's red banner
  says every call is refused.
- Session, profile and sign-in events still happen if they can't be
  logged.
- Tests: an audit write that fails and then recovers with the chain intact;
  calls refused while the folder is broken, Drive not asked, then working
  again (158 passing).

## Fixes from using it (2026-12-03)

From Claude Desktop's notes and the user's own use.
- `get_metadata` no longer gives out ids outside the profile. `parents` is
  returned only when the file was allowed by a rule above it (so nothing
  between that rule and the file is excluded), and `driveId` only when the
  shared drive itself is included. A file included on its own shows
  neither.
- Docs come back as the document's text: Drive's Markdown backslash escapes
  (`Hello\!`, `1\.`) are removed outside code spans and fenced blocks, so
  Claude can quote exactly and diffs match. The cost is that a literal `*`
  or `#` reads like Markdown syntax. Byte-order marks (U+FEFF) are removed
  from every export and download.
- The profile name was already editable, but only looked like a heading.
  It now has a pencil icon, and a new or duplicated profile opens with its
  name selected.
- The Drive tree has a Refresh button: it forgets what it loaded and
  reloads the current tab and every open folder.
- Tests: metadata for a folder-rooted, file-rooted and drive-rooted
  profile; a Doc with escapes, code and byte-order marks; a plain file
  keeps its backslashes; Markdown unescaping edge cases (163 passing).
- Not checked: the Refresh button and the name field haven't run here.

## More fixes from using it (2026-12-04)

From Claude Desktop's notes (on 0.3.0) and the user's.
- Shortcuts: `list_folder` checks each shortcut's target. If the profile
  doesn't allow it, the shortcut is marked `resolvable: false` with no
  target id and no link. Opening it says the target is outside the
  profile, but only when the shortcut itself is in the profile; otherwise
  it's the plain refusal, which says nothing about what the item is.
- Every listed item, search result and `get_metadata` reply carries
  Drive's `webViewLink`, so Claude can give the user a link that works
  for any file type.
- Docs links: the Markdown unescaping from the last fix already turns
  `https\://…`, `\$` and `\<` back. There's a test now.
- `read_file` chunks end at a line break, and in Sheets at a row break,
  so CSV never splits mid-cell. `tab` reads one tab of a Sheet; reading
  every tab lists the names.
- `read_file` on a type Gatehouse can't read returned the raw metadata,
  parents and drive included. It now returns the `get_metadata` view.
- Rules ticked through a shortcut remember that (`via_shortcut`).
  `list_roots` adds a note that the path is the shortcut's, and the rules
  list says "(through a shortcut)". Rules made before this don't have the
  flag: untick and tick them again to get it. Showing the item's real
  location would mean naming folders outside the profile, so it's a label
  instead.
- The `get_metadata` parent and drive ids in the second report were
  already fixed by the previous change; that report was on 0.3.0.
- Activity: the log scrolls in its own box with a sticky header; the page
  header, filters and detail stay put.
- Tests: shortcut marking, the refusal text and its audit reason;
  `webViewLink`; one tab, an unknown tab, a tab on a Doc; chunk ends for
  text, quoted CSV cells and tab headings; the shortcut flag through the
  editor, storage and `list_roots` (168 passing).
- Not checked: the Activity layout hasn't run here.

## Edits (2026-12-04)

The owner chose targeted edits, a per-profile switch with "Ask me before
each change" on by default, and refusing anything shared outside the
organisation. Spec 6.3 has the details.
- Four tools: `edit_doc` (find and replace through the Docs API, so
  formatting and comments stay; refused if the Doc changed since it was
  read), `write_sheet` (values stored raw, so `=` never becomes a
  formula), `replace_text_file`, `create_file` (Markdown to a Doc, CSV to
  a Sheet, or text).
- Edit access is a second, incremental sign-in for the `drive` scope.
  Without it, a profile can have edits on but every write is refused
  with a note to click "Give edit access".
- Before each write: the profile, the grant, the scope, then who the
  item is shared with (fail closed), then the approval.
- Approvals wait 50 s (Claude Desktop gives up at about a minute), then
  tell Claude to call again with the same arguments; that call gets the
  answer. Tied to the exact change, used once, gone after 5 minutes or
  when the session ends or switches.
- The tray pops up for each new change with Allow / Decline. Activity has
  a Changes filter and shows what Claude sent (memory only).
- Writes aren't retried unless Google can't have acted (429, no
  connection).
- Tests: approvals, sharing, Doc indexes (UTF-16, tables, images), the
  gate's whole edit path against the fake, and the HTTP shapes (RAW,
  `requiredRevisionId`, multipart, no retry on 5xx) (203 passing).
- Setup: enable the Google Docs API and add the `drive` scope to the
  consent screen (release.md).
- Not checked: nothing has run against real Google or on the Mac yet: the
  sign-in for edit access, the tray card, the editor switches.

## Scoped search, spec only (2026-12-04)

`gatehouse-scoped-search.md` is folded into spec 5.5 as milestone M4b,
before M5. Not built yet. Changes from that proposal, agreed with the
owner:
- Exclude rules are handled: the folder walk skips excluded folders, and
  an include under an exclude is a root of its own.
- Every result still goes through `resolve`. The scoped query only
  narrows what Google returns.
- Overlapping roots are allowed and deduplicated, not refused at save,
  because include-under-exclude needs them.
- No local name index. Name mode uses the same scoped queries; an index
  would mean listing whole shared drives.
- Page tokens are HMAC-signed with a key per session, and tied to the
  query and the profile's rules.
- `examined` and `hidden` leave Claude's replies but stay in the audit
  log for the user.
- The `modifiedTime` difference is Google's search index lagging, not a
  Gatehouse cache. Accepted.

## Scoped search built (2026-12-04)

M4b, as spec 5.5.
- `SearchScope` is a shared drive or a group of at most 50 parent
  folders. "All drives" is gone, so a query can't go out without a scope;
  an empty or oversized parents list is refused before a request is made.
- Folder trees are walked with `subfolders` (folders only, so shortcuts
  aren't followed), skipping excluded folders, cached per session and
  rules for 10 minutes, at most 2,000 folders per root. A walk that stops
  early, at the limit or on a Drive error, adds a note to the reply.
- Files included on their own are matched by name, and by content for
  full text, without a search query (at most 20).
- Page tokens: base64url JSON plus an HMAC-SHA256 tag, with a random key
  per session (HMAC written out with `sha2`; checked against Python's
  `hmac`). They're bound to the query, mode, rules and plan.
- `search` replies drop `examined`; `list_folder` drops `hidden`. Both
  stay in the audit counts. A shortcut found by search whose target is
  outside the profile is now listed as unresolvable, as in `list_folder`.
- Items with two parents are refused as ambiguous (5.2), so they never
  come back twice; the coverage rule handles the rest.
- Tests: the 5.5 list except the timing check (manual), plus the
  parameter shapes and the HMAC (214 passing).
- Not checked against real Google: the `in parents` groups and paging
  with real page tokens.

## M5: Claude Desktop config (2026-12-04)

- "Write it to Claude's config…" shows the change as a line diff, then
  "Write it" reads the file again and refuses if it changed since. The
  old file is backed up next to it; the new one replaces it atomically.
  Every other key keeps its place: `serde_json` now has
  `preserve_order` workspace-wide. Nothing else depended on sorted maps
  (the audit log's canonical form sorts its own keys; all tests pass).
- Refuses, with the reason: JSON it can't parse, a non-object, a
  non-object `mcpServers`, no Claude folder, no helper next to the app.
  A missing file is created; an empty one counts as `{}`.
- "Other ways into Drive" lists servers whose name, command, URL or
  arguments mention Drive or Google, and always shows the note about
  Claude's built-in connector.
- New audit event `claude_config_written`.
- Tests: clean install, key order and backup, a change since the review,
  three broken files left alone, no Claude folder, an old entry and
  backup names, the bypass scan, the diff (222 passing).
- Not checked: the screen hasn't run on a Mac, and the "done when" (a
  clean Claude Desktop install picking Gatehouse up) needs trying there.


## Sheet numbers (2026-12-04)

- Found in use: `write_sheet` took only strings, and with `RAW` a score
  of "3" landed as text, which breaks formulas (and an Excel import)
  that expect numbers. Cells may now be strings, numbers or booleans;
  numbers and booleans go to Sheets as JSON values and are stored as
  such. Strings are still `RAW`, so `=` never becomes a formula. The
  tool description tells Claude to send numbers as numbers.
- Also found in use: after upgrading Gatehouse while Claude Desktop was
  open, Claude kept the 0.3.0 tool list (no edit tools) even though
  calls reached 0.4.0. The sidecar now sends
  `notifications/tools/list_changed` after it reconnects, and both
  servers advertise `listChanged`. Not checked: whether Claude Desktop
  acts on it. It only helps from the next upgrade on, since the sidecar
  Claude is running is the old one; quitting Claude Desktop always works.
- Released as 0.4.1.
- Tests: the HTTP body keeps the JSON types; the gate takes numbers and
  booleans, shows them in the preview and refuses other values.

## Tightening up (2026-12-05)

- Stubs gone: the Matrix toggle ("Coming later") and the empty
  Settings page. The Matrix sink stays an M6 item in the spec.
- Audit log folder: now a setting (Settings › Audit log folder), not a
  line on the Activity page or a card on Connection. The default moved
  to `~/Library/Logs/Gatehouse/`, the macOS place for logs (Console and
  log shippers look there). "Change…" opens the system picker from Rust
  (`tauri-plugin-dialog`, no permissions granted to the UI), then
  `AuditLog::move_to` copies the files, checks the copy ends on the same
  chain head with the same count, switches, removes the old files and
  logs `audit_log_moved`. A folder with log files already in it is
  refused; any failure removes the copies and leaves the log where it
  was. The choice lives in `settings.json`. An existing log in
  `Application Support/Gatehouse/audit` moves to the default once, at
  startup.
- Tray: while a change is waiting, the popover shows only that change
  (oldest first, "N more waiting") with Allow / Decline, and closes
  after the last answer. No switcher or live card, so nothing to scroll
  past; long text scrolls in its own box.
- Tests: moving keeps the chain and permissions, a folder with its own
  log is refused, a failed move leaves no copies, the one-time move at
  startup, a chosen folder is remembered and "Use the default" moves it
  back, settings load and survive a broken file.
- Not checked on a Mac: the folder picker, "Show in Finder", the move
  of a real log, and the tray layout with a long change.
- Part of 0.4.1, with the sheet numbers and the README fixes.
- Session bar: the green now fills the grey bar as the session runs,
  instead of shrinking; it's full when the session ends. Screen readers
  hear the time left.

## New icon (2026-12-05)

- The gatehouse glyph from Claude Design replaces the padlock: app icon
  (generated with `tauri icon` from the 1024 PNG; only the sizes the
  bundle uses are kept), the sidebar and tray popover marks (inline SVG,
  `ui/src/Mark.tsx`), and the menu bar.
- Menu bar: three template images (`src-tauri/src/tray.rs`), set only when
  the shape changes, with `set_icon_templated` so the image and template
  flag change together. Tooltips as in the handoff; the time left is
  refreshed when the popover opens.
- Differences from the handoff: "Needs you" also covers a change
  waiting for Allow (the most common reason), a failed audit write and
  the socket not listening. It doesn't cover "Drive calls failing":
  Gatehouse doesn't track a run of failures yet.
- Tests: the shape and tooltip for each state, and the priorities.
- Not checked on a Mac: the icons in light and dark menu bars, with
  Reduce transparency, and the "No session" door gap on a non-Retina
  display (the handoff says to flag it, not redraw it).
- Part of 0.4.1.

## Door animation and a simpler tray (2026-12-05)

- The menu bar door lifts when a session starts and drops when it ends
  (handoff 3.4). Frames are decoded once at startup and played by a
  task in the app shell; `tray::transition` (tested) decides which.
  Each frame is set with `set_icon_templated`, which sets the image and
  the template flag in one call (the handoff's flicker concern).
  Reduce Motion is read through `objc2-app-kit` (macOS only, checked
  against the macOS target here; the whole app can't be, as a Tauri
  dependency compiles Objective-C).
- Differences from the handoff, agreed with the owner:
  - The animation never ends on its own last frame. Those differ from
    the static icons by a few anti-aliased pixels (32 for shut, 4 for
    open), so the static icon is always the final picture.
  - "Needs you" keeps the door open while a session is live
    (`needs-you-live`, drawn here from the glyph's geometry; it matches
    the design's renderer to within edge anti-aliasing).
  - An interrupted door reverses from the nearest frame in the new
    direction, not just the nearest frame, so it never moves back
    before turning round.
- Tray popover: only the live card with End now, or "Nothing live".
  The switcher, lengths and Add 30 min are gone, and the tray window's
  capability no longer allows starting or extending sessions. The
  window fits its content, and takes its full height for a waiting
  change.
- Tests: the frame plans for start, end, reversal and the dot, and the
  icon shapes.
- Not checked on a Mac: the flicker test (screen-record a dark menu
  bar at 60 fps and step through it; if any frame shows a black icon,
  ship without the animation), Reduce Motion, and the tray sizing.
- Released as 0.4.2.

## Plain permission labels (2026-12-05)

- Connection showed Google's scope names as "Permission: drive.readonly"
  and "Edit permission: drive", which read as read-only even when
  writing worked. Now "Read Drive: Granted" and "Change Drive: Granted"
  (or "Not granted"), saying that Gatehouse can change any file you can
  and profiles decide what Claude may; the scope names stay, small.
- Released as 0.4.3.

## Profile versions, and layout fixes (2026-12-05)

- Profiles have versions. A save that changes anything makes the next
  version; one that changes nothing doesn't (and isn't logged). Every
  version is appended to `profile-history.jsonl`, which is never
  rewritten, so old versions survive later saves and deletion. Saving
  the live profile still applies on Claude's next call (the owner's
  choice); the audit log's new `profile_version` key says which version
  decided each call, and is on profile and session events too.
- History card in the editor: versions newest first with what changed,
  each viewable, and "Restore version N", which saves it as a new
  version (logged as `profile_saved`, `restored_vN`).
- Audit: old lines without `profile_version` still verify (the hash is
  over the line as written). The fixed test hash was recomputed in
  Python, which reproduced the old value first.
- Profiles from before versions load as version 1 and are added to the
  history at startup.
- Layout: the editor's header and buttons stay put while the tree list
  scrolls; the right-hand column scrolls on its own. The sidebar is
  280px on every page.
- Tests: versions, no-op saves, history after delete and restart,
  restore, migration, a failed history append recovered without reusing
  a number, logging and the live session, old audit lines.
- Not checked on a Mac: the layout, and the History card.

## Shortcut badges

- Drive tree rows mark shortcuts: a curved-arrow badge on the icon,
  "Shortcut to a folder/file" in the meta line, an explanatory tooltip, and
  "(shortcut)" for screen readers. A shortcut left unticked inside a ticked
  folder says "Not included: shortcut" (spec 9.2).
- Test: ticking a folder ticks every row below it, and a shortcut's subtree
  starts again at its target.
- Not checked on a Mac: how the badge looks at 20px, light and dark.

## 0.4.5: Archive instead of delete; Activity by profile

- Profiles are never deleted. Archive is a new version; an archived
  profile is read-only, can't be started, and sits in a collapsed
  "Archived (n)" list in the sidebar with Unarchive and Duplicate.
  Archiving the live profile ends its session first. Unarchiving renames
  it if an active profile has taken its name.
- Profiles deleted by older versions come back, archived, from
  `profile-history.jsonl` at start-up (`profile_archived`, `was_deleted`).
- Activity has a Profile picker. One profile's entries are read from the
  log files, so they go back past the latest 500 overall. The editor links
  to it, and an entry's "Name vN" opens that version in History.
- Tests: archive/unarchive versions, frozen saves and restores, renaming
  on unarchive, deleted profiles revived once, the gate refusing an
  archived live profile, the audit order, per-profile entries across a
  restart.
- Not checked on a Mac: the sidebar list, the archived editor, the
  picker, and the History jump.

## Tray popover over full-screen apps

- Clicking the menu bar icon in a full-screen app did nothing visible:
  showing the popover activated Gatehouse, and macOS switched away from
  the full-screen Space. The popover is now a non-activating NSPanel
  (tauri-nspanel 2.1) that can join every Space, so it opens where you
  are. Shown on the main thread; elsewhere it's still a window.
- Tried on a Mac: opens over full-screen apps, but on top of the menu
  bar and its icon (a status-level panel isn't kept out of the menu bar
  the way a window was, which had hidden that the placement was too
  high). It now moves down to the bottom of the menu bar before showing,
  notch included.
- Built and linted on Linux only; CI's macOS job is the first compile of
  the panel code.
- Not checked on a Mac: over a full-screen app, on a normal desktop,
  Escape and Tab, clicking away hides it, and a waiting change opening it.

## 0.5.0: J0, services (Jira handoff, part one)

The groundwork for Jira (`JIRA-HANDOFF.md` section 2), with Drive the only
service. Nothing changes for Claude except the tool names, and nothing in
the window except the service tab bar.

- **Service trait.** `gate.rs` keeps what every call shares: the session
  check, stamps and the audit log. Drive's tools moved to `gate/drive.rs`,
  with `search`, `write` and `markdown` under it, unchanged. The gate sends
  each call to the service its name starts with. Services are compiled in:
  `Gate::services()` lists them. `risk` and `validate` from the handoff's
  sketch come with J3, when there's something for them to do.
- **Tool names.** The Drive tools are `drive_list_roots`, `drive_list_folder`,
  `drive_search`, `drive_get_metadata`, `drive_read_file`, `drive_edit_doc`,
  `drive_write_sheet`, `drive_replace_text_file` and `drive_create_file`.
  `gatehouse_status` stays as it is, and gives a line per service. The old
  names are unknown tools now. Activity reads entries under either name.
- **Profile format 2.** Drive's rules and edit settings moved under
  `services.drive` (`rules`, `access.edits`, `access.ask_before_edits`). A
  version 1 `profiles.json` is copied to `profiles.v1.json` and rewritten
  at start-up. Profile versions don't change: the format moved, not the
  profile. History lines aren't rewritten; both shapes read the same, so
  old versions still open and restore.
- **Service tabs.** The editor has a tab per service, with a count ("5
  rules"), and "Add a service", which says more are planned.
- Not in J0: the `service` field on audit entries (it comes with Activity's
  service filters in J5) and the header summary naming services.
- Not checked on a Mac yet: that an existing `profiles.json` moves to
  version 2 with its backup, and the tab bar in light and dark.

## 0.6.0: J1 and J2, Jira sign-in and read tools (Jira handoff, part two)

- **Sign-in** (`jira/auth.rs`). Atlassian OAuth 2.0 (3LO) in the system
  browser, back to `http://localhost:51735/callback` (127.0.0.1 and ::1).
  No PKCE exists for it, so `state` is random, single use and compared
  exactly. Asks for `read:jira-work read:jira-user offline_access`, and
  refuses a grant without read access or for anything but exactly one Jira
  site. Refresh tokens rotate: refreshes are one at a time and each new
  token goes to the Keychain (`jira:<accountId>`) before it's used. A
  refused refresh means "Sign in again". The account and site are in
  `jira-account.json`, with no token.
- **Client** (`jira/mod.rs`). REST v3 through `api.atlassian.com/ex/jira/
  <cloudId>`; a 401 refreshes once, 429 and 5xx are retried, a 400 passes
  Jira's message on.
- **Profiles**. `services.jira`: the site, projects by id (keys only for
  display), an optional narrowing search, and `linked`: `key_only` or
  `hide`. Checked on every save: numeric ids, at most 200 projects, and
  narrowing JQL that parses (balanced, no ORDER BY). A scope with nothing in
  it is dropped. Profiles without Jira are unchanged on disk.
- **Tools**: `jira_list_projects`, `jira_search`, `jira_get_issue`,
  `jira_get_comments`, all read-only (`gate/jira.rs`).
  - Searches run as `project in (<ids>) AND (<narrowing>) AND (<Claude's
    conditions>) ORDER BY <Claude's order>`. Claude's JQL is refused before
    Jira sees it if a bracket closes before it opens, a string is unclosed,
    or there are two ORDER BYs, so it can't escape the wrapper. Every result's
    project is checked again.
  - Issues are fetched fresh and refused unless their project id is in the
    profile, and, with a narrowing search, unless it still matches. Not
    found and not allowed read the same.
  - Fields include every custom field by name; ADF becomes text;
    attachments are names and sizes only. Comments say who wrote them:
    `[colleague]`, `[customer]` or `[integration]`, and "internal" for
    service desk internal notes. Everything is inside `BEGIN/END JIRA
    CONTENT` markers that the text can't close.
  - Linked issues, parents and sub-tasks in other projects keep only their
    key, or are dropped. Keys inside free text are left.
  - The log keeps issue ids and the JQL's length; the JQL itself stays in
    memory for Activity.
  - Known leak, accepted like Drive's `key_only`: Jira's own 400 messages
    can say whether a project key outside the profile exists.
- **Window**. A Jira card on Connection (sign in, sign out, cancel); a Jira
  tab in the editor listing the site's projects (key, name, type, issue
  count, "Customers write here" on service desks) with a filter, the
  narrowing search with the "labels aren't access controls" note, and the
  linked-issues choice. Activity describes Jira calls.
- **Release**. `ATLASSIAN_CLIENT_ID`/`SECRET` compiled in like Google's;
  the workflow warns, not fails, without them. See `release.md` step 6.
- Not yet: comments from Claude (J3), the service filter in Activity, and
  revoking the grant at Atlassian on sign-out (signing out forgets the
  tokens; Connected apps in the Atlassian account settings removes the
  grant).
- Not checked on a Mac yet: all of it against a real site.

## 0.6.1: stale tool lists

Found in testing 0.6.0 from Claude Desktop: the client still had the tool
list from 0.4 (`list_roots`, `search`…), never asked again, and got
"Unknown tool" for every call. Gatehouse's list was already the same in
every state, and the sidecar already sends `tools/list_changed` after it
reconnects; this client didn't act on it.

- **Old names still work.** The pre-0.5.0 Drive names run as their
  `drive_` tools and are logged under the new name. The reply starts with a
  line saying the client's list is out of date and that restarting Claude
  refreshes it. No name Gatehouse has shipped is an unknown tool any more.
- **A service the profile leaves out is refused by the gate,** before the
  service is asked or sign-in is checked: "Google Drive isn't in the active
  profile (Jira Test), so this call is refused. Call gatehouse_status…".
  Reason `service_not_in_profile`. Drive counts as included when the
  profile has at least one include rule; Jira when it has a project.

## 0.7.0: J3 core, the risk rating (rework, step one)

The rating the rework's trifecta panel shows (`JIRA-HANDOFF.md` sections
5 and 6, with `REWORK-HANDOFF.md`'s names for the parts). Core only; the
panel comes with R1.

- **Rating** (`risk.rs`). Three parts across all services: private data
  (any Drive include rule, any Jira project), untrusted content (an
  explicitly included Drive item owned outside the organisation, a Jira
  project where outsiders write) and external communication (Drive edits;
  Jira comments join in J4). 0–1 green, 2 amber, 3 red. Each present part
  has reasons, tagged by service, for the panel and the service cards.
  What can't be checked counts as present, saying so ("couldn't check who
  owns 2 Drive items").
- **Drive owners.** `owners(emailAddress)` joins the file projection (never
  shown to Claude). Owners inside the user's organisation (or the user,
  on a personal account) are inside; items in a shared drive count as
  inside, since Drive gives them no owner. Looked up once per account and
  item while the app runs.
- **Jira outsider flags** (`jira/outsiders.rs`, `jira-projects.json`, per
  site and project): detected (a service desk), sampled (customer or
  integration among the reporters and creators of the 50 most recently
  updated issues, or the comment authors on the newest 20; one search per
  project) and marked by the user. A project is sampled when first rated
  and again when its sample is a day old; the check runs hourly.
- **Enforced.** A save that changes access, or a restore, is refused if the
  result would be red; a rename always saves. A red profile can't be
  started. When a flag change makes the live profile red, its session ends
  (`session_end`, `rated_red`).
- **Commands** for the window: `profile_ratings` (known facts only, for
  lists), `rate_services` (looks up what's missing, for the editor),
  `jira_project_flags` and `jira_mark_outsiders`.
- Jira's badge reads "Outsiders write here".

## 0.7.0: the rework, profile-first window (R0–R6)

`REWORK-HANDOFF.md`, with the owner's rulings: renames aren't versions,
the file format stays, default session length and switching are gone, and
"Ask me before each change" stays under Edit files.

- **Core rules.** Renaming changes the name in place (no version, no
  restart; logged as `profile_renamed`). Archiving is still a version.
  Restoring keeps the current name. Starting while another profile is
  live is refused ("End its session first"). Saving a live profile with an
  access change is Save and restart: `session_end` and `session_start`
  with `edited`, and the session keeps its end time. A live save that
  raises the rating is refused.
- **Profile page** (`ProfilePage.tsx`). Read-only: name with Live / Not
  running, "Version N · services · access", a Start split button (1 hour,
  or 30 minutes, 4 hours, until 18:00; disabled while another profile is
  live, when red or with no services), and a menu: Rename, Duplicate,
  Version history (a dialog, with Restore), Activity, Archive (not while
  live) or Unarchive. A new or duplicated profile opens Rename.
- **Trifecta panel** (`Trifecta.tsx`): the caveat, the rating ("Amber 2 of
  3"), the three parts with their reasons; border coloured by level.
- **Service cards** (`ServiceCards.tsx`): summary, trifecta tags, Can do,
  Can reach (five rows, exceptions under their folder, then "and N more"),
  Edit access, and "Add a service" for one not yet in the profile.
- **Sidebar.** Live card "Live for Claude" with Add 30 min and End session;
  profiles with their services, rating pill and Live tag; Archived (N)
  folds away. The Start session dialog (switcher) is gone. The tray's live
  card has Add 30 min again; it never starts sessions.
- **Edit Google Drive access** (`EditDrive.tsx`): Read, the Edit files
  switch with Ask me before each change under it, Give edit access when
  Google hasn't granted it; the tree with counts on each root tab, Show in
  list Everything / Selected only, Changed tags. **Edit Jira access**
  (`EditJira.tsx`): projects with outsider flags and their reasons, Mark as
  outsiders / Unmark, narrowing JQL, linked issues.
- **Save bar** (`SaveBar.tsx`), sticky on both: the changes as chips, the
  rating move ("Amber → Red"), Discard, Save or Save and restart with the
  live note. Disabled for red, and while live for a higher rating ("End
  the session to save this"). The core enforces both again.
- Removed: `ProfileEditor.tsx`, the switcher, the default-length card.
  `default_length` is still saved, unchanged, to keep the file format.

## 0.8.0: J4 (Jira writes) and the second rework handoff

`REWORK-HANDOFF.md` second version, with the owner's rulings: build Jira
comments and Set labels now; labels count as External communication where
outsiders write (Q4); the outsider switch stays on the Jira edit screen
(Q5).

- **`jira_add_comment`** (Jira handoff 4.4). Allowed only when the profile
  has comments on and the issue passes the usual checks. The text ends
  with "Posted by Claude through Gatehouse for <name>." In a service desk
  it's posted through the service desk API as an internal note
  (`public: false`), then read back through `sd.public.comment`; if Jira
  doesn't confirm it's internal, it's deleted at once and the call fails
  (`comment_not_internal`, detail `deleted` or `delete_failed`). The log
  keeps the comment's length, never its text.
- **`jira_add_labels`** (rework handoff 4.2). Only labels on the profile's
  list; one that isn't refuses the whole call. Jira's `add` operation, so
  nothing is removed or replaced. Refused, and refused on save, while the
  narrowing search mentions labels (checked conservatively: any `labels`
  word or string). The log keeps the label names.
- **Writes are sent once.** Retried only on a 401 before refreshing the
  token or a 429, never after a lost connection or a server error.
- **Permission.** The write scopes (`write:jira-work`,
  `write:servicedesk-request`) are asked for only from Give permission on
  the Jira edit screen, and asked for again on every later sign-in so
  they're never lost. Without them, both tools refuse with
  `needs_write_access`.
- **Rating.** Comments are a way out in any included project where
  outsiders write that isn't a service desk; labels in any project where
  outsiders write. Unchecked projects count.
- **Live card** (2.1.1), shared by the sidebar and the menu bar popup:
  "Live", time left, the name (the whole card opens the profile), the bar,
  "N items read · N blocked" (distinct items read; refusals this session,
  linking to Activity filtered to them) or "Claude isn't connected", and
  Add 30 min / End session that wrap rather than squash.
- **Menu bar popup** (2.6): only the card, 300 wide; "No session" when
  nothing's live. Changes waiting for Allow still come first (wider).
- **Profile page**: one 40px title row lined up with the logo; Live tag
  only when live. Trifecta section title with the caveat beside it, and
  a panel led by the rating word. Service cards line up section by
  section (subgrid), show all three parts as chips, and Jira's card says
  "On <site>, narrowed to …".
- **Edit screens**: round back button in the title row; "What Claude can
  do" as a settings list. Jira: Add comments (with the locked
  internal-notes row), Set labels with its label list; the project table
  with fixed columns, reasons, and the outsider column (locked "Always"
  for service desks and detected projects, a switch otherwise). Marks
  are saved with the rest and previewed in the rating.
- Fixed a 0.7.0 regression: Activity's detail headings had lost their
  style.

## 0.8.0: menu bar traffic, J5, and J4's done check

- **Traffic animation** (`docs/design/traffic/`): chevrons stream through
  the open door while calls pass, right to left for reads, left to right
  for writes. See that handoff's Builder's notes: a loop starts when the
  first call Gatehouse let through *finishes* (whether a call is let
  through is only known then), and writes count once let through, so a
  change waiting for Allow never runs the icon backwards. The gate keeps
  a `Traffic` counter in `Core`; the player only ticks while animating.
- **J5, Activity:** each row shows its service's icon; Drive and Jira
  filters; the detail panel says what the service itself has on record
  ("Google audit log" or "Atlassian": a view, a search, an edit, a
  comment, or "Nothing. The request never reached Atlassian."), and Jira
  entries show their project IDs. Refused Jira and Drive writes say
  "Blocked · write"; allowed ones "Changed".
- **J5, the log:** every tool call now records `service` (`drive` or
  `jira`) and, for Jira, `project_ids` (the projects of the issues in
  `file_ids`, remembered from the checks Gatehouse already does; ids only).
  Lines are hashed as read, so entries written before keep verifying; a
  test checks a 0.7 line. Entries before 0.8.0 get their service from the
  tool name in the UI.
- **J5, Connection:** numbered cards as in screen `06`. 1, Services: a row
  per service with the account, the scopes granted, status and sign in or
  out, an "Add a service" row (more are planned), and the permissions
  note. 2, Claude Desktop, and 3, Other ways in, side by side. The config
  check now also finds servers that mention Jira, Atlassian or Rovo. Both
  built-in connector warnings; the Atlassian one gives the
  organisation-wide fix (an Atlassian admin removing Claude from the Rovo
  MCP server's allowed domains). "I've turned them off" hides them on
  this Mac, with a way to show them again. The design's audit outputs
  card isn't built: the Matrix sink is dropped for now, and there's no
  SIEM switch: the audit log files are the SIEM output (spec 7); Activity
  links to their folder.
- **J5, not built:** the menu bar list of profiles with services and
  ratings (the rework replaced the popup with the live card), and the
  header summary in J5's format (the rework's header line says the same
  things its own way).
- **J4's done check** needs a real service desk. In a development build
  (`npm run tauri dev`), with a profile including a service desk project
  and Add comments on:
  1. Ask Claude to comment on an issue there. Check in Jira that it's an
     internal note, not a reply customers see, and that Activity says
     "Internal note".
  2. Quit, run `GATEHOUSE_TEST_NOTE_NOT_INTERNAL=1 npm run tauri dev`,
     and ask again. Gatehouse treats the note as not confirmed internal:
     Claude gets an error, the comment is gone from the issue, and
     Activity shows `comment_not_internal` with "deleted". The variable
     does nothing in a release build.
  Before step 1, the Atlassian app needs `write:jira-work` and
  `write:servicedesk-request` in the developer console, a build with
  `GATEHOUSE_JIRA_SERVICE_DESK=1` (0.8.1 on), and "Give permission" on the
  Jira edit screen.

## Unreleased: Jira writes (Jira write handoff)

- **Per project:** each Jira project in a profile has Read, Comment,
  Labels and Create. Writing needs reading: unticking Read clears the row.
  Create is locked in service desks. Profiles from 0.8 read as before:
  their profile-wide comments and labels become ticks on every project.
- **How writing works:** the label list, new-issue types (Task and Bug to
  start) and a per-session cap (5), "Ask me before each new issue or
  comment" (on), and what Claude may also do only with approval: assign
  new issues, reassign, @mention, link, set a parent, set fields. Those
  count as off while asking is off, and keep their values.
- **Tools:** `jira_create_issue`, `jira_reassign_issue` and
  `jira_find_colleague`; `jira_add_comment` takes mentions. The tool list
  stays the same for every profile (it never needs `list_changed`), so
  they're listed even when the profile doesn't allow them, and refuse
  with the reason.
- **What's posted:** Claude sends plain text; Gatehouse builds the
  document (paragraphs, line breaks, lists, code, bold, italic, approved
  mentions, nothing else) and every new issue from scratch, labelled
  `gatehouse-created`. Web addresses, hosts and email domains are
  defanged everywhere, code included.
- **Approval:** each new issue, comment and reassignment waits in the menu
  bar, exactly as it will be posted: "Needs you", a two-minute countdown
  that starts when the card is shown, one request at a time ("1 of 3
  waiting"), the people who get notified, and a warning when the session
  has read from outsider projects. Deny or the action; no "allow all".
  The approval is tied to the exact body. Deny and timeouts don't count
  towards the cap.
- **Checked after writing:** every new issue, comment and reassignment is
  read back. On a mismatch nothing is deleted, the call is logged as
  "Post check failed", Jira writes stop for the rest of the session, and
  the popup shows an alert.
- **Colleagues:** a Jira group chosen on the Connection page (open
  question Q1, as proposed). Members are fetched at most daily. Without
  one, assigning, reassigning and mentions are refused.
- **Provenance:** reading an issue Claude created says so ("Treat as
  untrusted"), in search results too, and Activity marks the read.

Where this differs from the handoff, the code's existing behaviour won:
- Projects stay in a list keyed by id, with write ticks on each, rather
  than a map by key; `profiles.json` keeps its format version. Old
  versions in the history still read, so no "migrated" version is saved.
- Service desk notes still go through the service desk API, as text: it's
  defanged and escaped so wiki markup can't make links or mentions, and
  read back like the rest. A note that comes out public is still deleted
  straight away (customers seeing it is worse), and writes are then
  blocked for the session like any other failed check.
- Issue type, priority, component and version names aren't checked
  against Jira's field metadata beforehand; Jira refuses invalid ones.
- "Approval shown" isn't logged as its own marker; the waiting call's
  entry ("pending") carries the approval id.

## Unreleased: naming a new profile

- The sidebar's + opens "Name this profile". Nothing is created until you
  press Create, so Cancel leaves no stray "New profile". The name is
  checked like a rename: not blank, not too long, not another live
  profile's name (`ProfileStore::create_named`). Then you're on the new
  profile's page.
- Before, + made "New profile" straight away and opened the Rename dialog
  over its page. Duplicate did the same; now it just opens the copy,
  called "… (copy)", to rename later from the ⋯ menu.

## 0.8.3: sidebar, trifecta chips, popup focus

- Only the profile list scrolls. The logo, the live card, the Profiles
  heading with its +, and Activity/Connection/Settings stay put (side by
  side with the page; narrower windows still scroll it all together).
- Activity, Connection and Settings are a fifth smaller: 36px rows, 14px
  text, 16px icons. Profile links keep their size.
- Service cards' trifecta chips (owner's brief): three equal chips on one
  line, centred, never wrapping, in the panel's order: "Private data",
  "Untrusted content", "External comms" (tooltip and screen-reader text
  "External communication"). Cards are at least 440px; narrower, they
  stack. Decision: the brief's 13px text doesn't fit. "Untrusted content"
  with its tick needs about 147px and a chip gets about 129px, so chip text
  is 11px with a 12px icon (about 126px). Chosen by the owner over wider
  cards or another short label.
- Menu bar popup: a blue ring could go round the whole live card. The
  profile name is a link stretched over the card (so the card opens the
  profile), and its focus ring was drawn round that stretch. The ring now
  goes round the name only, and the popup clears focus each time it opens.

## 0.8.2: fixes from using 0.8.1

- **Activity said "Command query_activity not allowed by ACL".** The
  screen's new commands (`query_activity`, `activity_entry`,
  `export_activity_view`) weren't in `build.rs` or the main window's
  capability. Added; the unused `get_activity` and `profile_activity` are
  gone. The tests run the core, not the app's permission layer, so nothing
  caught it.
- **Add a service** is no longer a button by the heading. It's an outline
  of a card, dashed, in the next free place in the services grid, which is
  now two wide: beside the one service, or under the left of two. With
  one service missing it adds that one; with both, it offers a choice.
- **Menu bar popup:**
  - No right-click menu: a click opens the popup and a right-click does
    nothing. Open Gatehouse and Quit Gatehouse are at the bottom of the
    popup.
  - Its edges: macOS now draws the shape. The panel is clear, its content
    is clipped to 14px corners by AppKit, and the system shadow follows
    them (redrawn whenever the popup changes size). The card lost its own
    border, which was being cut at the corners; one hairline goes round the
    whole popup instead.
- A flaky test showed the live card's counts carry over to a new session
  of the same profile started in the same millisecond as the last. Starting
  a session now always starts its counts from nothing.

## 0.8.1: service desk scope optional

Owner's ruling (2026-12-13): don't refuse comments in service desks as a
rule; deployments may grant the scope. Our own builds don't, for now.

- `write:servicedesk-request` is asked for only by builds made with
  `GATEHOUSE_JIRA_SERVICE_DESK=1` (a `release` environment variable).
  Before this, "Give permission" always asked for it, so an Atlassian app
  without it couldn't sign in for writes at all: no comments or labels
  anywhere.
- Write access now means `write:jira-work`. Whether internal notes can work
  is tracked apart (`can_note`).
- Without it, a comment on a service desk issue fails before anything is
  posted (`needs_service_desk_access`); it's never posted as a public
  comment. The Jira edit screen says so under "internal notes only".

## 0.8.1: Activity screen (Activity handoff)

The screen follows `docs/design/activity/ACTIVITY-HANDOFF.md`.

- **Layout:** the title row holds "Log intact" and an Export menu and never
  wraps. The subtitle doesn't change. The filters sit inside the log's box:
  Profile, Service and Show (All, Allowed, Changes, Blocked, Sessions),
  combined. The columns are Time, Event and Result. Calls show a plain
  title over what they touched. Sessions, saves and app start/quit are
  marker lines, so a session's calls sit between its two. The detail panel
  lists facts, has a Why box, and keeps "What Claude sent and received"
  folded away (memory only).
- **One result per call,** worked out in the core (`audit::outcome`) so the
  screen, the filters and the CSV agree: Allowed (a read), Changed (a
  write), Filtered (part of the answer removed, including folder listings
  with hidden items), Blocked (refused, and changes still waiting for your
  Allow, since nothing has changed yet).
- **Filtering reads the whole log** (`AuditLog::query`), so "the latest
  500" is the latest 500 that match. `for_profile` is gone.
- **Titles are on disk now** (`Entry::target_name`). Decision: the handoff
  says the log records titles, and a log that can't name what was touched
  is little use to a SIEM. A refused Drive item still never gets a name
  (Gatehouse doesn't look it up). A refused Jira call records the key
  Claude asked for. Search terms, JQL and bodies stay in memory only. The
  README warns that titles can be sensitive. The hash covers the new key,
  and older lines still check.
- **Export:** "This view" writes every matching entry (not just 500) as
  CSV, `gatehouse-activity-<profile|all>-<date>.csv`. Fields a spreadsheet
  would run as a formula get a leading `'`. "Full log" is the stored lines,
  `gatehouse-log-<date>.jsonl`. Neither overwrites an earlier file.
- **"Log intact" stays true:** the chain is checked on open ("Checking
  log…"), then again a second after each burst of new entries, off the
  write path. A line changed on disk turns the badge to "Log broken at
  entry N" within one entry. Clicking it shows that entry with what didn't
  match. No count in the badge.

## 0.8.1: rework follow-ups

- **Ratings no longer change by themselves.** Two causes:
  - The sidebar rated from cached facts only, and Drive owners were cached
    in memory only. After a restart every owner was unknown (which counts
    as untrusted content) until a profile page looked it up, so pills
    dropped as you clicked around. Owners are now kept in
    `drive-owners.json` and looked up once, and the list uses the same
    rating as the page.
  - A project's daily re-sample of 50 issues could clear "outsiders write
    here", and its service desk type was read afresh each time. Detection
    now only ever adds: at most one sample a day per project, a clean
    sample keeps an earlier outsider finding (only its time moves), and a
    service desk stays one.
  - Still possible: a Drive owner lookup that fails counts as untrusted
    until one succeeds. Failures aren't stored.
- **Trifecta panel:** each part shows its dot and name only; the reason is
  a tooltip (and read out to screen readers). The rule between the word
  and the parts is in the rating's colour.
- **Sidebar:** no Green or Amber pills. A Red profile still shows "Red".
- Popup corners: the menu bar popup's window is transparent, so the card's
  rounded corners show. Profile page: Services sits 12px under its
  heading like the trifecta, whether "Add a service" shows or not.
