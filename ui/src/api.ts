// The only way the UI talks to the core. Commands are allowlisted in
// src-tauri/capabilities/main.json. Nothing here ever carries a token.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type GoogleStatus =
  | { state: "not_configured" }
  | { state: "signed_out" }
  | { state: "signing_in" }
  | { state: "signed_in"; email: string; name: string }
  | { state: "needs_sign_in"; email: string };

export type JiraStatus =
  | { state: "not_configured" }
  | { state: "signed_out" }
  | { state: "signing_in" }
  | {
      state: "signed_in";
      name: string;
      site_url: string;
      site_name: string;
      can_write: boolean;
      /** Comments in service desk projects (internal notes) can work. */
      can_note: boolean;
    }
  | { state: "needs_sign_in"; name: string; site_url: string };

export interface Status {
  claude_connections: number;
  last_call_ms: number | null;
  socket_path: string | null;
  socket_error: string | null;
  google: GoogleStatus;
  google_error: string | null;
  /** Google granted edit access (the drive scope). */
  google_can_edit: boolean;
  jira: JiraStatus;
  jira_error: string | null;
  /** Changes Claude asked to make that wait for an answer, oldest first. */
  approvals: ChangeView[];
  /** A check after Claude wrote to Jira failed; writes are blocked. */
  jira_alert: string | null;
  /** The live session, if any. */
  session: SessionView | null;
  /** The audit log's hash chain (spec 7.2). */
  audit: AuditView | null;
  sidecar_path: string;
  sidecar_found: boolean;
  config_snippet: string;
}

export interface SessionView {
  profile_id: string;
  started_at_ms: number;
  ends_at_ms: number;
  /** Distinct files and issues Claude has read this session. */
  items_read: number;
  /** Calls Gatehouse refused this session. */
  blocked: number;
}

export const getStatus = (): Promise<Status> => invoke<Status>("get_status");

export const onStatus = (cb: (s: Status) => void): Promise<UnlistenFn> =>
  listen<Status>("status-changed", (e) => cb(e.payload));

/** Opens Google's sign-in page in the browser. Progress arrives as status. */
/** With `edit`, asks Google for edit access too. */
export const signIn = (edit = false): Promise<void> => invoke("sign_in", { edit });

/** A change Claude asked to make, waiting for the user (phase 6). */
export interface ChangeView {
  id: number;
  profile_name: string;
  tool: string;
  /** "Edit a Doc", in words. */
  action: string;
  target: string;
  link: string | null;
  removed: string | null;
  added: string | null;
  detail: string | null;
  requested_at_ms: number;
  /** Answered, but Claude hasn't asked again yet. */
  answer: boolean | null;
  /** A Jira write's card, instead of the change preview. */
  jira: JiraCard | null;
  /** When it's refused unless answered (ms since the epoch), once shown. */
  deadline_ms: number | null;
  /** Refused because the deadline passed. */
  timed_out: boolean;
}

export interface JiraCard {
  kind: "create" | "comment" | "reassign";
  /** "PROD · Bug" or "PROD-12". */
  head: string;
  summary: string;
  /** Exactly as it will be posted. */
  body: string | null;
  rows: { label: string; value: string; note: string | null }[];
  /** "2 of 5 this session", for new issues. */
  count: string | null;
  /** Keys of outsider projects the session has read from. */
  tainted_by: string[];
}

/** The Jira group whose members Claude may assign and mention. */
export interface ColleagueGroup {
  cloud_id: string;
  group_id: string;
  name: string;
}
export const jiraColleagueGroup = (): Promise<ColleagueGroup | null> => invoke("jira_colleague_group");
export const setJiraColleagueGroup = (group: { group_id: string; name: string } | null): Promise<void> =>
  invoke("set_jira_colleague_group", { group });
export const findJiraGroups = (query: string): Promise<{ group_id: string; name: string }[]> =>
  invoke("find_jira_groups", { query });

export const answerChange = (id: number, allow: boolean): Promise<void> => invoke("answer_change", { id, allow });
/** Opens the change's file (or folder) in Drive, in the browser. */
export const openChange = (id: number): Promise<void> => invoke("open_change", { id });
export const cancelSignIn = (): Promise<void> => invoke("cancel_sign_in");

