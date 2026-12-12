// Words for the Activity screen (spec 9.3). Pure, so the page only draws.
import type { Activity, Profile, SessionLength } from "./api";
import { LENGTH_PHRASE } from "./session";

export type Filter = "all" | "allowed" | "changes" | "blocked" | "sessions";

/** The tools that change Drive (phase 6). */
export const EDIT_TOOLS = ["edit_doc", "write_sheet", "replace_text_file", "create_file"];

/**
 * A Drive tool's name without its service prefix: "drive_read_file" and
 * "read_file" (logged before tools had prefixes) both give "read_file".
 */
export const driveTool = (tool: string | null | undefined): string => (tool ?? "").replace(/^drive_/, "");

export const FILTERS: { value: Filter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "allowed", label: "Allowed" },
  { value: "changes", label: "Changes" },
  { value: "blocked", label: "Blocked and filtered" },
  { value: "sessions", label: "Sessions" },
];

export function matches(a: Activity, f: Filter): boolean {
  switch (f) {
    case "all":
      return true;
    case "allowed":
      return a.event === "tool_call" && a.decision === "allow";
    case "changes":
      return (
        a.event === "tool_call" &&
        (EDIT_TOOLS.includes(driveTool(a.tool)) || a.tool === "jira_add_comment" || a.tool === "jira_add_labels")
      );
    case "blocked":
      return a.event === "tool_call" && a.decision !== "allow";
    case "sessions":
      return a.event.startsWith("session_");
  }
}

export type Tone = "allow" | "block" | "filter" | "neutral";

/** How a row is marked: its pill and left edge. */
export function tone(a: Activity): Tone {
  if (a.event === "audit_chain_broken") return "block";
  if (a.event !== "tool_call") return "neutral";
  if (a.decision === "allow") return "allow";
  if (a.decision === "filtered" || a.decision === "pending") return "filter";
  return "block";
}

const n = (a: Activity, k: string) => a.counts?.[k] ?? 0;

export function pill(a: Activity): string {
  if (a.event === "tool_call") {
    switch (a.decision) {
      case "allow":
        if (EDIT_TOOLS.includes(driveTool(a.tool))) return a.reason === "approved_by_user" ? "Changed · you allowed" : "Changed";
        return driveTool(a.tool) === "list_folder" && n(a, "hidden") > 0 ? `Allowed · ${n(a, "hidden")} hidden` : "Allowed";
      case "pending":
        return "Waiting for you";
      case "filtered":
        return `Filtered · ${n(a, "returned")} of ${n(a, "examined")}`;
      case "deny":
        if (a.reason === "denied_by_user") return "Declined";
        if (a.reason === "shared_externally") return "Blocked · shared outside";
        if (a.reason === "edits_off") return "Blocked · read-only";
        return "Blocked";
      case "refused_no_session":
        return "Refused · no session";
      default:
        if (a.reason === "needs_sign_in") return "Refused · sign-in";
        if (a.reason === "audit_unavailable") return "Refused · no log";
        if (a.reason === "needs_edit_access") return "Refused · no edit access";
        return "Error";
    }
  }
  if (a.event.startsWith("session_")) return "Session";
  if (a.event.startsWith("profile_")) return "Profile";
  if (a.event.startsWith("auth_")) return "Google";
  if (a.event === "audit_chain_broken") return "Broken";
  return "App";
}

/** The "Call" column. */
export function callName(a: Activity): string {
  if (a.tool) return a.tool;
  return a.event.split("_")[0] === "auth" ? "google" : a.event.split("_")[0];
}

export const shortId = (id: string | undefined): string =>
  !id ? "" : id.length > 10 ? `${id.slice(0, 4)}…${id.slice(-4)}` : id;

const ENDED: Record<string, string> = {
  switched: "switched to another profile",
  ended_by_user: "ended in Gatehouse",
  profile_deleted: "its profile was deleted",
  profile_archived: "its profile was archived",
  rated_red: "its profile was rated red",
};

function lengthPhrase(code: string | null): string {
  return code && code in LENGTH_PHRASE ? LENGTH_PHRASE[code as SessionLength] : "a while";
}

