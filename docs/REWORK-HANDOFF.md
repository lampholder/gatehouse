# Gatehouse: profile-first rework handoff

This reworks the main window around one idea: **a profile is what Claude can reach, and the file tree is only for editing it.** It also adds profile versions and makes starting a session a single, deliberate action.

It builds on `HANDOFF.md`, `ICON-HANDOFF.md`, `DARK-MODE-HANDOFF.md` and `JIRA-HANDOFF.md`. The backend in those files (auth, enforcement, outsider detection, audit) still applies. This file replaces their **window layout, profile model details and risk wording** wherever they disagree.

Screenshots are in `design/rework/screens/`. Source markup is in `design/rework/source/` (same design-tool format as before, see `HANDOFF.md` section 9.0). The live canvas's "Rework: profile first" page is https://claude.ai/code/artifact/31d30910-bc34-4a2a-8e8a-963238f800c4 (owner only).

**What changed since the last version of this file** (read these sections even if you've built the rest):

- Live card: new activity line, the profile name is a link, the whole card opens the profile (section 2.1.1).
- Menu bar popup: new design, replacing the old dropdown (section 2.6).
- Trifecta panel: the triangle is gone; the rating word sits centred in a fixed column (section 3).
- Edit Jira access: now designed (section 4.2), including a new **Set labels** capability and locked outsider flags.
- Traffic animation for the menu bar icon: explored, **not ready. Don't build it** (section 6).


> **Read this first: the owner's rulings (2026-12-12).** Where this file and these disagree, these win.
>
> - **Renaming** doesn't make a version and doesn't restart a live session. **Archiving and unarchiving still make a version** (section 5.1 says they shouldn't; overruled).
> - **No schema v3.** Keep `profiles.json` plus the append-only `profile-history.jsonl`; they already give everything 5.1 and 5.2 ask for. Only what makes a new version changes.
> - **Default session length and switching go**, as section 7 says.
> - **"Ask me before each change" stays**, as a sub-option under the Edit files switch on the Drive edit screen. The edit screen also needs "Give edit access" when Google granted read only.
> - **Order:** the risk rating and outsider detection (J3 in `JIRA-HANDOFF.md`) come before R1, since the trifecta panel shows them.
> - Q1: version history shows each version's summary of changes and opens any version read-only; no diff. Q2: 5 rules, then "and N more". Q3: only a rating increase counts as widening.
> - Jira's "Customers write here" badge becomes "Outsiders write here".
>
> Added with the second version of this file (2026-12-12, after 0.7.0 shipped):
>
> - **Both Jira write capabilities are built now:** Add comments (J4 in `JIRA-HANDOFF.md`) and Set labels (section 4.2).
> - **Q4: yes.** Set labels counts as External communication in any included project flagged "Outsiders write here".
> - **Q5: the switch stays** on the profile's Jira edit screen, with "Applies to every profile" on the column header.
>
> Builder's notes (not rulings; raise them if they're wrong):
>
> - The menu bar popup keeps showing changes waiting for Allow ("Ask me before each change"), above the card. The design leaves them out, but without them nothing could be allowed.
> - A profile already set to hide linked issues keeps hiding them, shown locked as "Hidden"; everyone else gets the locked "Key only". Dropping "hide" would quietly widen those profiles.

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

### 2.0 Shared top line (all screens)

The sidebar's app title and the main pane's page title share one 40px row, so their centres line up:

- Sidebar and main pane both have **28px top padding**.
- The sidebar's logo and "Gatehouse" row is `min-height: 40px; align-items: center`. The logomark tile is 40px square with a 10px radius and a 26px glyph (the gatehouse mark from `ICON-HANDOFF.md`, not the menu bar template). "Gatehouse" uses the small heading style, with 12px between tile and name.
- The main pane's title row (title plus Live tag on the left, the Start button and overflow menu on the right) is `min-height: 40px; align-items: center`. Buttons in that row are 40px tall.
- On edit screens there is no breadcrumb line above the title. The way back is a 40px round back button at the start of the title row ("‹", labelled "Back to <profile>"). The subline below lines up with the title text, not the button.

Check: on every screen, the centre of the logo and the centre of the page title are at the same height.

### 2.1 Sidebar (all screens)

- **Live card** (only while a session is live). Build it exactly as section 2.1.1 specifies. The menu bar popup uses the same component (section 2.6), so build it once and use it in both places. Previous builds have drifted from the design; treat 2.1.1 as a contract, not a guide.
- **Profiles list:** name, then services and the rating pill on the line below. The live profile shows a **Live** tag. No start buttons. Clicking a profile opens its page.
- **Archived (n):** a collapsed row at the bottom of the list. Expanding it lists archived profiles (not yet designed: show them like the list above, greyed, opening a read-only page with an Unarchive action).
- **Bottom navigation:** Activity, Connection, Settings.

### 2.1.1 Live card: build exactly this

Previous builds of this card have not matched the design (wrapped button labels, a squashed dot, different spacing). This section is the contract. Match it in light and dark, at every sidebar width. Reference: `screens/08-live-card-light.png` and `screens/08-live-card-dark.png` (sidebar at 280, 240 and 200px).

**Structure and values.** Port this markup as is: same elements, same order, same tokens. Don't substitute a component library card, button or progress bar, and don't add anything.

```html
<section aria-label="Live session" style="
    position: relative;
    border-radius: 12px; padding: 12px 14px;
    background: var(--cpd-color-gradient-subtle-linear);
    border: 1px solid var(--cpd-color-border-accent-subtle);
    display: flex; flex-direction: column; gap: 6px">

  <!-- Row 1: status and time -->
  <div style="display: flex; align-items: center; justify-content: space-between; gap: 8px">
    <span style="display: flex; align-items: center; gap: 6px; white-space: nowrap;
                 font: var(--cpd-font-body-sm-semibold); color: var(--cpd-color-text-success-primary)">
      <span style="flex: none; width: 8px; height: 8px; border-radius: 50%;
                   background: var(--cpd-color-bg-accent-rest)"></span>Live</span>
    <span style="white-space: nowrap; font: var(--cpd-font-body-sm-regular);
                 color: var(--cpd-color-text-secondary)">47 min left</span>
  </div>

  <!-- Row 2: profile name. The link's ::after covers the whole card (see CSS below). -->
  <a href="(open this profile)" class="cardlink" style="display: flex; align-items: center; gap: 4px; min-width: 0;
       color: var(--cpd-color-text-primary); text-decoration: none; font: var(--cpd-font-body-md-semibold)">
    <span style="min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis">Product research</span>
    <span class="icon chevron-right" style="flex: none; width: 16px; height: 16px; color: var(--cpd-color-icon-secondary)"></span>
  </a>

  <!-- Row 3: time used -->
  <div style="height: 4px; border-radius: 2px; background: var(--cpd-color-alpha-gray-400)">
    <div style="width: 22%; height: 4px; border-radius: 2px; background: var(--cpd-color-bg-accent-rest)"></div>
  </div>

  <!-- Row 4: activity this session -->
  <div style="display: flex; align-items: center; gap: 6px; white-space: nowrap;
              font: var(--cpd-font-body-xs-regular); color: var(--cpd-color-text-secondary)">
    <span>12 items read</span><span aria-hidden="true">·</span>
    <a href="(Activity, filtered to blocked)" style="position: relative; z-index: 1; text-decoration: none;
       color: var(--cpd-color-text-critical-primary); font: var(--cpd-font-body-xs-semibold)">2 blocked</a>
  </div>

  <!-- Row 5: actions -->
  <div style="position: relative; z-index: 1; display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px">
    <button style="flex: 1 1 96px; min-height: 36px; padding: 0 12px; white-space: nowrap;
                   border: 1px solid var(--cpd-color-border-interactive-secondary); border-radius: 9999px;
                   background: var(--cpd-color-bg-canvas-default); color: var(--cpd-color-text-primary);
                   font: var(--cpd-font-body-sm-semibold)">Add 30 min</button>
    <button style="flex: 1 1 96px; min-height: 36px; padding: 0 12px; white-space: nowrap;
                   border: 1px solid var(--cpd-color-border-critical-subtle); border-radius: 9999px;
                   background: var(--cpd-color-bg-canvas-default); color: var(--cpd-color-text-critical-primary);
                   font: var(--cpd-font-body-sm-semibold)">End session</button>
  </div>
</section>
```

```css
/* The whole card opens the profile; the blocked link and the buttons sit above it. */
.cardlink::after { content: ""; position: absolute; inset: 0; border-radius: 12px; }
```

**Rules that keep it from breaking:**

- The status label is "Live", not "Live for Claude". Both labels in row 1 are `white-space: nowrap`.
- The dot is `flex: none`. Without it, the dot gets squashed into a vertical line.
- The buttons are a wrapping flex row with `flex: 1 1 96px`. Side by side when both fit; each takes the full width, stacked, when they don't. A label never wraps inside a button, and the buttons are never circles.
- Clicking anywhere on the card except the blocked link and the two buttons opens the live profile. The chevron after the name is the visible cue. The name truncates with an ellipsis; it never wraps.
- The progress bar shows the share of the session used so far, not left.
- Time format: "47 min left" under an hour; "1 h 20 min left" from an hour.
- The card has no fixed height and no fixed width. It fills its container.

**Activity line (row 4):**

- "**N items read**": distinct files and issues Claude has read this session (not requests, not tokens, not bytes). A file read five times counts once.
- "**N blocked**": requests Gatehouse refused this session. When N is above zero it's a critical-coloured link that opens Activity filtered to blocked requests for this session. At zero it stays visible in plain secondary text ("0 blocked"), so its absence never looks like a bug.
- Gatehouse never shows token counts: it can't see tokens.
- **Claude not connected** (the session is live but no MCP client is attached): row 4 becomes a critical-coloured line with an error icon, "Claude isn't connected". Everything else stays the same.

**Acceptance check.** Before calling this done, screenshot the card at sidebar widths of 280, 240 and 200px in both themes, and compare them side by side with the two reference images. Any difference in layout, wrapping or spacing is a bug.

### 2.2 Profile page (`01`, `02`, `06`)

Top to bottom:

1. **Header.** Profile name, and a **Live** tag only when the profile is live. There is no "Not running" tag: the Start button says it. Subline: `Version N · services · read-only` (or "read and write" if any write capability is on). On the right: the **Start** split button (only on profiles that aren't live) and the overflow menu.
   - No "ends 15:40" in the header. The time lives in the live card only.
   - No "used most days" or "last used" text.
2. **Lethal trifecta** section title and panel (section 3).
3. **Services.** Heading with an **Add a service** button on the right. Below it, one card per service in a grid of columns at least 400px wide (two columns at the default window size). No selection, no detail panel, no tabs.
4. Nothing else. Recent activity is **not** on the profile page; it lives in Activity.

### 2.3 Service card

Each card is self-contained (`01`). Cards in the same row must line up section by section, whatever their content.

- **Alignment:** the Services grid is `repeat(auto-fill, minmax(400px, 1fr))` with rows stretched, and each card is `display: grid; grid-row: span 4; grid-template-rows: subgrid`. Its four children (header, tags, Can do, Can reach) then sit on shared row tracks, so "Can do" and "Can reach" start at the same height in every card in a row, and cards in a row are the same height. Each child is `align-self: start`. Subgrid is supported in the macOS webview (Safari 16 and later).
- **Header:** service icon, name, a **short** one-line summary, and an **Edit access** button that opens that service's edit screen.
  - Summary content: Drive "3 included · 1 exception"; Jira "3 projects". The Jira site name goes in the Can reach footer, not the summary.
  - Name and summary are single-line with ellipsis (`white-space: nowrap; overflow: hidden; text-overflow: ellipsis`) and the full summary in a `title`. A summary must never wrap beside the button: that changes the header's height and throws the whole card out of line with its neighbour.
- **Trifecta parts:** under the header, all three parts as small chips, so you can see where the profile's rating comes from. A part this service contributes is a filled chip with a tick in the **profile's** rating colour; one it doesn't is a dashed chip with a cross. Always show all three, in the same order as the panel.
- **Can do:** each capability as a tick (allowed) or dashed cross (not allowed). Drive: Read files, Edit files. Jira: Read issues and comments, Add comments. Then the "Never: …" line. These are display only, not switches. If they wrap, the row gap is 6px.
- **Can reach:**
  - Drive: the rules (include and exception), indented under their parent rule, with a type on the right. Then one line for empty roots, e.g. "Nothing from My Drive or Shared with me".
  - Jira: one row per project: the **key in a grey mono pill** (min 48px wide, centred), the name, the "Outsiders write here" tag when flagged, and the issue count on the right. Then "On <site>, narrowed to <JQL in mono>" (omit the narrowing part when there's no narrowing search).
- **Length:** show at most about 5 rules; beyond that, show "and N more", which opens the edit screen.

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

### 2.6 Menu bar popup (`10`)

This replaces the old tray dropdown (`07-tray-switcher.png` in `JIRA-HANDOFF.md`) entirely. Settled; build it as shown.

- The popup is **only the card**: no header, no app name, no "Claude not connected" status line, no "Open Gatehouse" or "Activity" links. Width 300px. Corner radius 14px on the popup window, with the standard macOS menu shadow.
- **While live:** the live card from section 2.1.1, unchanged. Clicking the card opens the main window on the live profile. "N blocked" opens Activity filtered to blocked requests. Add 30 min and End session work in place; End session closes the popup.
- **Claude not connected:** the same card with row 4 replaced, as in 2.1.1.
- **No session:** a quiet card with a plain separator border and no gradient: a hollow grey dot and "No session", then "Claude can't reach anything through Gatehouse.", then "Open Gatehouse to start a profile ›" as the card's link (whole card clickable). There is **no way to start a profile from the popup**: starting happens on the profile page, next to the rating.
- It's the same component as the sidebar card. Don't build a second version.

## 3. Lethal trifecta panel

Matches `01`, `02` and `06`. The **rating is the headline** of the panel; everything else explains it.

- **Section title above the panel,** styled like the Services heading: "Lethal trifecta" in the same weight and size, then on the same line, in secondary text, the caveat: "Counts only what Gatehouse grants. Other tools in the same chat, like web search, can add the rest." Keep the caveat that short so it stays on one line at normal widths; if it must wrap, it wraps under the title, not beside it. The caveat is the panel's `aria-describedby`.
- **Panel:** tinted with the rating colour, border in the rating colour, about 100px tall. Two regions in one row (wrapping only on very narrow windows):
  1. **Rating word:** **Green**, **Amber** or **Red**, in the large heading style and the rating's text colour. It sits **centred in a fixed 140px column** (`flex: 0 0 140px; text-align: center`), so the space either side of it is even and the divider lands in the same place whatever the word. No label, no info icon, no "n of 3" in this region.
  2. **Parts list,** separated by a thin vertical rule: one line per part with a 10px dot (filled in the rating colour, or dashed and empty), the name (semibold if present, secondary if absent) and a short reason in small secondary text. Reasons wrap if they must; never truncate.
- **No triangle.** An earlier draft had a triangle glyph here; it was removed because it unbalanced the panel. Don't add it back.
- No badge, no "n of 3", no headline sentence, no boxes around parts.
- Levels are unchanged: 0 or 1 parts green, 2 amber, 3 red. **Red blocks Save and Start.**
- **Colours,** theme-aware. Add these aliases next to the `--gh-tint-*` ones from `DARK-MODE-HANDOFF.md`:

  | Alias | Light | Dark |
  |---|---|---|
  | `--gh-amber-stroke` | `--cpd-color-orange-700` | `--cpd-color-orange-1100` |
  | `--gh-amber-tint` | orange-300 40% over canvas | orange-1100 8% over canvas |
  | `--gh-amber-border` | `--cpd-color-orange-700` | orange-1100 at 55% |
  | `--gh-amber-chip` | `--cpd-color-orange-300` | orange-1100 18% over canvas |

  Compound's dark orange-300 and orange-700 are dark reds, so using them directly makes amber read as red in dark mode. Use the aliases everywhere amber appears, including the sidebar rating pills. Green uses the success tokens; red uses the critical tokens.

---

## 4. Edit screens

### 4.1 Edit Google Drive access (`03`, `04`, `05`, `07`)

Opened from the Drive card's Edit access button. The file tree is the main event.

- **Title row:** a round back button (to the profile), then "Edit Google Drive access" (see section 2.0). Subline "<Profile>, version N. Nothing changes for Claude until you save."
- **What Claude can do:** a settings list in one bordered box, one capability per row. Each row has the name and a one-line description on the left and its control on the right, so controls line up in one column:
  - **Read files**, "Open and search the files ticked below." Control: a "✓ Always on" label, not a switch.
  - **Edit files**, "Only files ticked below, and never anything shared outside your organisation or with anyone who has the link." Control: switch.
  - **Ask me before each change**, "Gatehouse shows each change in the menu bar and waits for Allow." Control: switch. Shown only when Edit files is on, as a row indented 24px under it. On by default.
  - Under the box: "Never: share, change permissions, move or delete."
  - Don't mix inline switches and ticks on one line, and don't put explanatory paragraphs between controls. This is the only place these capabilities can be changed.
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

### 4.2 Edit Jira access (`09`, `11`)

Opened from the Jira card's Edit access button. Same structure as the Drive screen: title row with a round back button, "<Profile>, version N. Nothing changes for Claude until you save.", then:

**What Claude can do.** A settings list in one bordered box, one capability per row, name and description on the left, control on the right:

- **Read issues and comments**, "In the projects ticked below, narrowed by the search if you set one." Control: "✓ Always on".
- **Add comments**, "Claude can comment on issues it can read. Comments say they came from Claude." Control: switch.
  - When on, an indented row: **In service desks, internal notes only**, "Customers never see Claude's comments. Gatehouse checks each one after posting." Control: "🔒 Always" (not switchable).
- **Set labels** (new), "Claude can add labels to issues it can read." Control: switch.
  - When on, an indented block: **Only these labels**, a chip input of allowed labels (e.g. `claude-reviewed`, `needs-triage`; mono, removable chips, "Add a label" placeholder). Note under it: "Add only: Claude never removes labels. Refused if your narrowing search uses labels, so Claude can't pull issues into its own reach."
- Under the box: "Never: create, move, assign or delete issues, remove labels, or change any other field."

**Set labels enforcement:**

- New tool `jira_add_labels(issue, labels[])`. Every label must be in the profile's allow-list; otherwise refuse the whole call. Use the add operation (`"update": {"labels": [{"add": "x"}]}`), never `set`, so existing labels are never removed or replaced.
- If the profile's narrowing JQL references `labels` anywhere (parse it with `/rest/api/3/jql/parse` and walk the clauses), Set labels is unavailable: the switch is disabled with the reason, and the tool refuses. This stops Claude labelling issues into its own scope.
- Audit each call with issue ID and label names (labels are not content).
- **Rating:** proposed, not yet confirmed by the owner. Setting labels counts as **External communication** in any included project flagged "Outsiders write here", the same rule as comments in non-service-desk projects. Reason: Jira Automation often triggers on labels (emails, Slack posts, syncs to partner Jiras) and Gatehouse can't see automation rules. Build it this way unless told otherwise.

**What Claude can reach.** Heading with an inline subtitle: "Tick the projects Claude can read. Projects are the boundary: labels and components aren't." Then one bordered box:

1. **Top bar:** the site name on the left, a "Filter projects" search on the right.
2. **Narrowing strip** (directly under the top bar, above the table, so it's visible however many projects there are):
   - **Narrow with a search:** a full-width mono input with the JQL. Under it: "Optional. Only narrows: it can never reach outside the ticked projects."
   - **Linked issues elsewhere:** "🔒 Key only. Claude never sees their content." (not configurable).
3. **Project table** with a header row and **fixed columns**, so the right-hand side lines up down the list: `44px 64px minmax(0, 1fr) 104px 80px 168px` for checkbox, key, project, type, issues, outsiders.
   - **Checkbox** (44px hit area). Ticked rows get the success tint background.
   - **Key** in a grey mono pill.
   - **Project:** name (with a "Changed" tag if it differs from the saved version), and under it, in small text, **why** it is or isn't flagged. Red when flagged.
   - **Type:** Software, Business, Service desk.
   - **Issues:** right-aligned, tabular numerals.
   - **Outsiders write here:** one control per row, centred in the column:
     - Service desk: "🔒 Always" in critical text. Tooltip: "Service desks always count: customers write here". Reason: "Service desk: customers raise issues here".
     - **Detected by sampling: also "🔒 Always", locked.** Tooltip: "Detected from recent authors. Locked so it can't be switched off by mistake." Reason: "Detected: 4 of the last 50 issues have customer authors". A detected flag can never be switched off for now. (Later: a "Report wrong detection" route.)
     - Otherwise: a **switch** (not a link). On: reason "Marked by you" in red. Off: "No customer or integration authors in the last 50 issues".
4. **Sticky save bar** as on the Drive screen, with chips for each change: `+ CSI` (project added), `× PROD` (removed), `Outsiders: BIZ` (marked), `+ Add comments on`, `+ Set labels on`. Save and restart if live, with the same note.

**Open:** outsider marks are global (per project, not per profile), as `JIRA-HANDOFF.md` section 2.2 says. A switch on one profile's edit screen therefore changes the rating of every other profile including that project. The owner hasn't decided whether to keep the switch here with an "applies to all profiles" note, or move marking to Connection and show it read-only here. Until then, keep it here and add "Applies to every profile" as a tooltip on the column header.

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
3. **Menu bar traffic animation: don't build yet.** An animation of dashes passing through the doorway while requests flow was explored (canvas board "Menu bar icon: traffic animation"). It isn't legible enough at 18pt yet and the owner has parked it. Ship the static icon and the existing door animation only.

---

## 7. Removed (don't rebuild these)

- The trifecta triangle glyph.
- The old menu bar dropdown: its app header, "Claude not connected" status line, profile list, start buttons, and "Open Gatehouse" / "Activity" links.
- "Narrow it further" as a separate section below the Jira project list.
- "Mark as outsiders" / "Unmark" links in the Jira project list.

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
| R4 | Jira edit screen (section 4.2), including Set labels and locked flags. | Matches `09` and `11`. Set labels refuses labels outside the allow-list and is unavailable when the narrowing JQL uses labels. Detected flags can't be switched off. |
| R4b | Live card activity line and the menu bar popup (sections 2.1.1 and 2.6). | Matches `08` and `10`. One shared component. Items-read counts distinct items. |
| R5 | Overflow menu: Rename, Duplicate, Version history with Restore, Archive. Archived section. | Restore creates a new version. Archive is disabled while live. No delete anywhere. |
| R6 | Section 6 items (rating preview, widening rule, tray). | Raising the rating while live requires ending the session. |

## 9. Open questions

- **Q1 (R5):** Should Version history show a diff between versions, or just each version's full rules?
- **Q2 (R1):** At what number of rules does a Drive card switch to "and N more"? Proposed: 5.
- **Q3 (R6):** For the widening rule, does adding a *service* that contributes no new trifecta part count as widening? Proposed: no, only a rating increase does.
- **Q4 (R4):** Does Set labels count as External communication in outsider projects? Proposed: yes (section 4.2). Owner to confirm.
- **Q5 (R4):** Outsider marks are global. Keep the switch on the profile's Jira screen with an "applies to every profile" note, or move marking to Connection? Owner to decide.
