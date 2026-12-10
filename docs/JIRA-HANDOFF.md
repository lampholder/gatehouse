# Gatehouse: Jira and multi-service handoff

> **Read this first: decisions made after this handoff was written (2026-12-10).**
> The design was drawn on top of the first, Google-only cut, so where it
> disagrees with what's been built since, what's built wins:
>
> - **Everything since the first handoff stands**: profile versions and
>   history, archiving, `ask_before_edits`, the Drive edit tools, Activity by
>   profile. The schema in 2.2 is adjusted to fit them (see `progress.md`).
> - **No unrestricted profile.** Ignore `"unrestricted"` in 2.2 and the
>   "Everything I can open" profile in the screenshots.
> - **Jira comments are allowed.** The "never comments" rule is about Google
>   Drive comments.
> - **Service desk comments** go through the service desk API,
>   `POST /rest/servicedeskapi/request/{key}/comment` with `public: false`,
>   then are read back as in 4.4. A comment that turned out public may
>   already have emailed the customer, so deleting it isn't enough on its
>   own. The endpoint takes OAuth 2.0 tokens: scope `write:servicedesk-request`,
>   which joins `write:jira-work` when comments are first turned on. It's
>   "not exempt from app access rules", so an organisation's data security
>   policy can block it; treat that as a refusal, never a reason to fall back
>   to the plain Jira comment endpoint. **No replies to customers at all**
>   (Q4): drop that option.
> - **Existing profiles may turn red** under the combined rating. Ship it and
>   see how it feels.
> - **Integration (`app`) authors count as outsiders**, as written.
> - **Q2:** custom fields are needed, all of them. **Q3:** one site. **Q5:**
>   explicitly included items only. **Q1** is still open.
> - **Sign-in (section 3), checked against Atlassian's OAuth 2.0 (3LO) page:**
>   - No PKCE: the page describes only the client-secret code flow. So
>     `state` is the defence against another local program taking the fixed
>     callback port: random, single use, checked exactly. Atlassian calls it
>     "required for security".
>   - The `redirect_uri` must match the callback URL set in the developer
>     console; the page doesn't mention localhost.
>   - Refresh tokens rotate, and each new one invalidates the last. Reusing
>     an old one more than 10 minutes later counts as a breach. So refresh
>     one at a time (never two refreshes at once), and save the new token
>     before using the access token. They expire after 90 days unused.
>   - Apps are private by default: only their owner can authorise them.

This adds **Jira** as a second service, and restructures Gatehouse so more services can be added later without another rewrite. It builds on `HANDOFF.md`, `ICON-HANDOFF.md` and `DARK-MODE-HANDOFF.md`; everything in those still applies unless this file says otherwise.

Do it in two parts: **first the refactor** (section 2, with no visible change beyond a one-tab service bar), **then Jira** (sections 3 to 7). Ship the refactor on its own and check nothing regressed before starting Jira.

Screenshots are in `design/jira/screens/`. Source markup for the new screens is in `design/jira/source/` (the same design-tool format as before; see `HANDOFF.md` section 9.0). The live canvas's "Drive and Jira" page is https://claude.ai/code/artifact/31d30910-bc34-4a2a-8e8a-963238f800c4 (owner only).

---

## 1. Settled decisions

| Topic | Decision |
|---|---|
| Profiles | A profile is a **task**, not a service. One profile can include Drive folders and Jira projects. One session, one clock, one audit log, one reply stamp, whatever the services. |
| Identity | Jira acts **as the user** (OAuth 2.0 3LO), like Drive. No service accounts. |
| Boundary | **Projects** are the boundary in Jira. Labels and components are never access controls: anyone who can edit an issue can change them. They may only narrow, through the optional narrowing search. |
| Default | Deny. An issue whose project can't be fetched fresh, or isn't in the profile, is refused. |
| Access | Jira is read-only by default. The only write in this phase is **comments**, off by default and switched on per profile. Never exposed: creating, editing, transitioning, assigning, deleting or moving issues, worklogs, attachments, watchers, and project settings. |
| Combined risk | Every profile gets a green/amber/red rating from three legs (private data, text written by outsiders, a way out), counted across all services. **Red profiles can't be saved or started.** |
| Outsider detection | Each Jira project is flagged "Outsiders write here" or "Colleagues only", with the reason shown: detected from project type, sampled from recent authors, or set by the user. |

## 2. Refactor: services

