# Gatehouse: profile-first rework handoff

This reworks the main window around one idea: **a profile is what Claude can reach, and the file tree is only for editing it.** It also adds profile versions and makes starting a session a single, deliberate action.

It builds on `HANDOFF.md`, `ICON-HANDOFF.md`, `DARK-MODE-HANDOFF.md` and `JIRA-HANDOFF.md`. The backend in those files (auth, enforcement, outsider detection, audit) still applies. This file replaces their **window layout, profile model details and risk wording** wherever they disagree.

Screenshots are in `design/rework/screens/`. Source markup is in `design/rework/source/` (same design-tool format as before, see `HANDOFF.md` section 9.0). The live canvas's "Rework: profile first" page is https://claude.ai/code/artifact/31d30910-bc34-4a2a-8e8a-963238f800c4 (owner only).


> **Read this first: the owner's rulings (2026-12-12).** Where this file and these disagree, these win.
>
> - **Renaming** doesn't make a version and doesn't restart a live session. **Archiving and unarchiving still make a version** (section 5.1 says they shouldn't; overruled).
> - **No schema v3.** Keep `profiles.json` plus the append-only `profile-history.jsonl`; they already give everything 5.1 and 5.2 ask for. Only what makes a new version changes.
> - **Default session length and switching go**, as section 7 says.
> - **"Ask me before each change" stays**, as a sub-option under the Edit files switch on the Drive edit screen. The edit screen also needs "Give edit access" when Google granted read only.
> - **Order:** the risk rating and outsider detection (J3 in `JIRA-HANDOFF.md`) come before R1, since the trifecta panel shows them.
> - Q1: version history shows each version's summary of changes and opens any version read-only; no diff. Q2: 5 rules, then "and N more". Q3: only a rating increase counts as widening.
> - Jira's "Customers write here" badge becomes "Outsiders write here".

---

## 1. Settled decisions

| Topic | Decision |
|---|---|
| What a profile page is | A read-only description of the profile. Nothing on it changes access. All changes happen on a service's edit screen. |
| Starting | One place only: the **Start** button in the profile header. No start buttons in the profile list. |
| Switching | **There is no switching.** You end the live session, then start another profile. While a session is live, Start is disabled on every other profile. |
| Versions | Every change to a profile's access or capabilities saves a **new version**. Versions are immutable. |
| Editing a live profile | Allowed. Saving stops version N and starts version N+1 straight away ("Save and restart"). |
| Delete | **There is no delete.** Profiles can only be archived. This is deliberate: audit entries reference profile versions, and deleting a profile would leave log lines pointing at nothing. Do not add a Delete action. |
| Unrestricted profile | **Removed.** There is no "Everything I can open" profile and no `unrestricted` flag. Drop it from the schema and the UI. |
| Default session length | **Removed** for now. Start offers a duration from the split button; 1 hour is the default choice. |
| Trifecta terms | Use the standard terms: **Private data**, **Untrusted content**, **External communication**. These replace "Text written by outsiders" and "A way out" from `JIRA-HANDOFF.md`. The rules for each part are unchanged. |
| Trifecta scope | The rating counts only what Gatehouse grants. The panel must always say so: Claude's other tools in the same chat can add the missing parts. Green is not a guarantee. |

---

## 2. Window layout

### 2.1 Sidebar (all screens)

- **Live card** (only while a session is live): "Live for Claude", time left, profile name, progress bar, then **Add 30 min** and **End session** as an equal-width pair. End session uses the critical style.
- **Profiles list:** name, then services and the rating pill on the line below. The live profile shows a **Live** tag. No start buttons. Clicking a profile opens its page.
- **Archived (n):** a collapsed row at the bottom of the list. Expanding it lists archived profiles (not yet designed: show them like the list above, greyed, opening a read-only page with an Unarchive action).
- **Bottom navigation:** Activity, Connection, Settings.

### 2.2 Profile page (`01`, `02`, `06`)

Top to bottom:

1. **Header.** Profile name and a status tag (**Live** or **Not running**). Subline: `Version N · services · read-only` (or "read and write" if any write capability is on). On the right: the **Start** split button (only on profiles that aren't live) and the overflow menu.
   - No "ends 15:40" in the header. The time lives in the live card only.
   - No "used most days" or "last used" text.
2. **Lethal trifecta panel.** Two rows, about 80px tall (section 3).
3. **Services.** Heading with an **Add a service** button on the right. Below it, one card per service in a grid of columns at least 400px wide (two columns at the default window size). No selection, no detail panel, no tabs.
4. Nothing else. Recent activity is **not** on the profile page; it lives in Activity.

### 2.3 Service card

Each card is self-contained (`01`):

- **Header:** service icon, name, a one-line summary ("3 included · 1 exception", "element.atlassian.net · 3 projects"), and an **Edit access** button that opens that service's edit screen.
- **Trifecta tags:** small pills for the parts this service contributes ("Private data", "Untrusted content", "External communication").
- **Can do:** each capability as a tick (allowed) or dashed cross (not allowed). Drive: Read files, Edit files. Jira: Read issues and comments, Add comments. Then the "Never: …" line. These are display only, not switches.
- **Can reach:**
  - Drive: the rules (include and exception), indented under their parent rule, with a type on the right. Then one line for empty roots, e.g. "Nothing from My Drive or Shared with me".
  - Jira: one row per project (key, name, "Outsiders write here" tag when flagged, issue count), then "Narrowed to" and the JQL in mono.
- **Length:** show at most about 5 rules; beyond that, show "and N more", which opens the edit screen. The card should stay roughly 350 to 450px tall.

### 2.4 Starting while another profile is live (`02`)

- The Start button is disabled (greyed, not-allowed cursor). No banner or explanation strip. A tooltip on hover is fine: "End the live session first".
- The rest of the page is the normal profile page.

### 2.5 Overflow menu

Not yet mocked. Items, in order:

1. **Rename.** Changes the display name only. It does **not** create a version or restart a live session.
2. **Duplicate.** Creates "<name> copy" at version 1, not running, and opens it.
3. **Version history.** Lists versions with date and a summary of what changed. Each can be viewed read-only. **Restore** creates a new version that copies the old one (never rewrites history), and restarts the session if the profile is live.
4. Divider.
5. **Archive.** Disabled while the profile is live, with "End the session first".

---

## 3. Lethal trifecta panel

Matches `01` and `02`.

- **Row 1:** "LETHAL TRIFECTA" label, then the caveat in small secondary text: "Counts only what Gatehouse grants. Claude's other tools in the same chat, such as web search, can add the rest." Then the rating badge on the right: **Green / Amber / Red** with "n of 3".
- **Row 2:** the three parts on one line each: icon, name, then " · " and a short reason.
  - Present: filled circle with a tick, in the rating's colour. Name in semibold.
  - Absent: dashed empty circle with a cross. Name in secondary text.
  - Reasons are short ("Drive and 3 Jira projects", "customers write in SUP", "read-only", "colleagues only"). They truncate with an ellipsis if they don't fit. That's intended: the service cards carry the detail.
- No boxes around the parts and no plus signs between them. There is no headline sentence.
- Panel border uses the rating colour (orange for amber, critical for red, the normal separator for green).
- Levels are unchanged: 0 or 1 parts green, 2 amber, 3 red. **Red blocks Save and Start.**
- Screen readers: each part's name is followed by hidden ": yes" or ": no". The caveat is the panel's `aria-describedby`.

---

## 4. Edit screens

### 4.1 Edit Google Drive access (`03`, `04`, `05`, `07`)

Opened from the Drive card's Edit access button. The file tree is the main event.

- **Back link** to the profile, title "Edit Google Drive access", subline "<Profile>, version N. Nothing changes for Claude until you save."
- **What Claude can do:** Read files (always on, shown as a tick) and an **Edit files** switch. Below: "Edits apply only to files ticked below. Never: share, change permissions, move or delete." This is the only place the Edit files capability can be changed.
- **What Claude can reach:** "Tick what Claude can open. Untick inside a ticked folder to make an exception." Then the browser:
  - Root tabs: Shared drives, My Drive, Shared with me, each with a count of selected items.
  - Search, scoped to the current root.
  - **Show in list: Everything / Selected only.** A view filter only; it never changes the selection. "Selected only" shows selected items and the folders needed to reach them.
  - The tree: tri-state checkboxes, type icons, item counts or edit dates, and a "Claude can see" column (Included, Included with exceptions, Inherited, Excluded, Partly).
  - Rows changed since the last save get a **Changed** tag.
- **Sticky save bar** (shown when anything changed):
  - "N unsaved changes:" followed by chips: `+ Specs` (added), `− Except X` (exception added), struck-through `× Except Pricing drafts` (rule removed), `+ Edit files on`.
  - **Discard** and the primary button: **Save and restart** if the profile is live, **Save** if not.
  - If live, a line below: "Product research is live. Saving makes version 4: version 3 stops and version 4 starts straight away. Whatever Claude already read in an open chat stays there."
- **Add this line** near the tree (it was removed from the profile card and needs a home): "Files added later inside an included folder are visible straight away."

### 4.2 Edit Jira access

Not designed. Follow the Drive pattern: header and back link, **What Claude can do** (Read issues and comments, an **Add comments** switch, and the service desk comment choice when comments are on, per `JIRA-HANDOFF.md`), **What Claude can reach** (the project list with outsider flags and reasons, the narrowing search, the labels-aren't-access-controls note, and "Linked issues elsewhere: key only"), and the same save bar.

---

## 5. Versions

### 5.1 Schema

Changes to the v2 schema in `JIRA-HANDOFF.md`:

```json
{
  "version": 3,
  "profiles": [{
    "id": "…",
    "name": "Product research",
    "archived": false,
    "current": 3,
    "versions": [
      { "n": 1, "saved_at": "…", "services": { … } },
      { "n": 2, "saved_at": "…", "services": { … } },
      { "n": 3, "saved_at": "…", "services": { "drive": { "rules": [ … ], "access": { "edits": false } }, "jira": { … } } }
    ]
  }]
}
```

- `unrestricted` and `default_minutes` are gone.
- `name` and `archived` sit on the profile, not the version. Renaming or archiving never creates a version.
- Versions are append-only. Restore copies an old version's `services` into a new version.
- **Migration from v2:** each profile becomes version 1 with its current services. Any profile with `unrestricted: true` is archived and can't be unarchived (show it in Archived with a note that it can no longer be used). Keep a backup of the v2 file.

### 5.2 Audit

- Every audit entry carries `profile_id` and `profile_version`.
- Session start and end entries also carry the version. "Save and restart" writes an end entry for version N and a start entry for version N+1, with a `reason: "edited"` field.
- Because profiles are never deleted, every `(profile_id, version)` in the log can always be resolved to its exact rules.

### 5.3 Editing a live profile

- Saving ends the live version and starts the new one immediately, with no gap where Claude gets refused.
- **Keep the session's end time.** The new version inherits the old one's end time, so editing can't be used to extend a session past Add 30 min.

---

## 6. Recommended, not yet mocked

These came up in review. Build them unless the owner says otherwise.

1. **Rating preview in the save bar.** The edit screens are where the rating changes, so the save bar should show "Rating: Amber → Red" whenever the change moves it, and disable Save when the result would be red.
2. **Widening a live profile.** If saving would *raise* the rating, replace Save and restart with a disabled button and "End the session to save this". The chat already holds what Claude read under the old version, so adding a trifecta part mid-session combines with it. Narrowing edits can still restart in place.
3. **Menu bar dropdown.** Remove one-click starting from the tray, so the profile page stays the only place to start (with the rating in view). Keep live status, Add 30 min, End session and "Open Gatehouse". This updates `07-tray-switcher.png` from `JIRA-HANDOFF.md`.

---

## 7. Removed (don't rebuild these)

- The "Everything I can open" profile and the unrestricted option.
- Default session length.
- The switch confirmation ("Switch from Product research?") and any switch flow.
- The "Product research is live. End it from the live card…" banner.
- Start buttons in the profile list.
- Recent activity on the profile page.
- "Used most days" and "last used" text.
- The headline sentence in the trifecta panel, the plus signs between parts, and the boxes around them.
- The "Would turn red: …" line.
- The service tab bar and the single selected-service detail panel from `JIRA-HANDOFF.md` section 7.

---

## 8. Milestones

| # | Scope | Done when |
|---|---|---|
| R0 | Schema v3 and migration (section 5.1). Remove unrestricted and default length. | v2 files migrate with a backup. Unrestricted profiles land in Archived. |
| R1 | Profile page: header, trifecta panel, service cards, sidebar list and live card (sections 2 and 3). | Matches `01`, `02` and `06` in light and dark. |
| R2 | Start and end rules: single Start, disabled while another profile is live, no switching. | It's impossible to start a second profile while one is live, from anywhere. |
| R3 | Drive edit screen and save bar, versioned saves, Save and restart (sections 4.1 and 5.3). | Matches `03` to `05` and `07`. A live save writes the end and start audit entries and keeps the end time. |
| R4 | Jira edit screen (section 4.2). | Same pattern as Drive. |
| R5 | Overflow menu: Rename, Duplicate, Version history with Restore, Archive. Archived section. | Restore creates a new version. Archive is disabled while live. No delete anywhere. |
| R6 | Section 6 items (rating preview, widening rule, tray). | Raising the rating while live requires ending the session. |

## 9. Open questions

- **Q1 (R5):** Should Version history show a diff between versions, or just each version's full rules?
- **Q2 (R1):** At what number of rules does a Drive card switch to "and N more"? Proposed: 5.
- **Q3 (R6):** For the widening rule, does adding a *service* that contributes no new trifecta part count as widening? Proposed: no, only a rating increase does.
