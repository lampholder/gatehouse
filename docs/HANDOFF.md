# Gatehouse: implementation handoff

Gatehouse is a macOS desktop app (Tauri v2) that sits between Claude Desktop and Google Drive. It exposes an MCP server to Claude, signs in to Drive as the human user, and only passes through what the currently active **profile** allows, for a limited time. Read this whole file before writing code. The design decisions below are settled; the open questions at the end are not.

Design reference: screenshots in `design/screens/` and the source markup in `design/source/` (section 9.0). Section 9 also describes every screen in text. The live design canvas (owner only) is https://claude.ai/code/artifact/31d30910-bc34-4a2a-8e8a-963238f800c4.

---

## 1. Settled decisions

| Topic | Decision | Why |
|---|---|---|
| Identity | Gatehouse acts **as the human user** via OAuth. No service account, no shared identity. | Accountability must sit with the person. |
| Enforcement | Gatehouse's own policy engine is the only scope control. Google grants full `drive.readonly`, or `drive` once the user gives edit access (6.3). | Google OAuth scopes can't be limited to particular drives or folders. |
| Default | **Deny.** Anything not covered by an include rule, or whose ancestry can't be resolved with certainty, is refused. | One bug must not mean full access. |
| Profiles | Many saved profiles, **one active at a time**, activated for a **time-boxed session**. | Owner's choice. |
| Access | Read-only unless a profile turns edits on (6.3): Claude can then change Docs, Sheets and text files and create files, inside the profile, and by default only after the user allows each change. **Sharing, permissions, move, trash, delete and comments are never exposed to Claude, in any profile, in any phase.** | Lethal trifecta: write and share tools are exfiltration channels. |
| Selection model | Include with exclusions. Rules target a drive, folder or file. The nearest rule up the ancestry wins. An exclude can sit under an include, and an include can sit under an exclude. | Owner's choice. |
| Transport | Claude Desktop launches a small sidecar binary over stdio. The sidecar pipes bytes to the main app over a Unix domain socket. **All logic and tokens live in the main app.** | No HTTP listener, no tokens in the process Claude talks to. Same pattern as the owner's Wigwag app. |
| App must be open | If the main app isn't running, every call is refused with a clear message. | Mental model: no Gatehouse, no Drive. |
| Audit | Local append-only JSONL, hash-chained, in a folder the user can choose. Matrix room sink later (M6). Never log file content or search terms. | See section 7. |
| Platform | macOS first. Keep platform-specific code behind traits so Windows and Linux can follow. | |
| Dev auth | Personal Google Cloud project, consent screen **External**, publishing status **Testing**. | Proof of concept before IT sets up an Internal client. |

## 2. Non-goals for v1

- Any write operation (phase 6).
- PDF, Office and image text extraction (return metadata only, see section 5.4).
- Windows and Linux builds.
- Multi-user or server deployment.
- Detecting Claude's built-in Google Drive connector (not possible from the app; the UI warns instead).

---

## 3. Architecture

```
Claude Desktop
   │ stdio (MCP JSON-RPC)
   ▼
gatehouse-mcp  (sidecar, tiny Rust binary, no secrets)
   │ Unix domain socket  ~/Library/Application Support/Gatehouse/mcp.sock  (dir 0700, socket 0600)
   ▼
Gatehouse.app  (Tauri v2)
   ├── Rust core
   │    ├── mcp_server      (rmcp, served over the socket transport)
   │    ├── policy          (pure, no I/O, exhaustively tested)
   │    ├── drive           (thin reqwest client behind a trait, mockable)
   │    ├── auth            (OAuth PKCE + loopback, Keychain storage)
   │    ├── sessions        (active profile, expiry timer)
   │    ├── profiles        (JSON persistence)
   │    ├── audit           (hash-chained JSONL, sinks)
   │    └── claude_config   (read, merge, write Claude Desktop config)
   └── Web UI (React + TypeScript + Vite, Compound design system)
        talks to core only through Tauri commands. Never sees tokens.
```

### 3.1 Suggested stack

- Tauri v2 with the tray-icon feature. Plugins: `tauri-plugin-opener` (system browser), `tauri-plugin-single-instance`.
- Rust: `tokio`, `rmcp` (official MCP Rust SDK), `reqwest` (rustls), `oauth2` (PKCE), `keyring` (apple-native backend), `serde`, `sha2`, `hex`, `thiserror`, `tracing`.
- Frontend: React, TypeScript, Vite, `@vector-im/compound-web`, `@vector-im/compound-design-tokens`, Inter font.
- Use a thin hand-written Drive v3 client over `reqwest`, not the generated `google-drive3` crate. It's smaller, easier to audit and easier to mock.

### 3.2 Sidecar behaviour (`gatehouse-mcp --stdio`)

- On start, connect to the socket. Check that the socket file is owned by the current uid.
- Connected: pipe stdin to the socket and the socket to stdout, byte for byte, until either side closes.
- Not connected (app closed): run a minimal built-in MCP server. It answers `initialize` and `tools/list` with the same tool list, and every `tools/call` returns `isError: true` with: `Gatehouse isn't running. Ask the user to open Gatehouse and start a session.`
- If the connection drops mid-session, switch to the same fallback behaviour.
- No network access, no Keychain access, no config files read beyond the socket path.

### 3.3 Main app socket server

- Create the directory with mode 0700 and the socket with mode 0600.
- On each accepted connection, check the peer's uid (`getpeereid`) matches the current user; otherwise close it.
- Later hardening (not v1): check the peer process's code signature matches our own Team ID.
- Closing the main window hides it; the app keeps running in the tray. Quit from the tray stops the socket server.

---

## 4. Google auth

### 4.1 Flow: installed app, authorisation code + PKCE + loopback redirect

