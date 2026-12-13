# Gatehouse: Activity screen handoff

This replaces the Activity screen's layout. It builds on `REWORK-HANDOFF.md` (sidebar, live card, shared top line, colour aliases) and on the audit log described in `HANDOFF.md` and `JIRA-HANDOFF.md` (hash-chained JSON lines, one per event). The log's storage and hashing don't change, apart from section 7.

Screenshots are in `screens/`. Source markup is in `design-source/ReworkActivity.dc.html`. The live canvas board is "Activity" on the "Rework: profile first" page at https://claude.ai/code/artifact/31d30910-bc34-4a2a-8e8a-963238f800c4 (owner only).

**Problems this fixes in the current build:**

- The "Hash chain intact" badge and Export button jumped onto a new line when you changed the profile filter, because the subtitle text changed length.
- The filter chips spanned both columns, so they read as if they filtered the detail panel too.
- One chip row mixed two kinds of filter (service and result), so you couldn't combine them.
- The Decision column showed "Session", "App" and "Profile", which aren't decisions; the Call column repeated them.
- The subtitle said the log records "what it got back". It doesn't (section 6).

---

## 1. Header (`01`)

Follows section 2.0 of `REWORK-HANDOFF.md`: the title row is 40px high and its centre lines up with the sidebar logo.

- **Title row:** "Activity" on the left. On the right, in a group that never wraps (`flex: none; white-space: nowrap`):
  - **Log status badge** (section 7). Success tint, tick icon, the text "Log intact". No entry count. Tooltip: "Every entry is hash-chained to the one before."
  - **Export** menu button (section 5): "Export" with a chevron.
- **Subtitle, fixed text.** It never changes with filters: "Every call Claude made through Gatehouse, and whether it was allowed. Content is never logged." followed by a **Show log files in Finder** link.

## 2. Layout

- Two columns under the header, **top-aligned**: the **log** (flexible width) and the **detail panel** (320px fixed), 20px apart.
- **All filters live inside the log's box**, as its toolbar. Nothing spans both columns.

## 3. The log (`01`, `03`, `04`)

### 3.1 Toolbar

One wrapping row at the top of the log's box, with a separator under it:

1. **Profile** select: "All profiles", then each profile by name (archived ones at the end, marked "(archived)"). About 190px wide.
2. **Service** select: "All", "Google Drive", "Jira". About 130px wide.
3. **Show** segmented control: **All**, **Allowed**, **Changes**, **Blocked**, **Sessions**. If it doesn't fit on the same line it wraps to a second line, left-aligned.

The three combine (AND). For example: Profile = Product research, Service = Jira, Show = Blocked.

### 3.2 Columns

A header row, then fixed columns: `72px minmax(0, 1fr) 96px`, for **Time**, **Event** and **Result**.

### 3.3 Row types

- **Day header:** "Today", "Yesterday", then "Fri 11 Dec". Subtle background. Hide a day header that has no visible rows under the current filters.
- **Call row** (a tool call from Claude):
  - Time in mono, secondary.
  - Event: a 28px service tile (Drive or Jira icon), a plain-language title ("Read file", "Search files", "Read issue", "Add comment", "Add labels", "Edit file"), and the target under it in secondary text ("PROD-412 Sliding sync rollout plan", "9 results, 3 hidden"). Both single-line with an ellipsis.
  - Result: a pill (section 3.4).
  - About 56px tall. Clickable; the selected row gets the subtle background.
- **Marker row** (not a call): session started, session ended, profile saved, Gatehouse started, Gatehouse quit.
  - Time in mono, then the text in small secondary type between two thin rules: "Session started · Product research v3", "Session ended · Customer Success playbooks v2", "Profile saved · Product research v3", "Gatehouse started", "Gatehouse quit".
  - No result pill. About 40px tall. Clickable, and shown in the detail panel.
  - Because sessions start and end with markers, a session's calls sit visibly between its two lines.

### 3.4 Results

Only call rows have a result. Use exactly these four:

| Result | When | Pill |
|---|---|---|
| **Allowed** | A read went through unchanged. | success subtle |
| **Changed** | A write went through (edit file, add comment, add labels). | info subtle |
| **Filtered** | The call went through, but Gatehouse removed part of the answer (search results outside the profile). | `--gh-amber-chip` with orange-1100 text |
| **Blocked** | Gatehouse refused the call. | critical subtle |

### 3.5 What each Show option includes

- **All:** everything.
- **Allowed:** calls with result Allowed.
- **Changes:** calls with result Changed.
- **Blocked:** calls with result Blocked **or Filtered** (both are Gatehouse stepping in).
- **Sessions:** marker rows only.

With a **profile** chosen, show that profile's calls and its session and save markers. "Gatehouse started" and "Gatehouse quit" appear only under All profiles. With a **service** chosen, marker rows still show (they give the calls context), except under Show = Sessions, where the service filter is ignored.

