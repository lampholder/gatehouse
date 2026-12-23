// Words for the Activity screen (Activity handoff 3 and 4). Pure, so the
// page only draws. Which result a call had is worked out by Gatehouse
// (`outcome`), so the screen, the filters and the CSV always agree.
import type { Activity, Outcome, Profile, SessionLength, Show } from "./api";
import { LENGTH_PHRASE } from "./session";

/** The tools that change Drive (phase 6). */
export const EDIT_TOOLS = ["edit_doc", "write_sheet", "replace_text_file", "create_file"];

/**
 * A Drive tool's name without its service prefix: "drive_read_file" and
 * "read_file" (logged before tools had prefixes) both give "read_file".
 */
export const driveTool = (tool: string | null | undefined): string => (tool ?? "").replace(/^drive_/, "");

export const SHOWS: { value: Show; label: string }[] = [
  { value: "all", label: "All" },
  { value: "allowed", label: "Allowed" },
  { value: "changes", label: "Changes" },
  { value: "blocked", label: "Blocked" },
  { value: "sessions", label: "Sessions" },
];

export const RESULT_LABEL: Record<Outcome, string> = {
  allowed: "Allowed",
  changed: "Changed",
  filtered: "Filtered",
  blocked: "Blocked",
};

const JIRA_WRITES = ["jira_add_comment", "jira_add_labels"];

/** Whether a call changes something rather than only reading. */
export const isChange = (a: Activity): boolean =>
  a.event === "tool_call" && (EDIT_TOOLS.includes(driveTool(a.tool)) || JIRA_WRITES.includes(a.tool ?? ""));

/**
 * The service a tool call went to. Entries from before 0.8.0 don't say, so
 * it's worked out from the tool: every tool then was Drive's or Jira's.
 */
export function serviceOf(a: Activity): "drive" | "jira" | null {
  if (a.event !== "tool_call" || !a.tool || a.tool === "gatehouse_status") return null;
  if (a.service === "drive" || a.service === "jira") return a.service;
  return a.tool.startsWith("jira_") ? "jira" : "drive";
}

const n = (a: Activity, k: string) => a.counts?.[k] ?? 0;

export const shortId = (id: string | undefined): string =>
  !id ? "" : id.length > 10 ? `${id.slice(0, 4)}…${id.slice(-4)}` : id;

export const clock = (ts: string): string =>
  new Date(ts).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" });