/** Starts Jira sign-in in the browser; progress arrives as status. */
/** With `write`, asks Atlassian for permission to comment and add labels too. */
export const jiraSignIn = (write = false): Promise<void> => invoke("jira_sign_in", { write });
export const jiraCancelSignIn = (): Promise<void> => invoke("jira_cancel_sign_in");
export const jiraSignOut = (): Promise<void> => invoke("jira_sign_out");

export interface JiraSite {
  cloud_id: string;
  url: string;
  name: string;
}

export interface JiraProject {
  id: string;
  key: string;
  name: string;
  /** software, service_desk, business… */
  type_key: string;
  issue_count: number | null;
}

/** Every project the signed-in user can see on the site. */
export const jiraProjects = (): Promise<{ site: JiraSite; projects: JiraProject[] }> => invoke("jira_projects");

/** Claude Desktop's config, read without changing it (spec 8). */
export interface ConfigInspection {
  path: string;
  state: "up_to_date" | "not_set_up" | "outdated" | "no_claude" | "unusable";
  problem: string | null;
  /** `+` added, `-` removed, ` ` unchanged, `…` unchanged lines folded. */
  diff: { kind: string; text: string }[];
  fingerprint: string;
  bypasses: { name: string; service: ServiceId; matched: "name" | "command" | "args" }[];
}
export const inspectClaudeConfig = (): Promise<ConfigInspection> => invoke("inspect_claude_config");
export const writeClaudeConfig = (fingerprint: string): Promise<{ backup: string | null }> =>
  invoke("write_claude_config", { fingerprint });
export const signOut = (): Promise<void> => invoke("sign_out");

export type Listing =
  | { kind: "shared_drives" }
  | { kind: "my_drive" }
  | { kind: "shared_with_me" }
  | { kind: "folder"; folder_id: string; drive_id: string | null };

export interface BrowseItem {
  id: string;
  name: string;
  kind: "drive" | "folder" | "file" | "shortcut";
  mime_type: string;
  modified_time: string | null;
  size: number | null;
  drive_id: string | null;
  /** The folder to list when expanded; null if it can't be expanded. */
  children_of: string | null;
  /** For a shortcut, what it points at. */
  target_id: string | null;
}

export interface BrowsePage {
  items: BrowseItem[];
  next_page_token: string | null;
}

export const browse = (listing: Listing, pageToken: string | null): Promise<BrowsePage> =>
  invoke<BrowsePage>("browse", { listing, pageToken });

/** True when running inside the Tauri webview rather than a plain browser. */
export const inTauri = (): boolean => "__TAURI_INTERNALS__" in window;

// -- Profiles (M2) -----------------------------------------------------------

export type Effect = "include" | "exclude";
export type TargetKind = "drive" | "folder" | "file";

export interface Rule {
  id: string;
  target_id: string;
  target_kind: TargetKind;
  effect: Effect;
  display_path: string;
  drive_id: string | null;
  /** The ids above the target when it was ticked, outermost first. */
  ancestor_ids: string[];
  /** Ticked through a shortcut: the path is the shortcut's. Absent if not. */
  via_shortcut?: boolean;
}

export type SessionLength = "30m" | "1h" | "4h" | "until_18";

export interface Profile {
  id: string;
  /** 1 when made; one more for each save that changed it. */
  version: number;
  name: string;
  default_length: SessionLength;
  /** What the profile gives Claude in each service. */
  services: Services;
  created_at: string;
  updated_at: string;
  /** Kept with its history, but can't be started or changed. Absent while false. */
  archived?: boolean;
}

export interface Services {
  drive: DriveScope;
  /** Absent until the profile includes a Jira project. */
  jira?: JiraScope;
}

export interface JiraScope {
  site: { cloud_id: string; url: string };
  /** By id; the key is for display and may be out of date. Being listed is
   * Read; writing needs reading. */
  projects: JiraProjectRef[];
  /** JQL inside the projects; it can only narrow. */
  narrow_jql?: string;
  /** Linked issues in other projects: their key only, or nothing. */
  linked: "key_only" | "hide";
  /** How writing works, wherever a project allows it. */
  access: JiraAccess;
}

export interface JiraProjectRef {
  id: string;
  key: string;
  /** Absent while false. Comments: internal notes only in service desks. */
  comment?: boolean;
  /** Add labels from the profile's list. */
  labels?: boolean;
  /** Create issues. Never in a service desk. */
  create?: boolean;
}

export interface WithApproval {
  assign_new: boolean;
  reassign: boolean;
  mention: boolean;
  link: boolean;
  parent: boolean;
  fields: boolean;
}