### 2.1 The service interface

The core keeps everything that isn't specific to one service: profiles, sessions, stamping, audit, risk rating, the MCP server, the tray and the window. Each service plugs in through one Rust trait. Something like:

```rust
trait Service: Send + Sync {
    fn id(&self) -> &'static str;                 // "drive", "jira"
    fn display_name(&self) -> &'static str;
    fn auth(&self) -> &dyn ServiceAuth;           // sign in/out, Keychain entry io.element.gatehouse.<id>
    fn tools(&self) -> Vec<ToolDef>;              // static, names prefixed "<id>_"
    async fn call(&self, tool: &str, args: Value,
                  scope: &ServiceScope, access: &ServiceAccess,
                  ctx: &CallCtx) -> Result<ToolOutput, Denial>;
    async fn risk(&self, scope: &ServiceScope, access: &ServiceAccess) -> RiskContribution;
    fn validate(&self, scope: &ServiceScope) -> Vec<Problem>;
}

struct RiskContribution {
    private_data: Vec<Reason>,   // e.g. "Drive folders and files"
    outsiders: Vec<Reason>,      // e.g. "SUP (service desk)"
    way_out: Vec<Reason>,        // e.g. "Replies in SUP are emailed to customers"
}
```

- **Service registry:** the core holds a list of services. The profile editor's tab bar, the Connection screen's service list and the MCP tool list are all built from it. There's no plugin loading at runtime: services are compiled in. The "Add a service" buttons in the UI show a short "More services are planned" message for now.
- **Front end:** each service registers its own scope-editor component under its `id`. The profile editor renders one tab per service in the registry, with a count from the service ("5 rules", "3 projects").
- **Tools:** rename the Drive tools with a prefix: `drive_list_roots`, `drive_list_folder`, `drive_search`, `drive_get_metadata`, `drive_read_file`. `gatehouse_status` stays unprefixed and now lists every service in the active profile. The tool list stays static (section 6.1 of `HANDOFF.md`). A service that isn't signed in returns "Jira isn't connected in Gatehouse" from its tools.

### 2.2 Profile schema v2

```json
{
  "version": 2,
  "profiles": [{
    "id": "…", "name": "Product research", "unrestricted": false, "default_minutes": 60,
    "services": {
      "drive": { "rules": [ … ], "access": { "edits": false } },
      "jira":  { "site": { "cloud_id": "…", "url": "element.atlassian.net" },
                 "projects": [ { "id": "10001", "key": "PROD" }, … ],
                 "narrow_jql": "status != Done AND component in (\"Matrix 2.0\", Calls)",
                 "linked": "key_only",
                 "access": { "comments": false, "service_desk_comments": "internal" } }
    }
  }]
}
```

- **Migration:** on first launch, move each v1 profile's `rules` and `allow_edits` into `services.drive`. Keep a backup of the v1 file.
- **Store Jira projects by ID.** Project keys can be renamed; IDs can't. Keep the key only for display, and refresh it when the project list loads.
- **"Outsiders write here" marks are global**, not per profile. Whether outsiders write in a project is a fact about the project, not the task. Store them in app settings, keyed by site and project ID.

## 3. Jira sign-in

- **Atlassian OAuth 2.0 (3LO) app**, created by the owner in the Atlassian developer console. A new app is private by default, which means only the developer's own account can authorise it. That's fine for the proof of concept.
- **Scopes:** `read:jira-work`, `read:jira-user` (for author account types), `offline_access` (refresh tokens). Add `write:jira-work` only when the user first turns on comments in any profile; Atlassian has no incremental consent, so re-run sign-in with the extra scope.
- **Flow:** the same system-browser pattern as Google (section 4.1 of `HANDOFF.md`), with two differences:
  - Atlassian requires the redirect URI to **match the registered callback URL exactly**. A random loopback port won't work, so register one fixed URL such as `http://localhost:51735/callback` and bind that port for the sign-in only. Fail clearly if the port is taken.
  - The token exchange needs the client secret. As with Google it ships in the binary; keep it out of git.
- **Rotating refresh tokens:** every refresh returns a new refresh token, and the old one stops working. Save the new one to the Keychain **before** using the access token, or a crash in between signs the user out. Tokens expire after 90 days without use; handle that like Google's `invalid_grant`.
- **Site:** after sign-in, call the accessible-resources endpoint to get the user's sites and their `cloudId`. If there's more than one, ask the user to choose; v1 supports one site. All calls go to `https://api.atlassian.com/ex/jira/{cloudId}/rest/api/3/…`.