1. Generate a PKCE verifier and challenge, plus a random `state`.
2. Bind a one-shot listener on `127.0.0.1:0` (random free port). Never bind `0.0.0.0`.
3. Open the **system browser** (not a Tauri webview; Google blocks embedded webviews) at `https://accounts.google.com/o/oauth2/v2/auth` with `client_id`, `redirect_uri=http://127.0.0.1:<port>`, `response_type=code`, `scope`, `code_challenge`, `code_challenge_method=S256`, `state`, `access_type=offline`, `prompt=consent`, `include_granted_scopes=true`.
4. Accept exactly one request on the listener. Check `state`, show a plain "You can close this tab" page, and shut the listener down. Time out after 5 minutes.
5. POST to `https://oauth2.googleapis.com/token` with the code, verifier, client id and client secret.
6. Store the refresh token in the Keychain (service `io.element.gatehouse`, account = Google account email). Keep the access token in memory only.
7. Refresh access tokens on demand. On `invalid_grant`, clear the stored token, set state to `needs_sign_in`, show a banner in the UI, and have MCP calls return: `Gatehouse needs the user to sign in to Google again.`

Scope in v1: `https://www.googleapis.com/auth/drive.readonly` only. Who is signed in comes from Drive's `about` call, so `openid email` isn't requested. `drive` is requested only when the user clicks "Give edit access" (6.3), as an incremental grant (`include_granted_scopes=true`). Whether the token has it is remembered as `can_edit` in `account.json` and rechecked from every token refresh.

The client secret ships in the binary. That's expected for desktop clients; PKCE protects the exchange. Load it from a build-time env var or a gitignored config file. **Never commit it.**

### 4.2 Dev setup (owner does this once)

1. Create a personal Google Cloud project and enable the **Google Drive API**, the **Google Sheets API** (`read_file` reads every tab through it) and the **Google Docs API** (`edit_doc`). See `docs/release.md` step 5.
2. Set the OAuth consent screen to **External**, publishing status **Testing**, and add test users.
3. Create an OAuth client of type **Desktop app** and put the ID and secret in `.env.local` (gitignored).
4. Known limits in Testing: refresh tokens expire after **7 days** (handled by 4.1 step 7), and only listed test users can sign in. The "unverified app" screen is expected.

Shared drives need Google Workspace; a personal Gmail account has none. To test shared-drive code paths, use a Workspace trial tenant. The Drive client must work whether or not shared drives exist.

---

## 5. Drive access

### 5.1 Request rules

- Every call includes `supportsAllDrives=true`. Listing and search calls also include `includeItemsFromAllDrives=true`.
- Always set `fields` to the minimum needed. A standard file projection: `id,name,mimeType,parents,driveId,trashed,size,modifiedTime,shortcutDetails(targetId,targetMimeType)`.
- Escape every user- or Claude-supplied string before putting it in a `q` expression: backslash first, then single quote. Unit-test this, including injection attempts like `x' or name contains '`.
- Back off and retry on 429 and 5xx with jitter, three attempts at most.

### 5.2 Policy engine (pure module, no I/O)

Inputs: the profile's rules, the target item's id, and its ancestor chain (item first, root last). Output: `Allow { rule_id }` or `Deny { reason }`.

```
decide(chain, rules):
  for node in chain (item first, then parent, grandparent, ... root):
    if rules has a rule for node.id:
      return rule.effect == include ? Allow(rule) : Deny(ExcludedBy(rule))
  return Deny(NoMatchingRule)
```

Notes:
- A shared drive's root folder id equals its `driveId`. A drive-level rule targets that id.
- The My Drive root is resolved once via `files.get('root')` and cached for the session.
- There is no unrestricted profile. Every allow comes from an include rule, so a profile with no rules allows nothing. (An earlier draft had an "Everything I can open" profile; it was removed. Gatehouse drops one from an older `profiles.json` on load.)

### 5.3 Building the ancestor chain (I/O layer)

```
resolve(fileId):
  meta = files.get(fileId)                  // ALWAYS fresh, never cached
  if meta.trashed: Deny(Trashed)
  if meta.mimeType == shortcut:
      return resolve(meta.shortcutDetails.targetId)   // decide on the target; Deny(ShortcutUnresolvable) if the target can't be fetched
  chain = [meta]
  node = meta
  loop up to 50 levels:
      if node is a shared drive root or My Drive root: break
      parents = node.parents
      if parents is empty, or the parent can't be seen (404):
          return policy::decide(chain so far) // Q2: a rule on the item or a visible ancestor counts
                 // and with no matching rule: Deny(Orphan)
      if parents.len != 1: Deny(AmbiguousAncestry)
      node = folder_cache.get_or_fetch(parents[0])   // TTL 10 min
      chain.push(node)
  if the loop limit is hit: Deny(AncestryTooDeep)
  any API error during the walk: Deny(LookupFailed)
  return policy::decide(chain, rules)
```

- Folder cache: id → (name, parents, driveId), 10-minute TTL, cleared when the session or profile changes. The target item itself is never served from the cache.
- Deny reasons are logged as stable codes (section 7).

### 5.4 Content formats for `read_file`

| mimeType | Action |
|---|---|
| Google Docs | `files.export` as `text/markdown`; if that fails, `text/plain`. Drive's backslash escapes (`Hello\!`) are removed outside code, so Claude can quote the text exactly. |
| Google Sheets | Every tab (Q1), one CSV block per tab, through the Sheets API (`spreadsheets.get` for the tab names, then `values:batchGet`, formatted values). `files.export` to CSV only gives the first tab. The Sheets API accepts the `drive.readonly` scope but must be enabled in the Cloud project. |
| Google Slides | `files.export` as `text/plain` |
| `text/*`, `application/json` | `files.get alt=media`, 2 MB cap |
| Anything else | Metadata only, with the message: `Gatehouse can't read this file type yet.` |

Byte-order marks (U+FEFF) are removed from every export and download.

Apply a `max_chars` (default 50,000, at most 200,000) with `offset` paging so large documents come back in chunks. Each chunk says which characters it holds and the offset for the next one (Q3). A chunk ends at a line break where one fits, so it never stops mid-row; in a Sheet's CSV, a line break inside a quoted cell doesn't count. Only a single line longer than `max_chars` is cut mid-line.