/** The "Target" column: a title and a sub-line. */
export function target(a: Activity): { title: string; sub: string } {
  const profile = a.profile_name ?? "a profile";
  switch (a.event) {
    case "tool_call":
      return toolTarget(a);
    case "session_start":
      return { title: "Session started", sub: `${profile} for ${lengthPhrase(a.detail)}` };
    case "session_extended":
      return { title: "Session extended", sub: `${profile}, 30 more minutes` };
    case "session_end":
      return { title: "Session ended", sub: `${profile}: ${ENDED[a.detail ?? ""] ?? "ended"}` };
    case "session_expired":
      return { title: "Session expired", sub: profile };
    case "profile_saved": {
      const v = a.profile_version ? `, version ${a.profile_version}` : "";
      const restored = a.detail?.match(/^restored_v(\d+)$/);
      return {
        title: restored ? "Profile restored" : "Profile saved",
        sub: restored ? `${profile}${v}, from version ${restored[1]}` : `${profile}${v}`,
      };
    }
    case "profile_deleted":
      return { title: "Profile deleted", sub: profile };
    case "profile_archived": {
      const v = a.profile_version ? `, version ${a.profile_version}` : "";
      return a.detail === "was_deleted"
        ? { title: "Profile archived", sub: `${profile}${v}: deleted by an older Gatehouse, brought back` }
        : { title: "Profile archived", sub: `${profile}${v}` };
    }
    case "profile_unarchived":
      return { title: "Profile unarchived", sub: `${profile}${a.profile_version ? `, version ${a.profile_version}` : ""}` };
    case "auth_signed_in":
      return { title: "Signed in to Google", sub: "" };
    case "auth_needs_sign_in":
      return { title: "Google sign-in expired", sub: "Every call is refused until you sign in again" };
    case "auth_signed_out":
      return { title: "Signed out of Google", sub: "" };
    case "app_start":
      return { title: "Gatehouse started", sub: "No session is live at launch" };
    case "claude_config_written":
      return { title: "Added to Claude's config", sub: "The old file was backed up next to it" };
    case "audit_log_moved":
      return { title: "Audit log moved", sub: "Every file went to the new folder, and the chain carries on there" };
    case "app_quit":
      return { title: "Gatehouse quit", sub: "" };
    case "audit_chain_broken":
      return { title: "Hash chain broken", sub: a.detail ?? "" };
    default:
      return { title: a.event, sub: "" };
  }
}

function toolTarget(a: Activity): { title: string; sub: string } {
  const id = a.file_ids[0];
  const refused =
    a.decision === "refused_no_session"
      ? "No session was live"
      : a.reason === "needs_sign_in"
        ? "Google sign-in needed"
        : null;
  if (a.tool?.startsWith("jira_")) return jiraTarget(a);
  switch (driveTool(a.tool)) {
    case "list_roots":
      return { title: "Top-level folders", sub: refused ?? `${n(a, "returned")} returned` };
    case "search": {
      const title = a.query !== null ? `"${a.query}"` : `A search of ${a.query_len ?? "?"} characters`;
      const sub = refused ?? (a.counts ? `${n(a, "examined")} matches in the profile's places` : "");
      return { title, sub };
    }
    case "list_folder":
      if (a.decision === "allow")
        return {
          title: a.target_name ?? `Folder ${shortId(id)}`,
          sub: `${n(a, "listed")} items returned${n(a, "hidden") ? `, ${n(a, "hidden")} hidden` : ""}`,
        };
      return { title: id ? `Folder ${shortId(id)}` : "A folder", sub: refused ?? "Requested by folder ID" };
    default:
      if (a.decision === "allow") return { title: a.target_name ?? `File ${shortId(id)}`, sub: a.profile_name ?? "" };
      return { title: id ? `File ${shortId(id)}` : "A file", sub: refused ?? "Requested by file ID" };
  }
}

function jiraTarget(a: Activity): { title: string; sub: string } {
  const refused =
    a.decision === "refused_no_session"
      ? "No session was live"
      : a.reason === "needs_sign_in"
        ? "Jira sign-in needed"
        : null;
  switch (a.tool) {
    case "jira_list_projects":
      return { title: "Jira projects", sub: refused ?? "The profile's projects" };
    case "jira_search": {
      const title = a.query !== null ? `JQL: ${a.query || "(everything in the profile)"}` : `A Jira search of ${a.query_len ?? "?"} characters`;
      const hidden = n(a, "hidden");
      const sub =
        refused ??
        (a.counts ? `${n(a, "returned")} issues returned${hidden ? `, ${hidden} outside the profile dropped` : ""}` : "");
      return { title, sub };
    }
    case "jira_add_comment":
    case "jira_add_labels": {
      const id = a.file_ids[0];
      const comment = a.tool === "jira_add_comment";
      const did = comment
        ? a.detail === "internal_note"
          ? `Internal note, ${a.query_len ?? "?"} characters`
          : `Comment, ${a.query_len ?? "?"} characters`
        : a.detail && a.decision === "allow"
          ? `Labels added: ${a.detail}`
          : "Labels";
      if (a.decision === "allow") return { title: a.target_name ?? `Issue ${id ?? ""}`.trim(), sub: did };
      return { title: id ? `Jira issue ${id}` : "A Jira issue", sub: refused ?? did };
    }
    default: {
      const id = a.file_ids[0];
      const what = a.tool === "jira_get_comments" ? "Comments" : "Issue";
      if (a.decision === "allow") return { title: a.target_name ?? `${what} ${id ?? ""}`.trim(), sub: a.profile_name ?? "" };
      return { title: id ? `Jira issue ${id}` : "A Jira issue", sub: refused ?? "Requested by key" };
    }
  }
}

