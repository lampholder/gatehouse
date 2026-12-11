// Words about profiles, shared by the sidebar and the editor.
import type { Profile, Rule, SessionLength } from "./api";

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/** "1 drive, 1 folder, 2 files" (+ ", 1 exclusion" if asked). */
function counts(rules: Rule[], withExclusions: boolean): string[] {
  const c = { drive: 0, folder: 0, file: 0, out: 0 };
  for (const r of rules) {
    if (r.effect === "include") c[r.target_kind]++;
    else c.out++;
  }
  const bits: string[] = [];
  if (c.drive) bits.push(plural(c.drive, "drive"));
  if (c.folder) bits.push(plural(c.folder, "folder"));
  if (c.file) bits.push(plural(c.file, "file"));
  if (withExclusions && c.out) bits.push(plural(c.out, "exclusion"));
  return bits;
}

/** "read-only" or "read and edit". */
export const access = (edits: boolean): string => (edits ? "read and edit" : "read-only");

/** The editor's summary line (spec 9.2). */
export function summaryLine(rules: Rule[], edits: boolean, jiraProjects = 0): string {
  const bits = counts(rules, true);
  if (jiraProjects) bits.push(plural(jiraProjects, "Jira project"));
  const a = access(edits);
  return `${a[0].toUpperCase()}${a.slice(1)} · ${bits.length ? bits.join(", ") : "Nothing selected"}`;
}

/** The sidebar's one-liner (spec 9.1). */
export function sidebarLine(p: Profile): string {
  const drive = p.services.drive;
  const bits = counts(drive.rules, false);
  const jira = p.services.jira?.projects.length ?? 0;
  if (jira) bits.push(plural(jira, "Jira project"));
  return `${bits.length ? bits.join(", ") : "Nothing selected"} · ${access(drive.access.edits)}`;
}

export const LENGTHS: { value: SessionLength; label: string }[] = [
  { value: "30m", label: "30 min" },
  { value: "1h", label: "1 hour" },
  { value: "4h", label: "4 hours" },
  { value: "until_18", label: "Until 18:00" },
];

/** The last part of a rule's path: "Product › Roadmap" → "Roadmap". */
const leaf = (r: Rule): string => r.display_path.split("›").pop()?.trim() || r.display_path;

/** What changed from `before` to `after`, for the history list. */
export function changesFrom(before: Profile | undefined, after: Profile): string {
  if (!before) return "Created";
  const out: string[] = [];
  if (!!before.archived !== !!after.archived) out.push(after.archived ? "Archived" : "Unarchived");
  if (before.name !== after.name) out.push(`Renamed to "${after.name}"`);
  const key = (r: Rule) => `${r.effect}:${r.target_id}`;
  const [b, a] = [before.services.drive, after.services.drive];
  const had = new Set(b.rules.map(key));
  const has = new Set(a.rules.map(key));
  const added = a.rules.filter((r) => !had.has(key(r)));
  const removed = b.rules.filter((r) => !has.has(key(r)));
  const words = (rs: Rule[], include: string, exclude: string) => {
    const ins = rs.filter((r) => r.effect === "include").map(leaf);
    const outs = rs.filter((r) => r.effect === "exclude").map(leaf);
    const list = (names: string[]) => (names.length > 3 ? plural(names.length, "item") : names.join(", "));
    if (ins.length) out.push(`${include} ${list(ins)}`);
    if (outs.length) out.push(`${exclude} ${list(outs)}`);
  };
  words(added, "Added", "Excluded");
  words(removed, "Removed", "Stopped excluding");
  const jiraKeys = (p: Profile) => new Map((p.services.jira?.projects ?? []).map((x) => [x.id, x.key]));
  const [jb, ja] = [jiraKeys(before), jiraKeys(after)];
  const jList = (keys: string[]) => (keys.length > 3 ? plural(keys.length, "Jira project") : keys.join(", "));
  const jAdded = [...ja].filter(([id]) => !jb.has(id)).map(([, k]) => k);
  const jRemoved = [...jb].filter(([id]) => !ja.has(id)).map(([, k]) => k);
  if (jAdded.length) out.push(`Added ${jList(jAdded)}`);
  if (jRemoved.length) out.push(`Removed ${jList(jRemoved)}`);
  if ((before.services.jira?.narrow_jql ?? "") !== (after.services.jira?.narrow_jql ?? ""))
    out.push(after.services.jira?.narrow_jql ? "Changed the Jira narrowing search" : "Removed the Jira narrowing search");
  if (before.services.jira && after.services.jira && before.services.jira.linked !== after.services.jira.linked)
    out.push(after.services.jira.linked === "hide" ? "Hides linked issues elsewhere" : "Shows keys of linked issues elsewhere");
  if (b.access.edits !== a.access.edits) out.push(a.access.edits ? "Edits on" : "Edits off");
  else if (a.access.edits && b.access.ask_before_edits !== a.access.ask_before_edits)
    out.push(a.access.ask_before_edits ? "Asks before each edit" : "Edits go ahead without asking");
  if (before.default_length !== after.default_length) {
    const label = LENGTHS.find((l) => l.value === after.default_length)?.label ?? after.default_length;
    out.push(`Default length ${label}`);
  }
  return out.length ? out.join("; ") : "No visible change";
}