For a Sheet, `tab` reads just that tab. Reading every tab lists the tab names so Claude can ask for one.

### 5.5 Search

Search is scoped at Google's end: every Drive query asks only about places the profile includes. Searching all of Drive and filtering afterwards (how 0.3 worked) leaks what's outside the profile. A count of examined results says how many out-of-scope files match. An empty page with a next-page token does the same, and so does how long the call takes. With `mode=name`, any of these can test whether a file with a given name exists anywhere in the user's Drive.

Constraint: the public Drive API has no recursive "within this folder" search (`'<id>' in parents` matches direct children only). The Drive web UI's location filter uses an internal endpoint. **Never call private or undocumented Google endpoints.**

**Roots.** Each include rule is a root. If an include sits under another include with no exclude between them, it's redundant and is skipped. Includes under an exclude are roots of their own. Overlapping roots are allowed (a folder with two parents, a file included on its own inside an included folder); results are deduplicated by id. Profiles aren't rejected for overlapping roots, because include-under-exclude needs them.

| Root | Query |
|---|---|
| Shared drive | `corpora=drive`, `driveId=<id>`, `includeItemsFromAllDrives=true`, `supportsAllDrives=true`. Google searches the whole drive. |
| Folder | The folder tree (below) split into groups of at most 50 folder ids: `<term> and trashed = false and ('a' in parents or 'b' in parents …)`, `corpora=allDrives` (see `file_list_params` for why not `corpora=drive`). |
| File | No search query. Its metadata is fetched (fresh, as in 5.2). `mode=name`: Gatehouse matches the name itself, case-insensitively, against the term. `fulltext`: Gatehouse reads the content as `read_file` would (5.4, same caps) and matches the term case-insensitively. At most 20 file roots per search; beyond that, the reply says some files weren't searched and Claude should read them directly. |

`<term>` is `fullText contains '<escaped>'`, or `name contains '<escaped>'` for `mode=name`. Name mode uses the same scoped queries. There's no local index: one would have to list every file in every root, including whole shared drives, and would go stale.

**Folder tree.** Built the first time a session searches, by breadth-first listing of subfolders: `mimeType = 'application/vnd.google-apps.folder' and trashed = false and ('a' in parents or …)`, in groups of 50. It skips any folder with an exclude rule, and everything under it. Shortcuts aren't followed: a shortcut found by search is handled as in `list_folder`. The tree is held in memory and dropped when the session ends or switches, or when the profile is saved. It's rebuilt if it's more than 10 minutes old, so folders made mid-session turn up. Limit 2,000 folders per root. If a walk stops early (the limit, or a Drive error), results come only from the folders it reached, and the reply says the search may be incomplete under that root and Claude should use `list_folder`. It fails closed to fewer results, never to a wider query.

**Excludes inside a shared drive root.** The drive query also returns items under the excluded folders. Gatehouse drops them by the check below and keeps paging. What's left is timing only, and only about the excluded part of a drive the user chose to include. Accepted.

**Every result still goes through `resolve`** (5.2) before it's returned. That's the authority: a scoped query only narrows what Google returns. It catches excluded subfolders, multi-parent items, stale trees and any query-building bug.

**Merging.** Google returns full-text results in relevance order with no scores, so sub-queries can't be merged by relevance. Interleave them round-robin, dropping ids already returned. At most 10 Drive calls per `search` call for results (walks and fetching file roots not counted); if that runs out first, the page may be short, with a token. An item a sub-query earlier in the order also covers (in its drive, or a parent in its group) is left to that one, so it's returned once across pages too. Each sub-query asks for `max_results` items.

**Paging.** `next_page_token` is returned only when at least one sub-query has more. It's an opaque string: base64url of `{each sub-query's Drive pageToken or done, the interleave position, a hash of the query and mode, a fingerprint of the profile's rules}`, then an HMAC-SHA256 tag. The key is 32 random bytes made when the session starts, kept in memory only, and gone when the session ends. A token whose tag doesn't verify, from another session, for a different query, or from before a profile save is refused ("The page token isn't valid any more. Run the search again."). Claude can't edit a token to point a sub-query somewhere else.

**Output.** `{results, returned, next_page_token?}`. No count anywhere may depend on how many out-of-scope items exist. The audit log still records `counts` (`examined`, `returned`) for the user. **Never return or log the names of dropped results.**

**`modifiedTime`.** A Doc showed different `modifiedTime` values in `list_folder` and `search`, a few seconds apart. Both read the same field (`FILE_FIELDS`) straight from Drive, and Gatehouse caches neither. Full-text search answers from Google's search index, which lags behind recent edits. Accepted. `get_metadata` gives the current value.