export interface JiraAccess {
  /** Labels Claude may add; never removes one. Absent while empty. */
  labels?: string[];
  create: { types: string[]; max_per_session: number };
  /** Each new issue, comment and reassignment waits for approval. */
  ask: boolean;
  /** Only with approval; off while `ask` is. */
  with_approval: WithApproval;
}

export interface DriveScope {
  rules: Rule[];
  access: {
    /** Claude may change and create files in scope. */
    edits: boolean;
    /** With edits on, each change waits for Allow. */
    ask_before_edits: boolean;
  };
}

/** The services a profile can include. */
export type ServiceId = keyof Services;

export interface ProfileList {
  profiles: Profile[];
  /** Set if profiles.json couldn't be read; nothing can be saved then. */
  error: string | null;
}

/** What the editor knows about a tree row, for the policy commands. */
export interface EditorNode {
  id: string;
  kind: TargetKind;
  ancestor_ids: string[];
  display_path: string;
  drive_id: string | null;
  via_shortcut: boolean;
}

export type Check = "included" | "inherited" | "excluded" | "excluded_with_parent" | "partly" | "off";
export type RowStatus =
  | "included"
  | "included_with_exceptions"
  | "inherited"
  | "excluded"
  | "excluded_with_exceptions"
  | "excluded_with_parent"
  | "partly"
  | "off";

export interface RowView {
  check: Check;
  status: RowStatus;
}

export const listProfiles = (): Promise<ProfileList> => invoke<ProfileList>("list_profiles");
/** A new, empty profile with this name. */
export const createProfile = (name: string): Promise<Profile> => invoke<Profile>("create_profile", { name });
export const saveProfile = (p: Pick<Profile, "id" | "name" | "default_length" | "services">): Promise<Profile> =>
  invoke<Profile>("save_profile", {
    profile: {
      id: p.id,
      name: p.name,
      default_length: p.default_length,
      services: p.services,
    },
  });
export const duplicateProfile = (id: string): Promise<Profile> => invoke<Profile>("duplicate_profile", { id });
/** Archives or unarchives, as a new version. Profiles are never deleted. */
export const archiveProfile = (id: string, archived: boolean): Promise<Profile> =>
  invoke<Profile>("archive_profile", { id, archived });
/** Every saved version, newest first. */
export const profileHistory = (id: string): Promise<Profile[]> => invoke<Profile[]>("profile_history", { id });
/** Saves an old version's content as the next version. */
export const restoreProfile = (id: string, version: number): Promise<Profile> =>
  invoke<Profile>("restore_profile", { id, version });

export const editorRows = (rules: Rule[], nodes: EditorNode[]): Promise<RowView[]> =>
  invoke<RowView[]>("editor_rows", { rules, nodes });
export const editorToggle = (rules: Rule[], node: EditorNode): Promise<Rule[]> =>
  invoke<Rule[]>("editor_toggle", { rules, node });

// -- Risk rating (the lethal trifecta) ------------------------------------------

export type Level = "green" | "amber" | "red";

/** One reason a part is present, and the service it comes from. */
export interface Reason {
  service: ServiceId;
  text: string;
}

export interface Rating {
  level: Level;
  /** How many of the three parts are present. */
  parts: number;
  private_data: Reason[];
  untrusted_content: Reason[];
  external_communication: Reason[];
}

/** Every profile's rating from what Gatehouse already knows, by id. */
export const profileRatings = (): Promise<Record<string, Rating>> => invoke("profile_ratings");
/** The rating `services` would have, looking up what isn't known yet. */
export const rateServices = (services: Services, marks?: Record<string, boolean>): Promise<Rating> =>
  invoke("rate_services", { services, marks: marks ?? null });

export interface JiraFlags {
  outsiders: boolean;
  reasons: string[];
  marked: boolean;
  /** Only projects that aren't detected or sampled can be marked or unmarked. */
  can_mark: boolean;
  /** Why it can't be switched off. */
  locked: "service_desk" | "detected" | null;
  sampled_at: string | null;
}

/** What Gatehouse knows about who writes in these projects, by project id. */
export const jiraProjectFlags = (cloudId: string, projectIds: string[]): Promise<Record<string, JiraFlags>> =>
  invoke("jira_project_flags", { cloudId, projectIds });
export const jiraMarkOutsiders = (cloudId: string, projectId: string, marked: boolean): Promise<JiraFlags> =>
  invoke("jira_mark_outsiders", { cloudId, projectId, marked });

