// Words about profiles, shared by the sidebar, profile page and edit screens.
import type { Profile, Rule, SessionLength } from "./api";

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

/** "read-only" or "read and edit". */
export const access = (edits: boolean): string => (edits ? "read and edit" : "read-only");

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
  // Per-project writes (Jira write handoff 1.1): "Comment on CSI", "No create in PROD".
  const ticks = (p: Profile) => new Map((p.services.jira?.projects ?? []).map((x) => [x.id, x]));
  const [tb, ta] = [ticks(before), ticks(after)];
  for (const [id, x] of ta) {
    const y = tb.get(id);
    if (!y) continue;
    for (const [k, on, off] of [
      ["comment", "Comment in", "No comments in"],
      ["labels", "Labels in", "No labels in"],
      ["create", "Create in", "No new issues in"],
    ] as const)
      if (!!x[k] !== !!y[k]) out.push(`${x[k] ? on : off} ${x.key}`);
  }
  for (const [id, x] of ta)
    if (!tb.has(id)) {
      const w = [x.comment && "comment", x.labels && "labels", x.create && "create"].filter(Boolean);
      if (w.length) out.push(`${x.key}: ${w.join(", ")}`);
    }
  const [jab, jaa] = [before.services.jira?.access, after.services.jira?.access];
  if (jab && jaa) {
    if ((jab.labels ?? []).join() !== (jaa.labels ?? []).join())
      out.push(`Labels allowed: ${(jaa.labels ?? []).join(", ") || "none"}`);
    if (jab.create.types.join() !== jaa.create.types.join()) out.push(`Issue types: ${jaa.create.types.join(", ")}`);
    if (jab.create.max_per_session !== jaa.create.max_per_session)
      out.push(`At most ${jaa.create.max_per_session} new issues per session`);
    if (jab.ask !== jaa.ask) out.push(jaa.ask ? "Asks before Jira writes" : "Jira writes go ahead without asking");
    const opts = Object.keys(jaa.with_approval) as (keyof typeof jaa.with_approval)[];
    const changed = opts.filter((k) => jab.with_approval?.[k] !== jaa.with_approval[k]);
    if (changed.length) out.push("Changed what Claude may do with approval");
  }
  if (b.access.edits !== a.access.edits) out.push(a.access.edits ? "Edits on" : "Edits off");
  else if (a.access.edits && b.access.ask_before_edits !== a.access.ask_before_edits)
    out.push(a.access.ask_before_edits ? "Asks before each edit" : "Edits go ahead without asking");
  if (before.default_length !== after.default_length) {
    const label = LENGTHS.find((l) => l.value === after.default_length)?.label ?? after.default_length;
    out.push(`Default length ${label}`);
  }
  return out.length ? out.join("; ") : "No visible change";
}

// -- Rework (profile page and edit screens) ----------------------------------

export type Root = "shared_drives" | "my_drive" | "shared_with_me";

/** Which top-level place a rule is under. */
export function rootOf(r: Rule): Root {
  if (r.drive_id) return "shared_drives";
  if (r.display_path.startsWith("My Drive")) return "my_drive";
  return "shared_with_me";
}

export const ROOT_LABEL: Record<Root, string> = {
  shared_drives: "Shared drives",
  my_drive: "My Drive",
  shared_with_me: "Shared with me",
};

/** Drive is in the profile when it includes something. */
export const hasDrive = (s: Profile["services"]): boolean => s.drive.rules.some((r) => r.effect === "include");
export const hasJira = (s: Profile["services"]): boolean => (s.jira?.projects.length ?? 0) > 0;

/** "Drive and Jira", "Drive", "No services yet". */
export function servicesLine(s: Profile["services"]): string {
  const names = [hasDrive(s) && "Drive", hasJira(s) && "Jira"].filter(Boolean) as string[];
  return names.length ? names.join(" and ") : "No services yet";
}

/** Whether any Jira project allows any of these writes. */
export const jiraWrites = (s: Profile["services"], ...what: ("comment" | "labels" | "create")[]): boolean =>
  (s.jira?.projects ?? []).some((p) => what.some((w) => p[w]));

/** "read-only", or "read and write" if any service can change anything. */
export const accessLine = (s: Profile["services"]): string =>
  (hasDrive(s) && s.drive.access.edits) || (hasJira(s) && jiraWrites(s, "comment", "labels", "create"))
    ? "read and write"
    : "read-only";

/** "3 included · 1 exception". */
export function driveSummary(rules: Rule[]): string {
  const ins = rules.filter((r) => r.effect === "include").length;
  const outs = rules.length - ins;
  return [`${ins} included`, outs ? plural(outs, "exception") : ""].filter(Boolean).join(" · ");
}


/** What Claude can change, for the sidebar: "can edit and comment". */
export function canLine(s: Profile["services"]): string {
  const can = [
    hasDrive(s) && s.drive.access.edits && "edit",
    hasJira(s) && jiraWrites(s, "create") && "create",
    hasJira(s) && jiraWrites(s, "comment") && "comment",
    hasJira(s) && jiraWrites(s, "labels") && "label",
  ].filter(Boolean) as string[];
  if (!can.length) return "";
  return `can ${can.length > 1 ? `${can.slice(0, -1).join(", ")} and ${can[can.length - 1]}` : can[0]}`;
}