## 4. Jira enforcement

### 4.1 Single issues

- **Always fetch the issue fresh** with a minimal `fields` list including `project`. Allow it only if `project.id` is in the profile. Issues can be moved between projects, so never trust a cached project.
- A fetch that fails, or returns no project, is denied (`lookup_failed`).

### 4.2 Search

- Use **`POST /rest/api/3/search/jql`**. The old `/rest/api/3/search` endpoint has been removed. Paginate with `nextPageToken`, and always pass an explicit `fields` list (the default is ID only).
- **Combining Claude's query with the profile:**
  1. Parse Claude's JQL with `POST /rest/api/3/jql/parse`. Reject it if it doesn't parse.
  2. Split off any `ORDER BY` clause from the parsed structure; keep it for the end.
  3. Send `project in (<profile project ids>) AND (<narrow_jql>) AND (<claude where-clause>) ORDER BY <claude order>`. Leave out the narrowing part if the profile has none.
  4. **Re-check every result's `project.id`** before returning it, whatever Jira says.
- **Tests:** Claude JQL containing `OR project = SEC`, unbalanced parentheses, a stray `ORDER BY`, quotes and backslashes in text searches, an empty query, and a query that's only `ORDER BY` (Jira rejects unbounded queries; return a clear error).

### 4.3 What a result contains

- **Fields allow-list:** key, summary, description, status, issue type, priority, assignee and reporter display names, labels, components, created and updated, parent, sub-tasks, issue links, and comments (paged). No custom fields in v1 (open question Q2). No attachment content: names and sizes only.
- **Descriptions and comments** come back in Atlassian Document Format. Convert them to plain Markdown-ish text.
- **Mark who wrote what.** In the returned text, label each comment's author with their account type: `[colleague]` for `atlassian`, `[customer]` for `customer`, `[integration]` for `app`. Claude should know which text came from outside.
- **Wrap content** the same way as Drive, with the untrusted-content markers from `HANDOFF.md` section 6.2.
- **Linked issues, parent issues, epics and sub-tasks in projects outside the profile:**
  - `key_only` (default): keep the key, and strip the summary, status and every other field.
  - `hide`: remove the link entirely.
  - Text inside descriptions and comments that mentions other issues is left as it is. Gatehouse can't redact free text, and the key alone reveals little.

### 4.4 Comments (`jira_add_comment`)

- Allowed only if the profile has comments on and the issue passes 4.1.
- **Service desk projects with internal-notes-only** (the default): post with the comment property `sd.public.comment` set to `{"internal": true}`. Then **read the comment back and confirm it's internal**. If the property is missing or false, delete the comment immediately, log `comment_not_internal`, and return an error. Never fall back to a public reply.
- **Service desk with replies allowed:** post as a public reply. The risk rating treats this as a way out.
- **Other projects:** post a normal comment.
- **Attribution:** end every comment with a line such as "Posted by Claude through Gatehouse for Tom". Colleagues can't otherwise tell Claude's comments from the user's (open question Q1 covers whether this stays on).
- Never edit or delete existing comments, apart from the safety delete above.
- Log the comment's length and the issue, never its text.

### 4.5 Jira MCP tools

| Tool | Input | Output |
|---|---|---|
| `jira_list_projects` | none | Projects in the profile: key, name, type, outsider flag. |
| `jira_search` | `jql`, `max_results?` (default 10, max 25), `next_page_token?` | Matching issues: key, summary, status, project. |
| `jira_get_issue` | `key` | Issue per 4.3, first page of comments. |
| `jira_get_comments` | `key`, `page_token?` | Further comments. |
| `jira_add_comment` | `key`, `body` | Result of 4.4, or a refusal if comments are off. |

## 5. Outsider detection

Each Jira project gets an outsider flag. Show the flag and its reason in the project row.

1. **Detected:** `projectTypeKey == "service_desk"` → "Outsiders write here", reason "Detected: Jira Service Management project". **The user can't remove this flag.**
2. **Sampled:** when a project is first added to any profile, and then once a day for included projects, look at the reporters and creators of the 50 most recently updated issues, plus the comment authors on the 20 most recent. If any have account type `customer` or `app` → "Outsiders write here", reason e.g. "Integrations wrote 9 of the last 50 issues". The user can't remove this flag either; it clears itself if a later sample is clean. Otherwise → "Colleagues only", reason "No customer or integration authors in the last 50 issues", plus when it was sampled.
   - Honest limitation: guests and partners with ordinary Atlassian accounts look like colleagues to this check. That's what the manual mark is for.