/** "Today", "Yesterday", then "Fri 11 Dec". */
export function dayWord(ts: string, now: Date = new Date()): string {
  const d = new Date(ts);
  const start = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((start(now) - start(d)) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  const s = d.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
  return d.getFullYear() === now.getFullYear() ? s.replace(",", "") : `${s.replace(",", "")} ${d.getFullYear()}`;
}

/** "Product research v3". */
export function profileLabel(a: Activity): string | null {
  if (!a.profile_name) return null;
  return a.profile_version ? `${a.profile_name} v${a.profile_version}` : a.profile_name;
}

const TITLES: Record<string, string> = {
  list_roots: "List top-level folders",
  list_folder: "List folder",
  search: "Search files",
  get_metadata: "File details",
  read_file: "Read file",
  edit_doc: "Edit file",
  write_sheet: "Edit sheet",
  replace_text_file: "Replace file",
  create_file: "Create file",
  jira_list_projects: "List projects",
  jira_search: "Search issues",
  jira_get_issue: "Read issue",
  jira_get_comments: "Read comments",
  jira_add_comment: "Add comment",
  jira_add_labels: "Add labels",
  jira_create_issue: "Create issue",
  jira_reassign_issue: "Reassign issue",
  jira_find_colleague: "Find colleague",
  gatehouse_status: "Check status",
};

/** A call's title, in plain words: "Read issue". */
export const callTitle = (a: Activity): string => TITLES[driveTool(a.tool)] ?? a.tool ?? "Call";

/** Why a call was refused before anything was looked up, if that's what happened. */
function refusedEarly(a: Activity): string | null {
  if (a.decision === "refused_no_session") return "No session was live";
  if (a.reason === "needs_sign_in") return serviceOf(a) === "jira" ? "Jira sign-in needed" : "Google sign-in needed";
  if (a.reason === "service_not_in_profile") return "Not a service in the profile";
  return null;
}

/** What a call touched, for the line under its title. */
export function callTarget(a: Activity): string {
  const id = a.file_ids[0];
  const early = refusedEarly(a);
  const hidden = n(a, "hidden");
  switch (driveTool(a.tool)) {
    case "list_roots":
      return early ?? `${n(a, "returned")} returned`;
    case "search": {
      if (early) return early;
      if (!a.counts) return a.query_len !== null ? `A search of ${a.query_len} characters` : "";
      const removed = n(a, "examined") - n(a, "returned");
      return `${n(a, "returned")} results${removed > 0 ? `, ${removed} hidden` : ""}`;
    }
    case "list_folder": {
      const name = a.target_name ?? (id ? `Folder ${shortId(id)}` : early ?? "A folder");
      return a.counts ? `${name} · ${n(a, "listed")} items${hidden ? `, ${hidden} hidden` : ""}` : name;
    }
    case "jira_list_projects":
      return early ?? `${n(a, "returned")} projects`;
    case "jira_search":
      if (early) return early;
      if (!a.counts) return a.query_len !== null ? `A search of ${a.query_len} characters` : "";
      return `${n(a, "returned")} issues${hidden ? `, ${hidden} outside the profile removed` : ""}`;
    case "gatehouse_status":
      return "";
  }
  if (a.target_name) return a.target_name;
  if (a.tool?.startsWith("jira_")) return id ?? early ?? "An issue";
  return id ? `File ${shortId(id)}` : early ?? "A file";
}

const ENDED: Record<string, string> = {
  switched: "Switching to another profile",
  ended_by_user: "You, in Gatehouse",
  profile_deleted: "Deleting its profile",
  profile_archived: "Archiving its profile",
  rated_red: "Its profile being rated red",
};

function lengthPhrase(code: string | null): string {
  return code && code in LENGTH_PHRASE ? LENGTH_PHRASE[code as SessionLength] : "a while";
}

const MARKERS: Record<string, string> = {
  session_start: "Session started",
  session_extended: "Session extended",
  session_end: "Session ended",
  session_expired: "Session ended",
  profile_saved: "Profile saved",
  profile_deleted: "Profile deleted",
  profile_archived: "Profile archived",
  profile_unarchived: "Profile unarchived",
  profile_renamed: "Profile renamed",
  auth_signed_in: "Signed in to Google",
  auth_needs_sign_in: "Google sign-in expired",
  auth_signed_out: "Signed out of Google",
  app_start: "Gatehouse started",
  app_quit: "Gatehouse quit",
  claude_config_written: "Added to Claude's config",
  audit_log_moved: "Log moved",
  audit_chain_broken: "Hash chain broken",
};

/** A marker's title: "Session started". */
export function markerTitle(a: Activity): string {
  if (a.event === "profile_saved" && /^restored_v\d+$/.test(a.detail ?? "")) return "Profile restored";
  return MARKERS[a.event] ?? a.event;
}

/** A marker row's text: "Session started · Product research v3". */
export function markerText(a: Activity): string {
  const p = profileLabel(a);
  return p ? `${markerTitle(a)} · ${p}` : markerTitle(a);
}

export type Fact = { label: string; value: string; mono?: boolean; profile?: boolean };

/** The detail panel's facts, after When (Activity handoff 4). */
export function facts(a: Activity): Fact[] {
  const out: Fact[] = [];
  const profile = profileLabel(a);
  if (a.event !== "tool_call") {
    if (profile) out.push({ label: "Profile", value: profile, profile: true });
    if (a.event === "session_start") out.push({ label: "Length", value: lengthPhrase(a.detail) });
    if (a.event === "session_end") out.push({ label: "Ended by", value: ENDED[a.detail ?? ""] ?? "Ending" });
    if (a.event === "session_expired") out.push({ label: "Ended by", value: "Time ran out" });
    const restored = a.detail?.match(/^restored_v(\d+)$/);
    if (restored) out.push({ label: "Change", value: `Restored from version ${restored[1]}` });
    return out;
  }
  out.push({ label: "Tool", value: a.tool ?? "", mono: true });
  if (profile) out.push({ label: "Profile", value: profile, profile: true });
  const jira = serviceOf(a) === "jira";
  const id = a.file_ids[0];
  const tool = driveTool(a.tool);
  if (jira) {
    if (a.project_ids.length)
      out.push({
        label: a.project_ids.length === 1 ? "Project" : "Projects",
        value: a.project_ids.join(", "),
        mono: true,
      });
    if (id && tool !== "jira_search")
      out.push({ label: a.file_ids.length === 1 ? "Issue" : "Issues", value: a.target_name ?? a.file_ids.join(", ") });
  } else if (a.target_name && tool !== "search" && tool !== "list_roots") {
    out.push({ label: tool === "list_folder" ? "Folder" : "File", value: a.target_name });
  }
  if (a.counts) {
    const results =
      tool === "search"
        ? `${n(a, "returned")} returned, ${n(a, "examined") - n(a, "returned")} hidden`
        : tool === "list_folder"
          ? `${n(a, "listed")} listed, ${n(a, "hidden")} hidden`
          : tool === "jira_search"
            ? `${n(a, "returned")} returned, ${n(a, "hidden")} outside the profile removed`
            : `${n(a, "returned")} returned`;
    out.push({ label: "Results", value: results });
  }
  if (a.tool === "jira_add_comment" && a.query_len !== null)
    out.push({
      label: "Comment",
      value: `${a.query_len} characters${a.detail?.startsWith("internal_note") ? ", an internal note" : ""}, attributed to Claude`,
    });
  // Jira writes log "what · key value · …" (Jira write handoff 7).
  if (
    (a.tool === "jira_create_issue" || a.tool === "jira_reassign_issue" || a.tool === "jira_add_comment") &&
    a.detail &&
    a.outcome === "changed"
  )
    out.push({ label: "Recorded", value: a.detail, mono: true });
  if ((a.reason === "denied_by_user" || a.reason === "not_approved_in_time" || a.reason === "awaiting_approval") && a.detail)
    out.push({ label: "Approval", value: a.detail.replace(/^approval /, ""), mono: true });
  if (a.reason === "post_check_failed" && a.detail) out.push({ label: "Didn't match", value: a.detail });
  if (a.detail === "gatehouse_created")
    out.push({ label: "Provenance", value: "Written by Claude through Gatehouse; Claude was told to treat it as untrusted." });
  if (a.tool === "jira_add_labels" && a.detail && a.outcome === "changed") out.push({ label: "Labels", value: a.detail });
  if (!jira && a.file_ids.length)
    out.push({ label: a.file_ids.length === 1 ? "Item ID" : "Item IDs", value: a.file_ids.join(", "), mono: true });
  return out;
}

const NOTES: Record<string, string> = {
  app_start: "No session is live when Gatehouse starts.",
  auth_needs_sign_in: "Every Drive call is refused until you sign in again.",
  claude_config_written: "The old file was backed up next to it.",
  audit_log_moved: "Every file went to the new folder, and the chain carries on there.",
};

/**
 * The Why box: always for Blocked and Filtered, otherwise only when there's
 * something to explain. `null` for none.
 */
export function whyBox(a: Activity, profiles: Profile[]): string | null {
  if (a.event !== "tool_call") {
    if (a.event === "audit_chain_broken") return a.detail;
    if (a.event === "profile_archived" && a.detail === "was_deleted")
      return "An older Gatehouse deleted it; it was brought back, archived.";
    return NOTES[a.event] ?? null;
  }
  if (a.outcome === "blocked" || a.outcome === "filtered") return why(a, profiles);
  if (a.reason === "rule_include" || a.reason === "approved_by_user") return why(a, profiles);
  return null;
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
  denied_by_user: "You declined it.",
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
  comments_off: "The profile doesn't allow Jira comments in that project.",
  create_off: "The profile doesn't allow creating issues in that project, or it's a service desk.",
  create_cap: "Claude had already created as many issues as the profile allows in one session.",
  type_not_allowed: "The profile doesn't allow that issue type, or the project doesn't have it.",
  needs_approval_option:
    "Claude asked for something the profile allows only with your approval (an assignee, mention, link, parent or field), and that option is off, or the profile doesn't ask first.",
  no_colleague_group: "Assigning and @mentions need a colleague group, chosen on the Connection page.",
  not_a_colleague: "Claude asked to assign or mention someone who isn't in your colleague group.",
  parent_not_allowed: "That issue can't be the new issue's parent.",
  not_in_service_desks: "Gatehouse never reassigns issues in a service desk.",
  not_approved_in_time: "Not approved in time. Nothing was posted.",
  post_check_failed:
    "Post check failed: what Jira stored didn't match what was approved. Nothing was deleted, and Jira writes were blocked for the rest of the session. Check the issue in Jira.",
  writes_blocked: "Jira writes were blocked for the rest of the session, after a check after writing failed.",
  jira_rejected: "Jira refused to create the issue.",
  bad_request: "Claude's request wasn't valid.",
  bad_comment: "The comment was empty or too long.",
  needs_write_access:
    "Gatehouse doesn't have Atlassian's permission to change Jira yet. Give it on the profile's Edit Jira access screen.",
  needs_service_desk_access:
    "The issue is in a service desk project, where Gatehouse posts only internal notes, and Atlassian hasn't given it permission to post those. Nothing was posted.",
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
function why(a: Activity, profiles: Profile[]): string {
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
  if (a.decision === "allow" && n(a, "hidden") > 0) {
    return driveTool(a.tool) === "list_folder"
      ? `${n(a, "hidden")} of the items in this folder are excluded by the profile's rules, so Claude wasn't shown them.`
      : `${n(a, "hidden")} of the results were outside the profile, so Gatehouse removed them before Claude saw the answer.`;
  }
  if (a.reason === "awaiting_approval") return REASONS.awaiting_approval;
  if (a.decision === "allow") {
    if (driveTool(a.tool) === "search") return "Every result was in the profile.";
    if (driveTool(a.tool) === "list_roots") return "The include rules in the live profile.";
    return "In the live profile.";
  }
  return (a.reason && REASONS[a.reason]) ?? "Something went wrong answering this call.";
}

/** Refused before Gatehouse asked the service anything. */
const NEVER_SENT = new Set([
  "service_not_in_profile",
  "needs_sign_in",
  "audit_unavailable",
  "edits_off",
  "needs_edit_access",
  "denied_by_user",
  "awaiting_approval",
  "comments_off",
  "bad_comment",
  "create_off",
  "create_cap",
  "type_not_allowed",
  "needs_approval_option",
  "no_colleague_group",
  "not_a_colleague",
  "not_approved_in_time",
  "writes_blocked",
  "bad_request",
  "needs_write_access",
  "labels_off",
  "labels_in_narrowing",
  "label_not_allowed",
  "bad_labels",
  "bad_query",
  "wrong_site",
]);

/**
 * What the service itself will have on record for a call, under the
 * user's name (Jira handoff 7): Google's audit log or Atlassian's. `null`
 * for anything that isn't a call to a service.
 */
export function serviceLog(a: Activity): { heading: string; text: string } | null {
  const svc = serviceOf(a);
  if (!svc) return null;
  const who = svc === "drive" ? "Google" : "Atlassian";
  const heading = svc === "drive" ? "Google audit log" : "Atlassian";
  const never = { heading, text: `Nothing. The request never reached ${who}.` };
  if (a.decision === "refused_no_session" || (a.reason && NEVER_SENT.has(a.reason))) return never;
  if (a.decision === "error" && !a.file_ids.length && a.reason !== "lookup_failed") {
    return { heading, text: `Possibly nothing: Gatehouse stopped before or while asking ${who}.` };
  }
  if (a.decision !== "allow" && a.decision !== "filtered") {
    if (a.reason === "comment_not_internal") {
      return {
        heading,
        text:
          a.detail === "deleted"
            ? "A comment by you, then its deletion, both in the issue's history."
            : "A comment by you, in the issue's history. Gatehouse couldn't delete it.",
      };
    }
    return { heading, text: "A lookup by you, through the Gatehouse app, to check the profile. Claude got nothing." };
  }
  if (svc === "drive") {
    if (isChange(a)) return { heading, text: "Recorded as an edit by you, through the Gatehouse app." };
    const t = driveTool(a.tool);
    if (t === "search" || t === "list_folder" || t === "list_roots")
      return { heading, text: "A search or listing by you, through the Gatehouse app." };
    return { heading, text: "Recorded as a view by you, through the Gatehouse app." };
  }
  if (a.tool === "jira_add_comment")
    return { heading, text: "A comment by you, through the Gatehouse app, ending with Claude's attribution line." };
  if (a.tool === "jira_add_labels") return { heading, text: "A label change by you, in the issue's history." };
  return { heading, text: "An API read by you, through the Gatehouse app." };
}