const EXPOSURE: Record<string, string> = {
  anyone_with_link: "anyone with the link can see it",
  other_domain: "it's shared with another organisation",
  outside_person: "it's shared with someone outside your organisation",
};

const REASONS: Record<string, string> = {
  edits_off: "The profile is read-only, so Claude can't change anything in it.",
  needs_edit_access: "Google hasn't given Gatehouse edit access yet. Give it in the profile's Access settings.",
  sharing_unknown: "Gatehouse couldn't check who can see this item, so it didn't change it.",
  denied_by_user: "You declined this change.",
  awaiting_approval: "The change was waiting for your Allow. Nothing changed; Claude was told to ask again.",
  write_conflict: "The Doc changed after Gatehouse read it, so nothing was overwritten.",
  write_refused: "Google refused the change.",
  write_failed: "Google Drive returned an error, so the change may not have been made.",
  no_matching_rule: "No rule in the profile covers this item or any folder above it, so it's refused.",
  trashed: "The item is in the trash.",
  shortcut_unresolvable: "It's a shortcut, and Gatehouse couldn't open what it points to.",
  orphan: "Gatehouse couldn't see any folder above it, and no rule covers the part it could see.",
  ambiguous_ancestry: "It sits in more than one folder, so Gatehouse can't tell which rules apply.",
  ancestry_too_deep: "It's more than 50 folders deep, so Gatehouse stopped looking.",
  lookup_failed: "Google Drive returned an error, so Gatehouse couldn't confirm it's in the profile.",
  unsupported_type: "It's in the profile, but Gatehouse can't read this file type yet.",
  no_session: "No session was live, so nothing was looked up.",
  service_not_in_profile: "The profile doesn't include this service at all, so nothing was looked up.",
  not_in_profile: "It isn't in any of the profile's places or Jira projects, so it's refused.",
  narrowed_out: "It's in one of the profile's Jira projects, but the profile's narrowing search leaves it out.",
  wrong_site: "The profile is for another Jira site than the one Gatehouse is signed in to.",
  comments_off: "The profile doesn't allow Jira comments.",
  bad_comment: "The comment was empty or too long.",
  needs_write_access:
    "Gatehouse doesn't have Atlassian's permission to change Jira yet. Give it on the profile's Edit Jira access screen.",
  comment_not_internal:
    "Jira didn't confirm the note was internal, so Gatehouse deleted it straight away. If the log says the delete failed, remove the comment in Jira.",
  labels_off: "The profile doesn't allow setting Jira labels.",
  labels_in_narrowing: "The profile's narrowing search uses labels, so labels can't be set.",
  label_not_allowed: "Claude asked for a label that isn't on the profile's list, so nothing was added.",
  bad_labels: "Claude asked for too many labels, or none.",
  bad_query: "The Jira search wasn't one Gatehouse could safely run, or Jira refused it.",
  bad_profile: "The profile's narrowing search isn't valid, so Jira calls were refused.",
  needs_sign_in: "Google needs you to sign in again, so nothing was looked up.",
  audit_unavailable: "Gatehouse couldn't write its audit log, so the call was refused. Nothing is passed to Claude unless it's logged first.",
};

/** The detail panel's "Why", in plain words. */
export function why(a: Activity, profiles: Profile[]): string {
  if (a.event !== "tool_call") return target(a).sub;
  const rule = profiles.find((p) => p.id === a.profile_id)?.services.drive.rules.find((r) => r.id === a.rule_id);
  if (a.reason === "rule_include" && a.rule_id) {
    return rule
      ? `Matched rule: include ${rule.display_path}.`
      : "Matched an include rule that has since been changed or removed.";
  }
  if (a.reason === "excluded_by_rule") {
    const base = rule
      ? `Matched rule: exclude ${rule.display_path}.`
      : "Matched an exclude rule that has since been changed or removed.";
    return `${base} Gatehouse walked up the folders above it to find the nearest rule.`;
  }
  if (a.decision === "filtered") {
    const left = n(a, "examined") - n(a, "returned");
    return `Gatehouse searched only the profile's drives and folders. Drive found ${n(a, "examined")}; ${left} ${left === 1 ? "was" : "were"} excluded inside them and left out. Claude wasn't told their names or how many.`;
  }
  if (a.reason === "shared_externally") {
    return `Not changed: ${EXPOSURE[a.detail ?? ""] ?? "it's shared outside your organisation"}. Gatehouse only writes where nobody outside your organisation can read.`;
  }
  if (a.reason === "approved_by_user") {
    return rule ? `You allowed it. In the profile through: include ${rule.display_path}.` : "You allowed it.";
  }
  if (a.decision === "allow") {
    if (driveTool(a.tool) === "search") return "Every result was in the profile.";
    if (driveTool(a.tool) === "list_roots") return "The include rules in the live profile.";
    return "In the live profile.";
  }
  return (a.reason && REASONS[a.reason]) ?? "Something went wrong answering this call.";
}

export const clock = (ts: string): string =>
  new Date(ts).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" });

export const day = (ts: string): string =>
  new Date(ts).toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