3. **Set by you:** the user can mark any "Colleagues only" project as outsiders (and undo it). Global per project (section 2.2).

If a re-sample newly flags a project, re-rate every profile that includes it (section 6). If that makes a profile red, end its session if it's live, and notify the user.

## 6. Combined risk

Computed by the core from every service's `RiskContribution`.

| Leg | Drive contributes | Jira contributes |
|---|---|---|
| **Private data** | Any include rule | Any included project |
| **Text written by outsiders** | Explicitly included items owned outside the user's domain (from the file's owners) | Any included project flagged "Outsiders write here" |
| **A way out** | Edits on | Comments on **and** either (a) replies allowed in an included service desk, or (b) an included project that isn't a service desk is flagged "Outsiders write here", because there's no internal-only comment there and a sync could carry the comment out |

Internal notes in a service desk do **not** count as a way out: they're seen only by agents.

- **0 or 1 legs:** green. **2:** amber. **3:** red.
- **Red:** Save is disabled and the card says which three things combine. A profile that turns red after saving (because detection changed) can't be started from the tray or the window, and a live session on it is ended.
- Show each leg as Yes or No with its reasons, as in the screenshots. Show the level as a pill in the tray's profile list.

## 7. UI changes

Match the screenshots. Every colour is a Compound token or a `--gh-tint-*` alias, so dark mode works as specified in `DARK-MODE-HANDOFF.md`; `08-profile-jira-dark.png` is the check.

- **Profile editor** (`01`–`04`): service tab bar with counts and an "Add a service" button; the Jira editor (project list with flags and reasons, narrowing search, a note that labels aren't access controls, linked-issue choice); the risk card; access settings per service (Drive edits, Jira comments, with the service desk comment choice shown only when comments are on). The Drive rules card appears only on the Drive tab.
- **Header summary:** "Read-only · Drive: … · Jira: PROD, ESS, SUP". It reads "Read and write" if any service has a write switched on.
- **Activity** (`05`): service icon on each row, Drive and Jira filters, and the detail panel's log heading per service ("Google audit log", "Atlassian"). Add `service` to every audit entry; Jira entries carry project and issue IDs. No JQL text or comment text in the log, only their lengths.
- **Connection** (`06`): a services list with sign-in status and permission for each, an "Add a service" row, and the built-in Atlassian connector warning. That warning must mention the organisation-wide fix: an Atlassian admin removing Claude from the Rovo MCP server's allowed domains.
- **Tray** (`07`): each profile shows its services and its risk level.
- **Sidebar profile list:** each profile's summary names its services.

## 8. Milestones

| # | Scope | Done when |
|---|---|---|
| J0 | Refactor (section 2), Drive only. Schema migration, tool renames, one-tab service bar. | Every existing Drive test passes. A v1 profile file migrates, with a backup. |
| J1 | Jira sign-in, site choice, project browser in the profile editor (no enforcement yet). | The owner can sign in and see their projects with type and issue counts. |
| J2 | Jira scope, enforcement and read tools (sections 4.1–4.3, 4.5 minus comments). | Claude can search and read in scope. Every JQL test in 4.2 passes. Linked-issue handling works both ways. |
| J3 | Outsider detection and the combined risk rating (sections 5–6). | All three flag sources show with their reasons. Red profiles can't be saved or started. Re-rating works. |
| J4 | Comments (section 4.4). | The internal-note check passes on a test service desk, including the forced-failure path (comment deleted, error returned). |
| J5 | Activity, Connection and tray changes (section 7). | Matches the screenshots in light and dark. |

## 9. Open questions

- **Q1 (J4):** Keep the attribution line on Claude's comments always, or let the user turn it off?
- **Q2 (J2):** Include custom fields? Proposed: no in v1; later, an allow-list chosen per site.
- **Q3 (J1):** Support more than one Atlassian site at once?
- **Q4 (J4):** Keep the "replies to customers" option at all? It's the one setting that turns a service desk profile red. Removing it is simpler and safer.
- **Q5 (J3):** For Drive's outsider leg, is "explicitly included items owned outside the domain" enough, or should folders be sampled too?