// -- Sessions (M3) -----------------------------------------------------------

export const startSession = (profileId: string, length: SessionLength): Promise<void> =>
  invoke("start_session", { profileId, length });
export const extendSession = (): Promise<void> => invoke("extend_session");
export const endSession = (): Promise<void> => invoke("end_session");

/** From the tray: open the main window on `page` ("profile:<id>", "activity", "connection"). */
export const openMain = (page: string): Promise<void> => invoke("open_main", { page });
export const closeTray = (): Promise<void> => invoke("close_tray");
/** Quits Gatehouse (the popup's Quit). */
export const quitApp = (): Promise<void> => invoke("quit_app");
/** Fits the tray window's height to its content (Rust clamps it). */
export const sizeTray = (height: number, wide = false): Promise<void> => invoke("size_tray", { height, wide });

export const onProfilesChanged = (cb: () => void): Promise<UnlistenFn> => listen("profiles-changed", () => cb());
export const onNavigate = (cb: (page: string) => void): Promise<UnlistenFn> =>
  listen<string>("navigate", (e) => cb(e.payload));

// -- Audit log and Activity (M4) ------------------------------------------------

export interface AuditView {
  intact: boolean;
  entries: number;
  /** Where the chain first breaks, in words. */
  problem: string | null;
  /** The entry it breaks at. */
  broken_at: number | null;
  write_error: string | null;
  path: string | null;
}

/** What became of a call (Activity handoff 3.4). */
export type Outcome = "allowed" | "changed" | "filtered" | "blocked";

/** One audit entry, plus what only memory holds (target name, search text,
 * the reply). Those three are null for entries read back from disk. */
export interface Activity {
  seq: number;
  ts: string;
  event: string;
  tool: string | null;
  profile_id: string | null;
  profile_name: string | null;
  /** The profile version: for a tool call, the one that decided it. */
  profile_version: number | null;
  decision: "allow" | "deny" | "filtered" | "pending" | "refused_no_session" | "error" | null;
  reason: string | null;
  rule_id: string | null;
  file_ids: string[];
  counts: Record<string, number> | null;
  query_len: number | null;
  detail: string | null;
  /** "drive" or "jira" for a tool call; null before 0.8.0 and for other events. */
  service: string | null;
  /** Jira: the projects of the issues in `file_ids`. */
  project_ids: string[];
  prev: string;
  hash: string;
  /** What was touched, by name (never content). Missing from older entries. */
  target_name: string | null;
  /** Only for tool calls. */
  outcome: Outcome | null;
  query: string | null;
  received: string | null;
  received_truncated: boolean;
  /** For a change: what Claude asked to write. Memory only. */
  sent: string | null;
}

/** The Activity screen's Show control. */
export type Show = "all" | "allowed" | "changes" | "blocked" | "sessions";

/** The Activity screen's filters; they combine. */
export interface ActivityQuery {
  profile_id: string | null;
  service: "drive" | "jira" | null;
  show: Show;
  /** Only entries from this time (ms) on. */
  since_ms: number | null;
}

export interface Found {
  /** The latest 500 matching, newest first. */
  entries: Activity[];
  /** How many match in all. */
  total: number;
}

export const queryActivity = (query: ActivityQuery): Promise<Found> => invoke("query_activity", { query });
/** One entry by number; null if no readable line has it. */
export const activityEntry = (seq: number): Promise<Activity | null> => invoke("activity_entry", { seq });
/** Writes every matching entry as CSV to Downloads; returns the file's path. */
export const exportActivityView = (query: ActivityQuery): Promise<string> =>
  invoke("export_activity_view", { query });
export const verifyAudit = (): Promise<AuditView> => invoke("verify_audit");
/** Writes the whole log, as stored, to Downloads; returns the file's path. */
export const exportAudit = (): Promise<string> => invoke("export_audit");

/** Where the audit log is written (Settings). */
export interface AuditFolder {
  path: string | null;
  default_path: string | null;
  is_default: boolean;
}
export const auditFolder = (): Promise<AuditFolder> => invoke("audit_folder");
/** Opens the system folder picker and moves the log there; `null` if cancelled. */
export const chooseAuditFolder = (): Promise<AuditFolder | null> => invoke("choose_audit_folder");
export const resetAuditFolder = (): Promise<AuditFolder> => invoke("reset_audit_folder");
export const showAuditFolder = (): Promise<void> => invoke("show_audit_folder");
