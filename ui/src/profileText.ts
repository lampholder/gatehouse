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
export function summaryLine(rules: Rule[], edits: boolean): string {
  const bits = counts(rules, true);
  const a = access(edits);
  return `${a[0].toUpperCase()}${a.slice(1)} · ${bits.length ? bits.join(", ") : "Nothing selected"}`;
}

/** The sidebar's one-liner (spec 9.1). */
export function sidebarLine(p: Profile): string {
  const bits = counts(p.rules, false);
  return `${bits.length ? bits.join(", ") : "Nothing selected"} · ${access(p.allow_edits)}`;
}

export const LENGTHS: { value: SessionLength; label: string }[] = [
  { value: "30m", label: "30 min" },
  { value: "1h", label: "1 hour" },
  { value: "4h", label: "4 hours" },
  { value: "until_18", label: "Until 18:00" },
];