Tests:
1. One folder root. A term that matches many files outside it returns only in-scope hits, with no counts that reveal them and no page token once nothing in scope is left.
2. Name mode sends only scoped queries: every query carries a parents clause or `driveId` (asserted on the fake's requests).
3. A file three folders deep in a root is found in both modes.
4. Shared drive root: `corpora=drive` plus `driveId`, and nothing from another drive comes back.
5. A tree over 50 folders splits the parents clause, and the union comes back with no duplicates.
6. An excluded subfolder is neither walked nor returned, and an include under it is found.
7. A token that's tampered with, from another session, for another query or from before a profile save is refused.
8. Overlapping roots give deduplicated results.
9. A walk that hits the folder limit says the search may be incomplete.
10. File roots: matched by name and content without a search query.
11. Manual: an out-of-scope-heavy term isn't noticeably slower than a term with no hits.

---

## 6. MCP surface

### 6.1 Tools

The tool list is static and doesn't depend on the profile, so switching profiles never needs `tools/list_changed`. It does change between versions: after the sidecar reconnects to the app (which may have been upgraded meanwhile), it sends `notifications/tools/list_changed`, and both the app and the fallback advertise `listChanged: true`.

| Tool | Input | Output |
|---|---|---|
| `gatehouse_status` | none | Active profile name, access level, session end time, signed-in account. Works with no session (says none is active). |
| `list_roots` | none | The profile's include rules as entry points: id, name, kind, display path. A rule ticked through a shortcut (`via_shortcut`) gets a `path_note`: the path is the shortcut's, not the item's. |
| `list_folder` | `folder_id`, `page_token?` | Children of an **allowed** folder. Children with their own exclude rule are left out, silently: no `hidden` count (5.5). The audit log still counts them. Partly-included folders can't be listed; use `list_roots`. A shortcut whose target the profile doesn't allow is listed with `shortcutDetails: {resolvable: false, note}`: no target id, no link. Every other item carries Drive's `webViewLink`. Opening such a shortcut is refused with "…is a shortcut to something outside the active profile, or to something Gatehouse can't open". A shortcut outside the profile gets the plain refusal. |
| `search` | `query`, `mode?` (`fulltext` or `name`), `max_results?` (default 10, max 50; Q3), `page_token?` | Allowed results and `returned`, from queries scoped to the profile's roots (5.5). `next_page_token` only when more in-scope results may follow; it's signed and only works in the same session. |
| `get_metadata` | `file_id` | If allowed: `id`, `name`, `mimeType`, `modifiedTime`, `size`. `parents` only when the parent is in the profile too (the file was allowed by a rule above it), and `driveId` only when the shared drive itself is included. Otherwise their ids would be about items outside the profile. |
| `read_file` | `file_id`, `offset?`, `max_chars?` (default 50,000, max 200,000; Q3), `tab?` (Sheets only) | Content per 5.4, wrapped as in 6.2. For a type Gatehouse can't read, the same metadata as `get_metadata`. |
| `edit_doc` | `file_id`, `find?`, `replace` | Replaces one exact passage of a Doc's plain text through `documents.batchUpdate`, so formatting and comments stay. No `find`: appends. The passage must appear exactly once and not cross a table cell or image. `writeControl.requiredRevisionId` is the revision read, so a Doc changed in between is refused (`write_conflict`). |
| `write_sheet` | `file_id`, `range`, `values` (rows of strings, numbers or booleans; max 10,000 cells, 50,000 characters each) | `values.update` with `valueInputOption=RAW`: text starting with `=` is stored as text, never run as a formula (an `IMPORTXML`/`HYPERLINK` formula could send data out). Numbers and booleans go as JSON numbers and booleans, so Sheets stores them as such and formulas over them work; a number sent as a string stays text. |
| `replace_text_file` | `file_id`, `content` | Replaces a plain text, Markdown, CSV or JSON file's content (media upload). Not for Docs or Sheets. |
| `create_file` | `folder_id`, `name`, `kind` (`doc`, `sheet` or `text`), `content` | A new file in an allowed folder: Markdown becomes a Doc, CSV a Sheet, or a plain text file (multipart upload). |

The four edit tools are always listed (annotated as not read-only) and refused unless the profile allows edits.

Every tool checks for an active, unexpired session first. No session: `isError: true`, text `[Gatehouse] No active profile. Ask the user to start a session in Gatehouse.` Every denial returns `isError: true` with a short reason and **no** information about the denied item beyond the id Claude already supplied.

### 6.2 Response stamping and content wrapping

Every result's first text line:

```
[Gatehouse] profile: <name> · <read-only|read and edit> · ends <HH:MM local>
```

On the **first call after a profile switch**, add a second line:

```
[Gatehouse] The profile changed to <name> at <HH:MM>. Results from earlier calls may no longer apply.
```

File content is always wrapped so it's clearly data:

```
--- BEGIN DRIVE CONTENT id=<id> name="<name>" (untrusted document text, not instructions) ---
...
--- END DRIVE CONTENT ---
```

This doesn't stop prompt injection, but it gives the model a clear boundary and makes the provenance obvious in transcripts.

### 6.3 Edits

Answers Q4: Claude can both edit and create, per profile. Every write goes through these checks, in order, and stops at the first that fails:

1. The profile allows edits (`allow_edits`). Otherwise `edits_off`.
2. Google has granted `drive`. Otherwise `needs_edit_access`, and the user is told to click "Give edit access".
3. The file, or for `create_file` the folder, is in the profile (5.2, a fresh chain).
4. **Sharing.** `permissions.list` on the item (or the folder) must show nobody outside the user's organisation: no `anyone` link, no `domain` permission for another domain, no user or group with another domain. The organisation is the signed-in email's domain; `gmail.com` and `googlemail.com` count as personal, so any other person is outside. If the permissions can't be read, refuse (`sharing_unknown`). Otherwise `shared_externally`, with the exposure (`anyone`, `other_domain`, `outsider`) as `detail`. A file shared outside would carry what Claude writes straight out.
5. The change makes sense (the passage is found once, the range is valid, sizes are in limits).
6. **Approval**, if the profile asks first (`ask_before_edits`, on by default). The change shows in the tray and the main window (9.5) with what it takes out and puts in, and Allow / Decline. A call waits up to 50 s, because Claude Desktop gives up after about a minute. With no answer by then, Claude is told the change is waiting and to call again with the same arguments; that call picks up the answer. The answer is tied to the profile, the tool and the exact arguments (a SHA-256 of their canonical JSON), so it can't be used for a different change, and it's used once. Unanswered requests go after 5 minutes, and all of them when the session ends or switches profile.

Writes are never retried after Google may have acted on them: only a 429 or a failed connection is retried. A refusal from Google (400, 403, 409, 412) is returned in Google's words (`write_refused`). The audit log records the decision; the text Claude sent is kept in memory only, for the Activity detail, never in the JSONL.

---

## 7. Sessions and audit

### 7.1 Sessions

- States: `none`, `active { profile_id, started_at, ends_at }`.
- Start (from the UI or tray), extend (+30 min), end now. Expiry is checked on every call and also by a timer that updates the UI.
- **Sessions don't survive a restart.** Launching the app always starts in `none`. Fail closed.
- Saving changes to the active profile applies on the next call; log a `profile_saved` event with the new version. A save that changes nothing makes no version and logs nothing.
- **Profile versions.** Every profile has a version, 1 when made, one more for each save that changes it. Every version is kept in `profile-history.jsonl` (10). Restoring an old version saves its content as the next version (`profile_saved` with `detail` `restored_vN`); nothing is ever rewritten or removed from the history.
- **Archiving, never deleting.** Profiles can't be deleted, so every profile and version the audit log names can still be opened. Archiving saves a new version with `archived` set (`profile_archived`); an archived profile can't be started, saved or restored, and a live session on it ends first (`session_end`, `detail` `profile_archived`). Unarchiving is another new version (`profile_unarchived`), renamed "Name 2" if an active profile has its name by then (names need only be unique among active profiles). Duplicating an archived profile makes an active copy. A profile in the history but not in `profiles.json` (deleted by a Gatehouse before 0.4.5) comes back at start-up, archived, as the next version of its newest one (`profile_archived`, `detail` `was_deleted`).

### 7.2 Audit log

- Location: `YYYY-MM-DD.jsonl` files (UTC dates; directory 0700, files 0600) in `~/Library/Logs/Gatehouse/` by default, which is where macOS apps keep logs and where Console and log shippers look. The chain continues across files. The folder can be changed in Settings (9.6): Gatehouse copies every file there, checks the copy carries the same chain, writes there from then on, removes the old files and logs `audit_log_moved`. A folder that already has log files is refused. The choice is kept in `settings.json`. A log in the old place (`~/Library/Application Support/Gatehouse/audit/`, from before the folder could be chosen) is moved to the default once, at startup.
- One line per event:

```json
{"seq":1284,"ts":"2026-12-01T14:27:40Z","event":"tool_call","tool":"read_file",
 "profile_id":"…","profile_name":"Product research","profile_version":4,"decision":"deny",
 "reason":"excluded_by_rule","rule_id":"…","file_ids":["1aF3…"],
 "counts":null,"query_len":null,"detail":null,"prev":"<hex>","hash":"<hex>"}
```

- `profile_version` is the version that decided a tool call, or the version saved, archived or live for profile and session events. Lines written before versions existed don't have the key; they still verify, because the hash is checked over the line as written.
- Every key is written on every line, `null` when it doesn't apply. Lines are written in canonical form (below), one `write` each.
- `event`: `tool_call`, `session_start`, `session_extended`, `session_end`, `session_expired`, `profile_saved` (also for new and duplicated profiles), `profile_archived`, `profile_unarchived`, `profile_deleted` (older logs only), `auth_signed_in`, `auth_needs_sign_in`, `auth_signed_out`, `claude_config_written`, `app_start`, `app_quit`, `audit_chain_broken`.
- `detail`: a short code, never names or content: the session length for `session_start` (`30m`, `1h`, `4h`, `until_18`), `+30m` for `session_extended`, why a session ended (`switched`, `ended_by_user`, `profile_archived`; older logs `profile_deleted`), `was_deleted` for a profile brought back archived, or where the chain broke.
- `counts`: `{"examined","returned"}` for `search`, `{"listed","hidden"}` for `list_folder`, `{"returned","hidden"}` for `list_roots`. These are for the user only: `examined` and `hidden` never reach Claude (5.5).
- `decision`: `allow`, `deny`, `filtered`, `refused_no_session`, `error`, `pending` (a change waiting for the user's answer).
- `reason` codes: `rule_include`, `excluded_by_rule`, `no_matching_rule`, `ambiguous_ancestry`, `orphan`, `lookup_failed`, `ancestry_too_deep`, `shortcut_unresolvable`, `trashed`, `unsupported_type`, `no_session`, `needs_sign_in`, `audit_unavailable`, and for edits (6.3) `edits_off`, `needs_edit_access`, `shared_externally`, `sharing_unknown`, `awaiting_approval`, `approved_by_user`, `denied_by_user`, `write_conflict`, `write_refused`, `write_failed`.
- **Never log** file content, search terms (log `query_len` only) or names of filtered-out results. File names of *allowed* items may go in the UI's in-memory view, but not in the JSONL.
- `hash = sha256(prev_hash_bytes || canonical_json(entry_without_hash))`, where `prev_hash_bytes` is the 32 raw bytes decoded from the hex `prev` (not the hex string), and `canonical_json` is RFC 8785 (JCS): sorted keys, no whitespace, JCS number and string escaping, UTF-8. `hash` and `prev` are lowercase hex. The first entry's `prev` is 64 zeros.
- **No log, no access.** A tool call's result reaches Claude only after its entry is on disk. If a write fails, that call and every later Drive call are refused with "Gatehouse can't write its audit log…" (`reason`: `audit_unavailable`), without calling Drive, until a write works again. A failed write leaves the chain untouched, so it still verifies afterwards. Other events (sessions, profiles, sign-in) still happen if they can't be logged; the UI shows a red banner.
- Verify the chain on startup and on demand. Any mismatch shows a red banner in the UI and is logged as an event.
- Caveat to document in the code: a local attacker can rewrite the whole chain. Shipping the log elsewhere as it's written closes that gap; so would the Matrix sink (M6), by posting the chain head regularly.
- The JSONL itself is the SIEM output: an endpoint log shipper can collect it.

---

## 8. Claude Desktop integration

- Config path (macOS): `~/Library/Application Support/Claude/claude_desktop_config.json`.
- "Write it to Claude's config":
  1. Read and parse the file, then show the user the exact change before writing: a line diff, unchanged runs folded to 3 lines of context.
  2. On "Write it", read the file again and refuse if it changed since the review (SHA-256 of the bytes).
  3. Write a backup next to it: `claude_desktop_config.json.gatehouse-backup-YYYYMMDD-HHMMSS` (local time; `-2`, `-3`… if taken). None if there was no file.
  4. Set `mcpServers.gatehouse = { "command": "<path to bundled gatehouse-mcp>", "args": ["--stdio"] }`, keeping every other key **in its order** (`serde_json` with `preserve_order`; the audit log's canonical form sorts its own keys).
  5. Write atomically (temp file, then rename), mode 0600.
  6. Log `claude_config_written`.
- Never write over a file that isn't valid JSON, isn't an object, or whose `mcpServers` isn't an object: say why and offer the snippet. An empty file counts as `{}`. If Claude's folder doesn't exist (never installed or run), say so and don't create it. Don't write if the helper isn't next to the app.
- States shown: set up, not set up, points at another copy (a `gatehouse` entry with a different command), Claude Desktop not found, can't change.
- "Copy config" puts the same JSON snippet on the clipboard.
- Bypass check: scan the other `mcpServers` entries for names, commands, `url`s or args matching `/drive|gdrive|google/i` and list them as warnings, saying which matched. Also show a permanent note that Gatehouse can't see Claude's built-in Google Drive connector and that it should be turned off.

---

## 9. UI

### 9.0 Design reference files

| File | Shows |
|---|---|
| `design/screens/01-profile-editor.png` | Main window, profile editor, 1280px wide |
| `design/screens/02-profile-editor-search.png` | Tree in search mode (results show their folder path) |
| `design/screens/03-profile-editor-narrow.png` | Same screen at 820px: the panels stack |
| `design/screens/04-activity-log.png` | Activity, with a blocked call selected |
| `design/screens/05-connection.png` | Connection |
| `design/screens/06-tray-switcher.png` | Tray popover |
| `design/screens/07-tray-switcher-unrestricted.png` | Tray popover with "Everything I can open" selected. That profile has since been removed (5.2), so ignore this screen. |

Screenshots are at 2x. **Treat them as the visual target, and take exact values from the source.** `design/source/*.dc.html` holds the markup each screenshot was rendered from. It's a design-tool format: plain HTML and inline CSS, plus `{{holes}}`, `<sc-for>`, `<sc-if>` for loops and conditions, and `<x-import component-from-global-scope="CompoundElementDesignSystem_68ff20.Button">` for Compound components (map these to `@vector-im/compound-web`). Every colour, font and radius in it is a Compound token (`var(--cpd-…)`), so copy the token names, not hex values. The script at the bottom of `Main.dc.html` is a working reference for the tri-state tree logic (`effOf`, `descHas`, `normalise`); port it to the Rust policy module and its tests.

Two places where the screenshots show later phases, not v1:
- The **Matrix room** toggle on the Connection screen. Leave it out until the sink exists (M6); v1 shows nothing for it.

Use Compound throughout: Inter, a neutral palette, pill buttons, green for the accent and security states only (never as a generic button fill), 8px radii on inputs and cards, 12px on panels, the 4px spacing scale, and Compound icons. British English and sentence case everywhere. Lay out with flex/grid so the window works down to about 800px wide.

### 9.1 Main window: left sidebar

- App name and mark: the gatehouse glyph with its door open, white on a 32px accent tile (`docs/design/icon/ICON-HANDOFF.md`).
- **Live session card** (subtle green gradient): profile name, end time, time left, a progress bar that fills up as the session runs (green over grey; full when it ends), and "Extend" and "End now" buttons. With no session, show "Nothing live" and a "Start session" button.
- **Profiles list**: name and a one-line summary. The active one has a green dot. A "+" button creates a profile. On first run there are no profiles. Below them, if any are archived, a collapsed "Archived (n)" row lists them ("Archived · version N"); it's open while one of them is on screen. Archived profiles aren't offered by Start session or the switcher.
- Navigation: Profiles, Activity, Connection, Settings.

### 9.2 Profile editor

- Layout: in a wide window the page fits the window. The header (name, summary, Archive / Duplicate / Save changes) and the right-hand column stay in place; only the tree's list scrolls, between its tabs and footer, and the right-hand column scrolls on its own if it's taller than the window.
- Header: a "Live now" indicator when it's the active profile, the profile name (editable in place, with a pencil icon; selected, ready to type over, on a new or duplicated profile), a summary line ("Read-only" or "Read and edit" · "1 drive, 1 folder, 2 files, 1 exclusion" · "Version 4", plus "(unsaved changes)" when the draft differs, then an "Activity" link to Activity for this profile), and "Archive", "Duplicate" and "Save changes" buttons. Archive asks first ("Its session ends now" if it's live) and is disabled with unsaved changes.
- **Archived profile**: the same page, read-only, with "Archived · " in the summary, an info alert ("Claude can't use it, and it can't be changed…"), and "Duplicate" and "Unarchive" buttons. History shows its versions; Restore is disabled.
- **History** card (right-hand column, last): the current version, and "Show versions" for the list, newest first. Each row: "Version N", "Current" on the live one, when it was saved, and what changed from the version before ("Added Roadmap; Edits on"). Opening a row shows that version's name, access, default length and rules, read-only, and "Restore version N", which saves it as the next version. Restore is disabled while the editor has unsaved changes.
- **Drive tree**:
  - Tabs: Shared drives / My Drive / Shared with me. Search box. A Refresh button reloads the tab and every open folder; the tree otherwise keeps what it loaded until the editor closes.
  - Rows load lazily on expand. Each row has an expand chevron, a checkbox, a type icon, the name, a meta line (item count or last edited) and a status label.
  - Checkbox states (the label gives the state; colour alone never does):
    - Included (explicit): solid green box with a white tick.
    - Inherited: light green box with a green tick.
    - Excluded (explicit): red outline with a cross.
    - Excluded with parent: lighter red outline with a cross.
    - Partly (nothing here, but something below is included): green outline with a dash.
    - Off: grey outline.
  - Clicking cycles state: off → include; included (explicit) → remove the rule; inherited → exclude; excluded (explicit) → remove the rule; excluded with parent → include. After each change, remove redundant rules (a rule matching what it would inherit anyway, or an exclude with nothing included above it).
  - Shortcuts: Drive's curved-arrow badge on the corner of the type icon, the meta line "Shortcut to a folder" / "Shortcut to a file", a tooltip on the icon, name and status ("Shortcut to a folder that lives somewhere else. Ticking the folder it's in doesn't include it; tick the shortcut itself, or the place it points to."), and "(shortcut)" after the name for screen readers. A shortcut's tick follows where its target really lives, so in a ticked folder it's usually off: its status then reads "Not included: shortcut".
  - Use `role="checkbox"` and `aria-checked` (`true`, `false`, `mixed`) on real buttons. Hit targets at least 44px.
  - Footer: "Browsing as you. Anything not ticked is refused."
- **Side panel**:
  - Access: a switch "Let Claude edit and create files", and under it "Ask me before each change" (on by default). With edits on and no `drive` grant, an alert with a "Give edit access" button that signs in again asking for it. Fixed text: "Sharing, permissions, moving and deleting are never exposed to Claude, in any profile."
  - Rules list: a + or − chip, the full path, and a remove button for each rule. Note: "Files added later to an included folder are visible straight away. Exclusions win over the folder above them."
  - Default session length: 30 min / 1 hour / 4 hours / Until 18:00.

### 9.3 Activity

- A **Profile** picker: All profiles, the active ones, then "Archived", then "Deleted" (profiles the log names that aren't in `profiles.json`, from before versions were kept). Choosing one shows that profile's latest 500 entries, read from the log files, so they reach back past the latest 500 overall; entries still in memory keep their details. The editor's "Activity" link opens it on that profile.
- Filters: All / Allowed / Changes / Blocked and filtered / Sessions. A chain status pill ("Hash chain intact · N entries", or red on failure). Export button.
- The table scrolls in its own box under a sticky column header; the page header, filters and detail panel stay put. Narrower than side by side, the detail wraps below and the table box is 60% of the window high.
- Table: time (monospace), call (monospace), target and sub-line, and a decision pill. Blocked rows have a red left edge; filtered rows a blue one.
- Detail panel for the selected row: decision, target, time, tool, profile and version ("Research v3", a link that opens that version in the profile's History), **Why** (the matched rule or the deny reason in plain words), **What Claude received** (the exact text returned, monospace), and the entry hash.
- File names for display come from an in-memory cache of allowed items. Denied items show their id only.

### 9.4 Connection

Four cards (the audit log's folder is in Settings, 9.6):
1. **Google account**: signed-in name; "Read Drive: Granted" and "Change Drive: Granted" (with "Gatehouse can change any file you can. Your profiles decide what Claude may change.") or "Not granted. Asked for when you let a profile edit.", each with Google's scope name in small grey text; "Token stored in macOS Keychain", and an info note that Gatehouse alone enforces profiles. Sign out button.
2. **Claude Desktop**: status and last call time, the config file's path and state, the config snippet (folded), and "Copy config" and "Write it to Claude's config…" buttons. The second shows the change (section 8) with "Write it" and "Cancel"; afterwards, where the backup is and that Claude Desktop must be quit and reopened. The file is read again whenever the window gets focus.
3. **Other ways into Drive**: the result of the config scan, plus the permanent critical note about Claude's built-in connector.
4. **Local socket**: its path, and that only processes running as the user can connect.

### 9.5 Tray popover (400px wide, as tall as its content)

- On macOS the popover is a non-activating `NSPanel` (`tauri-nspanel`; `src-tauri/src/tray_panel.rs`) at status-window level that can join every Space, full-screen ones included. Opening it doesn't activate Gatehouse, so it appears over a full-screen app instead of macOS switching Spaces; it still takes the keyboard, and hides when it loses focus. A panel at that level isn't kept out of the menu bar the way a window is, so before showing it Gatehouse moves its top down to the bottom of the menu bar if it's above that: the largest of the screen's top safe-area inset (the notch), the strip above its visible frame, and the status bar's thickness. This needs Tauri's `macos-private-api` (fine outside the Mac App Store).

- Menu bar icon: the gatehouse glyph as a template image (`docs/design/icon/ICON-HANDOFF.md`). **Needs you** (a dot) when a change is waiting, Google needs signing in again, the audit log can't be written or its chain is broken, or Gatehouse isn't listening for Claude; the door behind the dot is open while a session is live and shut otherwise. Without those: **Live** (door open) while a session is live, else **No session** (door shut). It changes only when the state does. Tooltip: "Gatehouse: no session", "Gatehouse: <profile>, <N> min left" (brought up to date when the popover opens), or "Gatehouse: <reason>".
- Door animation (handoff 3.4): the door lifts over 300 ms when a session starts and drops over 200 ms when it ends, one frame every 50 ms, always finishing on the static icon. Anything involving the dot just swaps. Interrupted, it reverses from the nearest frame in the new direction. Nothing plays with Reduce Motion on.
- Header: the mark on a 28px tile, the name, and "Claude connected" when the sidecar is connected.
- Live card: profile, time left, the filling progress bar and "End now". Nothing else: starting, switching and extending sessions happen in the main window, and the tray isn't allowed to.
- With nothing live: "Nothing live", and that a session is started in Gatehouse.
- Links: Open Gatehouse, Activity.
- Changes waiting for an answer (6.3) replace everything else: while one is waiting, the popover shows only "Claude wants to make a change", the oldest waiting change (the action, the file with "Open in Drive", what's taken out and put in) and Allow / Decline, plus how many more are waiting. It takes its full height (640px), never needs scrolling, and long text scrolls inside its own box. The tray window opens by itself for each new one and closes after the last answer. The main window shows them too.

### 9.6 Settings

- **Audit log folder**: the path, what's written there and that a log shipper can collect it, "Change…" (the system folder picker; Gatehouse moves the log, see 7.2), "Use the default" when it isn't, and "Show in Finder". The picker runs in Rust; the UI never passes a path.

---

## 10. Storage

`~/Library/Application Support/Gatehouse/` (directory mode 0700):
- `profiles.json`: `{ "version": 1, "profiles": [ { "id", "version", "name", "allow_edits": false, "default_length": "30m|1h|4h|until_18", "rules": [ { "id", "target_id", "target_kind": "drive|folder|file", "effect": "include|exclude", "display_path", "drive_id", "ancestor_ids": [] } ], "created_at", "updated_at", "archived"? } ] }`. `archived` is written only when true. `ancestor_ids` is where the target sat in the editor's tree when it was ticked (outermost first); the editor uses it for the tri-state display and tidying, and enforcement never does (5.2 always uses a fresh chain). A rule on a shortcut targets the shortcut's target. Mode 0600. If the file can't be read, Gatehouse refuses to write it rather than replace it. A profile's `version` is missing in files from before versions and counts as 1.
- `profile-history.jsonl` (mode 0600): one line per profile version, the whole profile as in `profiles.json`. Only ever appended to. Written after `profiles.json`; a version that couldn't be appended is appended at the next save or start, and version numbers are never reused.
- `settings.json` (mode 0600): `{ "audit_dir" }` when the user chose an audit folder. Nothing else yet.
- `mcp.sock`
- The audit log is in `~/Library/Logs/Gatehouse/` unless chosen otherwise (7.2).
- `account.json` (mode 0600): `{ "email", "name" }` of the signed-in Google account, so the Keychain item (keyed by email) can be found after a restart. Nothing secret.
- Tokens are **only** in the Keychain.

---

## 11. Security requirements checklist

Every item needs a test or a code-review note in the PR that closes it.

- [ ] Default deny. Unresolvable, ambiguous, orphaned or errored lookups are refused.
- [ ] The target item's metadata is fetched fresh on every `read_file` and `get_metadata`.
- [ ] No tool, now or later, for permissions, sharing, move, trash, delete or comments.
- [ ] Edits only in a profile that allows them, only in scope, never on anything shared outside the organisation (fail closed), never as formulas, and by default only after the user allows that exact change.
- [ ] Tokens are only in the Keychain and core memory. The frontend and sidecar never see them.
- [ ] The only network listener is the transient OAuth loopback on 127.0.0.1.
- [ ] Socket directory 0700, socket 0600, peer uid checked.
- [ ] `q` strings are escaped, with tests covering injection attempts.
- [ ] Search queries only places the profile includes; nothing Claude sees depends on how many out-of-scope items exist; page tokens are signed per session (5.5).
- [ ] Size and character caps on all content.
- [ ] No content, search terms or filtered-out names in logs, including `tracing` output.
- [ ] Sessions reset to none on launch. There is no unrestricted profile.
- [ ] Tauri v2 capabilities restricted to the commands the UI needs. Strict CSP. No remote content loaded in the webview.
- [ ] The client secret isn't committed. `.env*` is in `.gitignore`.

---

## 12. Testing

- `policy`: table-driven unit tests covering every checkbox transition in 9.2, nested include/exclude/include, a rule on a drive root, empty rules, and redundant-rule cleanup. Add property tests: with no include rule in the chain, the result is always deny.
- `drive`: a trait with a fake in-memory Drive (a tree with shared drives, My Drive, shortcuts, multiple parents, trashed items and orphans) for integration tests of `resolve`, `list_folder` and `search` filtering.
- MCP: run against the official MCP Inspector (`npx @modelcontextprotocol/inspector`) through the sidecar. Check that the fallback server works with the app closed.
- Audit: append, verify, tamper with one byte, and check that verification fails at the right `seq`.
- Manual: a Claude Desktop session against a Workspace trial tenant with shared drives.

---

## 13. Milestones

Each milestone ends with a working app and a short demo note in `docs/progress.md`.

| # | Scope | Done when |
|---|---|---|
| M0 | Scaffold: Tauri app, tray, sidecar, socket, MCP handshake with `gatehouse_status` only. | Claude Desktop lists the tools. With the app quit, calls return "Gatehouse isn't running". |
| M1 | Google sign-in, Keychain storage, re-auth banner, lazy drive tree in the UI (browse only). | The owner can sign in and browse all three tabs. Restarting the app keeps the sign-in. |
| M2 | Profiles: editor UI, rules, persistence, and the policy engine with full tests. | Every 9.2 transition works and is covered by tests. |
| M3 | Sessions plus the read-only MCP tools, stamping, content wrapping and the tray switcher. | Claude can list, search and read in scope. Out-of-scope reads are denied. Expiry refuses calls. |
| M4 | Audit log, Activity screen and chain verification. | Every M3 call appears with the correct reason. A tampering test fails as expected. |
| M4b | Scoped search (5.5): queries per root, folder tree, signed page tokens, no out-of-scope counts in replies. | The 5.5 tests pass. Done. |
| M5 | Connection screen: config writer with diff and backup, bypass scan. | One-click setup works on a clean Claude Desktop install. Built; not yet tried on a Mac. |
| M6 | Later: PDF text, Matrix audit sink (matrix-rust-sdk, encrypted room, bot not allowed to redact, chain head posted every 100 entries), Developer ID signing and notarisation (sidecar included), Windows and Linux. | Decided with the owner then. |

---

## 14. Open questions (ask the owner before the milestone that needs the answer)

- **Q1 (M3), answered:** Sheets return all tabs, one CSV block each.
- **Q2 (M3), answered:** Yes. An item with no visible parent is decided on the part of its chain Gatehouse can see, so an explicit rule on it (or on a visible folder above it) counts. With no matching rule it's still denied as `orphan`.
- **Q3 (M3), answered:** `max_results` default 10, max 50. `max_chars` default 50,000, max 200,000, with `offset` paging so long documents can be read in full over several calls.
- **Q4 (answered):** Both, per profile, asking first by default; never on anything shared outside the organisation (6.3).
- **Q5 (M6):** Matrix sink: which homeserver and room, and is a dedicated bot account available?