### 3.6 Footer and limits

A line at the bottom of the box: "Showing the latest 500 entries. Export for the full log." The limit applies after filtering (the latest 500 matching entries).

## 4. Detail panel (`01`, `03`, `04`)

Shows the selected row. On open, select the newest row.

- The result pill (or a neutral "Session" pill for markers).
- The title, in the small heading style.
- A two-column fact list:
  - **When:** "Today 14:27:30" (date words as in the day headers).
  - **Tool** (calls only): the tool name in plain text, such as `jira_get_issue`.
  - Then what's specific to the entry: Project or Issue for Jira, Rule for Drive ("Included file in Product › Specs"), Results ("6 returned, 3 outside the profile removed"), Comment ("418 characters, attributed to Claude"), Profile and Length for session markers, Change for profile saves ("+ Specs folder"), Ended by ("You, in Gatehouse", "Time ran out").
- **Why** box, only when there's something to explain (Blocked and Filtered always; others when useful). Critical tint for Blocked, subtle neutral otherwise. One or two plain sentences, such as "SEC is not one of the projects in Product research v3. Claude was told the issue is out of scope."
- Footer: "Entry 150 · `33f0…9c1a` · chained to the entry before" (shortened hash in mono).
- The profile name in a session marker or call may link to that profile's page.

## 5. Export (`02`)

Export is a menu, so it's never ambiguous what you'll get:

- **This view:** "What's shown now (All profiles · Blocked), 12 entries, as CSV. A report: it can't be checked against the hash chain on its own."
  - The description names the current profile and Show choice, and the count.
  - Exports exactly the rows matching the current filters (all of them, not just the 500 on screen).
  - CSV columns: `time` (ISO 8601 with offset), `profile`, `profile_version`, `service`, `event`, `target`, `result`, `reason`, `entry`, `hash`.
  - File name: `gatehouse-activity-<profile or all>-<YYYY-MM-DD>.csv`.
- **Full log:** "Every entry, as JSON lines. Anyone can check the hash chain on it."
  - Exports the complete log files exactly as stored, concatenated in order.
  - File name: `gatehouse-log-<YYYY-MM-DD>.jsonl`.
- **Why two:** each entry's hash depends on the entry before it, so a filtered subset can't be verified on its own. Don't present a filtered export as verifiable.
- Later, not now: a verifiable per-profile export (each line carries its own and its predecessor's hash, checkable against the full log).

## 6. What the log records (no content)

The subtitle states this, so the log must live up to it.

- **Recorded:** time, profile ID and version, service, tool, target IDs and titles (file ID and name, issue key and summary, project key), result, reason, counts and sizes (results returned and removed, comment length in characters), session and app events.
- **Never recorded:** file contents, issue descriptions, comment text, label values beyond the allow-listed names, search terms, JQL entered by Claude, anything Claude sent or received in a response body.
- Titles are recorded on purpose: a log that can't name what was touched is useless. Note it in the README for whoever ships logs to a SIEM: titles can be sensitive on their own.

## 7. "Log intact" must stay true

- Verify the whole chain when the screen opens, then **verify each new entry as it arrives** (check its previous-hash against the last verified entry). Never leave a green badge standing over entries that haven't been checked.
- **Checking** (on open, for large logs): neutral badge, "Checking log…".
- **Intact:** success badge, "Log intact".
- **Broken:** critical badge, "Log broken at entry 1,204". Clicking it selects that entry; its detail panel says what didn't match. Export stays available.
- Don't show the entry count in the badge. It changes as you watch and makes the badge's width jump.

## 8. Removed (don't rebuild these)

- The **Call** column, and the **Decision** column showing Session, App or Profile.
- The filter chip row spanning both columns, and the combined All/Drive/Jira/Allowed/Changes/Blocked and filtered/Sessions chips.
- "Hash chain intact · 152 entries". Now "Log intact" with no count.
- Subtitle text that changes with the profile filter ("…for this profile").
- "…and what it got back".
- A single unlabelled Export button.

## 9. Acceptance

1. Switching Profile, Service and Show never moves the header: the badge and Export stay on the title row at every window width from 1100px up.
2. The detail panel's top edge lines up with the log box's top edge.
3. Profile = Product research, Service = Jira, Show = Blocked shows only that profile's blocked or filtered Jira calls, plus nothing else except day headers.
4. Show = Sessions lists only markers, whatever the Service filter says.
5. Session markers bracket their calls in time order.
6. Export → This view produces a CSV of exactly the filtered rows, with the profile name in the file name. Export → Full log produces the stored JSON lines, and an external check of the hash chain passes on it.
7. Tamper with one line of the log file while the screen is open: within one new entry (or on reopening), the badge turns to "Log broken at entry N".
8. Matches `01` to `05` in light and dark.
9. No log line contains file content, issue text, comment text or search terms. Grep the log files for a known phrase from a file Claude read: no hits.
