//! Gatehouse app shell: windows, tray and the bridge between the web UI and
//! `gatehouse-core`. Keep logic out of here; it belongs in the core crate.
//!
//! The UI talks to the core only through the commands registered below, and
//! the capability files allow each window only the ones it needs
//! (`capabilities/main.json`, `capabilities/tray.json`). No command ever
//! returns a token.

mod tray;
#[cfg(target_os = "macos")]
mod tray_panel;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gatehouse_core::audit::{Activity, AuditView};
use gatehouse_core::auth::{OAuthClient, Secret};
use gatehouse_core::drive::{BrowsePage, Listing};
use gatehouse_core::policy::{self, EditorNode, RowView, Rule};
use gatehouse_core::profiles::{Profile, ProfileEdit, ProfileList, SessionLength};
use gatehouse_core::services::{AuditFolder, Services};
use gatehouse_core::socket::SocketServer;
use gatehouse_core::{Snapshot, claude_config, secrets};
use serde::Serialize;
use tauri::image::Image;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_positioner::{Position, WindowExt};

const MAIN_WINDOW: &str = "main";
const TRAY_WINDOW: &str = "tray";
const TRAY_ID: &str = "gatehouse";
const STATUS_EVENT: &str = "status-changed";
const PROFILES_EVENT: &str = "profiles-changed";
const NAVIGATE_EVENT: &str = "navigate";

struct AppState {
    services: Services,
    server: Mutex<Option<SocketServer>>,
    /// The shape the menu bar icon should end up showing.
    tray_target: tokio::sync::watch::Sender<tray::Shape>,
}

/// The OAuth client compiled in by `build.rs`, if this build has one.
fn oauth_client() -> Option<OAuthClient> {
    match (
        option_env!("GOOGLE_CLIENT_ID"),
        option_env!("GOOGLE_CLIENT_SECRET"),
    ) {
        (Some(id), Some(secret)) => Some(OAuthClient {
            client_id: id.to_owned(),
            client_secret: Secret::new(secret.to_owned()),
        }),
        _ => None,
    }
}

/// Atlassian's OAuth client for Jira, compiled in like Google's.
fn atlassian_client() -> Option<OAuthClient> {
    match (
        option_env!("ATLASSIAN_CLIENT_ID"),
        option_env!("ATLASSIAN_CLIENT_SECRET"),
    ) {
        (Some(id), Some(secret)) => Some(OAuthClient {
            client_id: id.to_owned(),
            client_secret: Secret::new(secret.to_owned()),
        }),
        _ => None,
    }
}

/// Everything the UI shows about the app. Contains no secrets.
#[derive(Clone, Serialize)]
struct Status {
    #[serde(flatten)]
    snapshot: Snapshot,
    sidecar_path: String,
    sidecar_found: bool,
    config_snippet: String,
}

/// The sidecar is bundled next to the main executable
/// (`Gatehouse.app/Contents/MacOS/gatehouse-mcp`); `tauri dev` puts it in
/// `target/debug/` beside the app binary.
fn sidecar_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("gatehouse-mcp")))
        .unwrap_or_else(|| PathBuf::from("gatehouse-mcp"))
}

fn status(state: &AppState) -> Status {
    let sidecar = sidecar_path();
    Status {
        snapshot: state.services.core.snapshot(),
        sidecar_found: sidecar.is_file(),
        config_snippet: claude_config::snippet(&sidecar),
        sidecar_path: sidecar.to_string_lossy().into_owned(),
    }
}

#[tauri::command]
fn get_status(state: tauri::State<'_, AppState>) -> Status {
    status(&state)
}

/// Starts Google sign-in in the system browser and returns straight away.
/// Progress and errors arrive through `status-changed`. With `edit`, asks
/// Google for edit access too (phase 6).
#[tauri::command]
fn sign_in(app: AppHandle, state: tauri::State<'_, AppState>, edit: Option<bool>) {
    let auth = state.services.auth.clone();
    tauri::async_runtime::spawn(async move {
        let opener = app.clone();
        let result = auth
            .sign_in_with(edit.unwrap_or(false), move |url| {
                // The system browser, never a webview: Google blocks
                // embedded sign-in (spec 4.1 step 3).
                opener
                    .opener()
                    .open_url(url, None::<&str>)
                    .map_err(|e| e.to_string())
            })
            .await;
        if result.is_ok() {
            show_main_window(&app);
        }
    });
}

#[tauri::command]
fn cancel_sign_in(state: tauri::State<'_, AppState>) {
    state.services.auth.cancel_sign_in();
}

#[tauri::command]
async fn sign_out(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state
        .services
        .auth
        .sign_out()
        .await
        .map_err(|e| e.to_string())
}

/// Starts Jira sign-in in the system browser and returns straight away;
/// progress and errors arrive through `status-changed`. `write` asks for
/// permission to comment and add labels too.
#[tauri::command]
fn jira_sign_in(app: AppHandle, state: tauri::State<'_, AppState>, write: Option<bool>) {
    let auth = state.services.jira_auth.clone();
    tauri::async_runtime::spawn(async move {
        let opener = app.clone();
        let result = auth
            .sign_in_for(write.unwrap_or(false), move |url| {
                opener
                    .opener()
                    .open_url(url, None::<&str>)
                    .map_err(|e| e.to_string())
            })
            .await;
        if result.is_ok() {
            show_main_window(&app);
        }
    });
}

#[tauri::command]
fn jira_cancel_sign_in(state: tauri::State<'_, AppState>) {
    state.services.jira_auth.cancel_sign_in();
}

#[tauri::command]
async fn jira_sign_out(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state
        .services
        .jira_auth
        .sign_out()
        .await
        .map_err(|e| e.to_string())
}

/// The signed-in site and every project the user can see there, for the
/// profile editor. Names go to the UI only.
#[derive(Serialize)]
struct JiraProjects {
    site: gatehouse_core::jira::Site,
    projects: Vec<gatehouse_core::jira::Project>,
}

#[tauri::command]
async fn jira_projects(state: tauri::State<'_, AppState>) -> Result<JiraProjects, String> {
    use gatehouse_core::jira::JiraApi;
    let jira = &state.services.jira;
    let site = jira.site().ok_or("Sign in to Jira first.")?;
    let projects = jira.projects().await.map_err(|e| e.to_string())?;
    Ok(JiraProjects { site, projects })
}

/// One page of the Drive browse tree. Names go to the UI only; they're
/// never logged.
#[tauri::command]
async fn browse(
    state: tauri::State<'_, AppState>,
    listing: Listing,
    page_token: Option<String>,
) -> Result<BrowsePage, String> {
    state
        .services
        .drive
        .browse(&listing, page_token.as_deref())
        .await
        .map_err(|e| e.to_string())
}

// -- Profiles --------------------------------------------------------------

/// Tells every window the profiles changed (the tray lists them too).
fn profiles_changed(app: &AppHandle) {
    let _ = app.emit(PROFILES_EVENT, ());
}

#[tauri::command]
async fn list_profiles(state: tauri::State<'_, AppState>) -> Result<ProfileList, String> {
    Ok(state.services.profiles.list().await)
}

#[tauri::command]
async fn create_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    name: String,
) -> Result<Profile, String> {
    let p = state
        .services
        .profiles
        .create_named(&name)
        .await
        .map_err(|e| e.to_string())?;
    state.services.profile_saved(&p);
    profiles_changed(&app);
    Ok(p)
}

/// Saving the live profile applies on Claude's next call (spec 7.1).
#[tauri::command]
async fn save_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    profile: ProfileEdit,
) -> Result<Profile, String> {
    let saved = state
        .services
        .save_profile(profile)
        .await
        .map_err(|e| e.to_string())?;
    profiles_changed(&app);
    Ok(saved)
}

/// Every saved version of a profile, newest first.
#[tauri::command]
async fn profile_history(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<Vec<Profile>, String> {
    Ok(state.services.profiles.history(&id).await)
}

/// Saves an old version's content as the profile's next version.
#[tauri::command]
async fn restore_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    version: u32,
) -> Result<Profile, String> {
    let saved = state
        .services
        .restore_profile(&id, version)
        .await
        .map_err(|e| e.to_string())?;
    profiles_changed(&app);
    Ok(saved)
}

#[tauri::command]
async fn duplicate_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<Profile, String> {
    let p = state
        .services
        .profiles
        .duplicate(&id)
        .await
        .map_err(|e| e.to_string())?;
    state.services.profile_saved(&p);
    profiles_changed(&app);
    Ok(p)
}

/// Archives or unarchives a profile. Profiles are never deleted.
#[tauri::command]
async fn archive_profile(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    archived: bool,
) -> Result<Profile, String> {
    let p = state
        .services
        .set_archived(&id, archived)
        .await
        .map_err(|e| e.to_string())?;
    profiles_changed(&app);
    Ok(p)
}

// -- Activity (spec 7.2, 9.3) -------------------------------------------------

/// The latest entries the Activity screen's filters match, newest first,
/// and how many match in all (Activity handoff 3).
#[tauri::command]
async fn query_activity(
    state: tauri::State<'_, AppState>,
    query: gatehouse_core::audit::Query,
) -> Result<gatehouse_core::audit::Found, String> {
    let audit = state.services.audit.clone();
    tauri::async_runtime::spawn_blocking(move || audit.query(&query))
        .await
        .map_err(|e| e.to_string())
}

/// One entry by number, for the broken-chain badge.
#[tauri::command]
async fn activity_entry(
    state: tauri::State<'_, AppState>,
    seq: u64,
) -> Result<Option<Activity>, String> {
    let audit = state.services.audit.clone();
    tauri::async_runtime::spawn_blocking(move || audit.entry(seq))
        .await
        .map_err(|e| e.to_string())
}

/// A file in Downloads that doesn't exist yet: `<stem>.<ext>`, or
/// `<stem>-2.<ext>` and so on.
fn fresh_download(app: &AppHandle, stem: &str, ext: &str) -> Result<std::path::PathBuf, String> {
    let dir = app
        .path()
        .download_dir()
        .map_err(|_| "Couldn't find your Downloads folder.".to_owned())?;
    let mut path = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    Ok(path)
}

/// Exports what the Activity screen shows (every matching entry, not just
/// the latest 500) as CSV into Downloads, and shows it in Finder. A report:
/// it can't be checked against the chain on its own (Activity handoff 5).
#[tauri::command]
async fn export_activity_view(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    query: gatehouse_core::audit::Query,
) -> Result<String, String> {
    let who = match &query.profile_id {
        Some(id) => match state.services.profiles.get(id).await {
            Some(p) => slug(&p.name),
            None => "profile".to_owned(),
        },
        None => "all".to_owned(),
    };
    let date = chrono::Local::now().format("%Y-%m-%d");
    let path = fresh_download(&app, &format!("gatehouse-activity-{who}-{date}"), "csv")?;
    let audit = state.services.audit.clone();
    let to = path.clone();
    tauri::async_runtime::spawn_blocking(move || audit.export_csv(&query, &to))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't export the view: {e}"))?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

/// "Product research" as `product-research`, for a file name.
fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let s = s
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() {
        "profile".to_owned()
    } else {
        s.chars().take(60).collect()
    }
}

/// Checks the whole hash chain again.
#[tauri::command]
async fn verify_audit(state: tauri::State<'_, AppState>) -> Result<AuditView, String> {
    let audit = state.services.audit.clone();
    tauri::async_runtime::spawn_blocking(move || audit.verify())
        .await
        .map_err(|e| e.to_string())
}

/// Copies the whole log, exactly as stored, into one file in Downloads and
/// shows it in Finder: anyone can check the hash chain on it.
/// Returns where it went. The path is chosen here, never by the UI.
#[tauri::command]
async fn export_audit(app: AppHandle, state: tauri::State<'_, AppState>) -> Result<String, String> {
    let date = chrono::Local::now().format("%Y-%m-%d");
    let path = fresh_download(&app, &format!("gatehouse-log-{date}"), "jsonl")?;
    let audit = state.services.audit.clone();
    let to = path.clone();
    tauri::async_runtime::spawn_blocking(move || audit.export(&to))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't export the log: {e}"))?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

/// Where the audit log is written, and the default (Settings).
#[tauri::command]
fn audit_folder(state: tauri::State<'_, AppState>) -> AuditFolder {
    state.services.audit_folder()
}

/// Asks for a folder with the system picker, then moves the log there.
/// Returns `None` if the user cancelled. The path comes from the picker,
/// never from the UI.
#[tauri::command]
async fn choose_audit_folder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<AuditFolder>, String> {
    let start = state.services.audit.dir();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app
            .dialog()
            .file()
            .set_title("Choose a folder for the audit log");
        if let Some(dir) = start.as_ref().and_then(|d| d.parent()) {
            d = d.set_directory(dir);
        }
        d.blocking_pick_folder()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(picked) = picked else {
        return Ok(None);
    };
    let path = picked
        .into_path()
        .map_err(|_| "Choose a folder on this Mac.".to_owned())?;
    state.services.move_audit(Some(path)).await.map(Some)
}

/// Moves the log back to the default folder.
#[tauri::command]
async fn reset_audit_folder(state: tauri::State<'_, AppState>) -> Result<AuditFolder, String> {
    state.services.move_audit(None).await
}

/// Shows the audit folder in Finder.
#[tauri::command]
fn show_audit_folder(app: AppHandle, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let dir = state
        .services
        .audit
        .dir()
        .ok_or("There's no audit log on disk.")?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// The profile editor's tree logic lives in `policy` so it's tested once,
/// in Rust. These three are pure: the draft stays in the UI until saved.
#[tauri::command]
fn editor_rows(rules: Vec<Rule>, nodes: Vec<EditorNode>) -> Vec<RowView> {
    nodes.iter().map(|n| policy::row(&rules, n)).collect()
}

#[tauri::command]
fn editor_toggle(rules: Vec<Rule>, node: EditorNode) -> Vec<Rule> {
    policy::toggle(&rules, &node, || gatehouse_core::profiles::new_id("r"))
}

#[tauri::command]
fn editor_remove_rule(rules: Vec<Rule>, rule_id: String) -> Vec<Rule> {
    policy::remove_rule(&rules, &rule_id)
}

// -- Sessions (spec 7.1) -----------------------------------------------------

/// Starts `profile_id` for `length`, replacing any live session, unless
/// it's rated red.
#[tauri::command]
async fn start_session(
    state: tauri::State<'_, AppState>,
    profile_id: String,
    length: SessionLength,
) -> Result<(), String> {
    state.services.start_session(&profile_id, length).await
}

// -- Risk rating (Jira handoff 6) --------------------------------------------

/// Every profile's rating from what's already known, by profile id.
#[tauri::command]
async fn profile_ratings(
    state: tauri::State<'_, AppState>,
) -> Result<std::collections::HashMap<String, gatehouse_core::risk::Rating>, String> {
    Ok(state.services.ratings().await)
}

/// The rating `services` would have, looking up what isn't known yet: for
/// the editor, before saving.
#[tauri::command]
async fn rate_services(
    state: tauri::State<'_, AppState>,
    services: gatehouse_core::profiles::Services,
    marks: Option<std::collections::HashMap<String, bool>>,
) -> Result<gatehouse_core::risk::Rating, String> {
    Ok(match marks {
        Some(m) if !m.is_empty() => state.services.rate_with_marks(&services, &m).await,
        _ => state.services.rate(&services).await,
    })
}

/// What Gatehouse knows about who writes in these projects, by id.
#[tauri::command]
fn jira_project_flags(
    state: tauri::State<'_, AppState>,
    cloud_id: String,
    project_ids: Vec<String>,
) -> std::collections::HashMap<String, JiraFlagsView> {
    let store = state.services.rater.outsiders();
    project_ids
        .into_iter()
        .filter_map(|id| {
            let f = store.get(&cloud_id, &id)?;
            Some((id, JiraFlagsView::from(&f)))
        })
        .collect()
}

#[derive(Serialize)]
struct JiraFlagsView {
    outsiders: bool,
    /// Why outsiders write here, or why not ("No customer or integration
    /// authors in the last 50 issues").
    reasons: Vec<String>,
    marked: bool,
    /// The user can mark (or unmark) only what isn't detected or sampled.
    can_mark: bool,
    /// Why it can't be switched off: `service_desk` or `detected` (by
    /// sampling). `None` when it can.
    locked: Option<&'static str>,
    sampled_at: Option<String>,
}

impl From<&gatehouse_core::jira::outsiders::ProjectFlags> for JiraFlagsView {
    fn from(f: &gatehouse_core::jira::outsiders::ProjectFlags) -> Self {
        let mut reasons = f.reasons();
        if reasons.is_empty()
            && let Some(s) = &f.sample
        {
            reasons.push(s.reason.clone());
        }
        let sampled = f.sample.as_ref().is_some_and(|s| s.outsiders);
        Self {
            outsiders: f.outsiders(),
            reasons,
            marked: f.marked,
            can_mark: !f.service_desk && !sampled,
            locked: if f.service_desk {
                Some("service_desk")
            } else if sampled {
                Some("detected")
            } else {
                None
            },
            sampled_at: f.sample.as_ref().map(|s| s.at.to_rfc3339()),
        }
    }
}

/// The Jira group whose members Claude may assign and mention.
#[tauri::command]
fn jira_colleague_group(
    state: tauri::State<'_, AppState>,
) -> Option<gatehouse_core::settings::ColleagueGroup> {
    state.services.settings.get().jira_colleagues
}

/// Sets the colleague group, on the signed-in site, or clears it.
#[tauri::command]
async fn set_jira_colleague_group(
    state: tauri::State<'_, AppState>,
    group: Option<JiraGroup>,
) -> Result<(), String> {
    use gatehouse_core::jira::JiraApi;
    let group = match group {
        Some(g) => {
            let site = state.services.jira.site().ok_or("Sign in to Jira first.")?;
            Some(gatehouse_core::settings::ColleagueGroup {
                cloud_id: site.cloud_id,
                group_id: g.group_id,
                name: g.name,
            })
        }
        None => None,
    };
    state.services.set_colleague_group(group).await
}

#[derive(Serialize, serde::Deserialize)]
struct JiraGroup {
    group_id: String,
    name: String,
}

/// Groups on the signed-in site whose names contain `query`.
#[tauri::command]
async fn find_jira_groups(
    state: tauri::State<'_, AppState>,
    query: String,
) -> Result<Vec<JiraGroup>, String> {
    use gatehouse_core::jira::JiraApi;
    let groups = state
        .services
        .jira
        .find_groups(query.trim())
        .await
        .map_err(|e| e.to_string())?;
    Ok(groups
        .into_iter()
        .map(|(group_id, name)| JiraGroup { group_id, name })
        .collect())
}

/// Marks a Jira project as one where outsiders write, or undoes the mark.
#[tauri::command]
async fn jira_mark_outsiders(
    state: tauri::State<'_, AppState>,
    cloud_id: String,
    project_id: String,
    marked: bool,
) -> Result<JiraFlagsView, String> {
    let f = state
        .services
        .mark_jira_outsiders(&cloud_id, &project_id, marked)
        .await?;
    Ok(JiraFlagsView::from(&f))
}

#[tauri::command]
fn extend_session(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state
        .services
        .sessions
        .extend()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn end_session(state: tauri::State<'_, AppState>) {
    state.services.sessions.end();
    state.services.gate.session_changed();
}

/// Opens the Drive page of the item a waiting change is about, in the
/// browser, so the user can look before answering. Only that change's own
/// link, from Google: the UI can't pass a URL.
#[tauri::command]
fn open_change(app: AppHandle, state: tauri::State<'_, AppState>, id: u64) -> Result<(), String> {
    let link = state
        .services
        .gate
        .approvals()
        .waiting()
        .into_iter()
        .find(|c| c.id == id)
        .and_then(|c| c.link)
        .ok_or("That change has no link.")?;
    if !link.starts_with("https://") {
        return Err("That change has no link.".into());
    }
    app.opener()
        .open_url(link, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Claude Desktop's config: whether Gatehouse is in it, the change writing
/// would make, and other servers that look like a way into Drive (spec 8).
/// Reads only.
#[tauri::command]
fn inspect_claude_config() -> Result<claude_config::Inspection, String> {
    let path = claude_config::config_path().ok_or("Gatehouse can't find your home folder.")?;
    Ok(claude_config::inspect(&path, &sidecar_path()))
}

/// Makes the change the user reviewed, if the file is still as it was.
#[tauri::command]
async fn write_claude_config(
    state: tauri::State<'_, AppState>,
    fingerprint: String,
) -> Result<claude_config::Written, String> {
    let sidecar = sidecar_path();
    if !sidecar.is_file() {
        return Err(format!(
            "There's no gatehouse-mcp next to this app at {}, so Claude would have nothing to start.",
            sidecar.display()
        ));
    }
    let path = claude_config::config_path().ok_or("Gatehouse can't find your home folder.")?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let written = claude_config::write(&path, &sidecar, &fingerprint, &stamp)
        .await
        .map_err(|e| e.to_string())?;
    state.services.claude_config_written();
    Ok(written)
}

/// The user's Allow or Decline for a change Claude asked to make.
#[tauri::command]
fn answer_change(state: tauri::State<'_, AppState>, id: u64, allow: bool) -> Result<(), String> {
    state.services.gate.approvals().answer(id, allow)
}

/// From the tray: open the main window on `page` (`profile:<id>`,
/// `activity` or `connection`).
#[tauri::command]
fn open_main(app: AppHandle, page: String) {
    hide_tray_window(&app);
    show_main_window(&app);
    let _ = app.emit_to(MAIN_WINDOW, NAVIGATE_EVENT, page);
}

#[tauri::command]
fn close_tray(app: AppHandle) {
    hide_tray_window(&app);
}

/// Quit, from the popup. Exit runs `RunEvent::Exit`, which stops the
/// socket server.
#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// The tray popover's size, for the content it shows now: 300 wide for the
/// live card (rework handoff 2.6), 400 for a change waiting for Allow. Its
/// top edge (under the menu bar) stays put.
const TRAY_WIDTH: f64 = 300.0;
const TRAY_WIDE: f64 = 400.0;
const TRAY_MAX_HEIGHT: f64 = 640.0;

#[tauri::command]
fn size_tray(app: AppHandle, height: f64, wide: Option<bool>) {
    if let Some(w) = app.get_webview_window(TRAY_WINDOW) {
        let h = if height.is_finite() {
            height.clamp(120.0, TRAY_MAX_HEIGHT)
        } else {
            TRAY_MAX_HEIGHT
        };
        let width = if wide.unwrap_or(false) {
            TRAY_WIDE
        } else {
            TRAY_WIDTH
        };
        let _ = w.set_size(tauri::LogicalSize::new(width, h.ceil()));
        // The shadow follows the content's shape, so redraw it.
        #[cfg(target_os = "macos")]
        {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || tray_panel::reshadow(&handle, TRAY_WINDOW));
        }
    }
}

// -- Windows and tray ----------------------------------------------------------

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn hide_tray_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(TRAY_WINDOW) {
        let _ = w.hide();
    }
}

fn toggle_tray_window(app: &AppHandle) {
    let Some(w) = app.get_webview_window(TRAY_WINDOW) else {
        return;
    };
    if w.is_visible().unwrap_or(false) {
        let _ = w.hide();
    } else {
        show_tray_window(app);
    }
}

/// Opens the popover under the menu bar icon. On macOS it's a panel
/// ([`tray_panel`]) shown without activating Gatehouse, so it opens over
/// full-screen apps too; that has to happen on the main thread.
fn show_tray_window(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(w) = handle.get_webview_window(TRAY_WINDOW) else {
            return;
        };
        let _ = w.move_window(Position::TrayBottomCenter);
        #[cfg(target_os = "macos")]
        if tray_panel::show(&handle, TRAY_WINDOW) {
            return;
        }
        let _ = w.show();
        let _ = w.set_focus();
    });
}

/// Sets the menu bar icon's tooltip, and tells [`animate_tray`] the shape
/// to show, which only redraws when that changes.
async fn refresh_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    let snap = state.services.core.snapshot();
    let name = match &snap.session {
        Some(v) => state
            .services
            .profiles
            .get(&v.profile_id)
            .await
            .map(|p| p.name),
        None => None,
    };
    let now = chrono::Utc::now().timestamp_millis();
    let (shape, tip) = tray::look(&snap, name.as_deref(), now);
    if let Some(icon) = app.tray_by_id(TRAY_ID) {
        let _ = icon.set_tooltip(Some(tip));
    }
    state.tray_target.send_if_modified(|t| {
        let changed = *t != shape;
        *t = shape;
        changed
    });
}

/// Every image the menu bar icon can show, decoded once at startup.
struct TrayImages {
    shapes: Vec<(tray::Shape, Image<'static>)>,
    doors: Vec<((tray::Seq, usize), Image<'static>)>,
    traffic: Vec<((tray::Way, usize, bool), Image<'static>)>,
}

impl TrayImages {
    fn load() -> tauri::Result<Self> {
        let mut doors = Vec::new();
        for seq in [tray::Seq::Open, tray::Seq::Close] {
            for i in 0..seq.raised().len() {
                if let Some(png) = seq.png(i) {
                    doors.push(((seq, i), Image::from_bytes(png)?));
                }
            }
        }
        let mut traffic = Vec::new();
        for way in [tray::Way::Reads, tray::Way::Writes] {
            for dot in [false, true] {
                for i in 0..tray::TRAFFIC_FRAMES {
                    if let Some(png) = way.png(i, dot) {
                        traffic.push(((way, i, dot), Image::from_bytes(png)?));
                    }
                }
            }
        }
        Ok(Self {
            traffic,
            shapes: tray::Shape::ALL
                .iter()
                .map(|&s| Ok((s, Image::from_bytes(s.png())?)))
                .collect::<tauri::Result<_>>()?,
            doors,
        })
    }

    fn get(&self, shown: tray::Shown) -> Option<Image<'static>> {
        let img = match shown {
            tray::Shown::Shape(s) => self.shapes.iter().find(|(k, _)| *k == s).map(|(_, i)| i),
            tray::Shown::Door(q, n) => self
                .doors
                .iter()
                .find(|(k, _)| *k == (q, n))
                .map(|(_, i)| i),
            tray::Shown::Traffic(w, n, dot) => self
                .traffic
                .iter()
                .find(|(k, _)| *k == (w, n, dot))
                .map(|(_, i)| i),
        };
        img.cloned()
    }
}

/// Draws the menu bar icon: on each new shape, plays the door's frames
/// (unless Reduce Motion is on) and ends on the static icon. A new shape
/// mid-way takes over from the frame on screen. With the door open, plays
/// traffic loops while calls pass through ([`tray::next_loop`]); a loop
/// always finishes, unless the door shuts. Each frame sets the image and
/// its template flag in one call, so it keeps following light and dark
/// mode. Between animations nothing ticks: it waits for a change.
async fn animate_tray(
    app: AppHandle,
    images: TrayImages,
    mut target: tokio::sync::watch::Receiver<tray::Shape>,
    mut traffic: tokio::sync::watch::Receiver<gatehouse_core::Traffic>,
) {
    use tray::Shown;
    let draw = |shown: Shown| {
        if let (Some(icon), Some(img)) = (app.tray_by_id(TRAY_ID), images.get(shown)) {
            let _ = icon.set_icon_templated(Some(img));
        }
    };
    let mut to = *target.borrow_and_update();
    let mut shown = Shown::Shape(to);
    loop {
        // The door, to the shape wanted.
        'door: while shown != Shown::Shape(to) {
            let frames = if tray::reduce_motion() {
                Vec::new()
            } else {
                tray::transition(shown, to)
            };
            // Mid-animation, the static icon also waits its turn.
            let animating = !frames.is_empty() || matches!(shown, Shown::Door(..));
            let steps = frames
                .into_iter()
                .map(|(q, i)| Shown::Door(q, i))
                .chain([Shown::Shape(to)]);
            for step in steps {
                if animating {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(tray::FRAME_MS)) => {}
                        changed = target.changed() => {
                            if changed.is_err() {
                                return;
                            }
                            to = *target.borrow_and_update();
                            continue 'door;
                        }
                    }
                }
                draw(step);
                shown = step;
            }
        }

        // Traffic through the open door. Reduce Motion is checked before
        // every loop, so turning it on stops the next one.
        traffic.borrow_and_update();
        let mut way = tray::next_loop(&traffic.borrow(), false, Instant::now());
        'traffic: while let (Some(w), Some(_)) = (way, tray::open_door(to)) {
            if tray::reduce_motion() {
                break;
            }
            for i in 0..tray::TRAFFIC_FRAMES {
                // The dot can come and go mid-loop; it's drawn on every frame.
                let Some(dot) = tray::open_door(to) else {
                    break 'traffic;
                };
                let frame = Shown::Traffic(w, i, dot);
                draw(frame);
                shown = frame;
                let tick = tokio::time::sleep(Duration::from_millis(tray::TRAFFIC_FRAME_MS));
                tokio::pin!(tick);
                loop {
                    tokio::select! {
                        _ = &mut tick => break,
                        changed = target.changed() => {
                            if changed.is_err() {
                                return;
                            }
                            to = *target.borrow_and_update();
                            if tray::open_door(to).is_none() {
                                // The session ended: stop now, shut the door.
                                break 'traffic;
                            }
                        }
                    }
                }
            }
            way = tray::next_loop(&traffic.borrow(), true, Instant::now());
        }
        if matches!(shown, Shown::Traffic(..)) {
            match tray::open_door(to) {
                // Back to the plain open door.
                Some(_) => {
                    draw(Shown::Shape(to));
                    shown = Shown::Shape(to);
                }
                // The door drops from open, below.
                None => continue,
            }
        }

        // Nothing moving: wait for a new shape or a call.
        tokio::select! {
            changed = target.changed() => {
                if changed.is_err() {
                    return;
                }
                to = *target.borrow_and_update();
            }
            changed = traffic.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    // No menu: a click opens the popup, which has Open and Quit. A right
    // click does nothing, so the two never get in each other's way.
    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(Image::from_bytes(tray::Shape::Closed.png())?)
        .tooltip("Gatehouse: no session")
        .on_tray_icon_event(|tray, event| {
            tauri_plugin_positioner::on_tray_event(tray.app_handle(), &event);
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // The tooltip's time left is brought up to date whenever the
                // popover opens, not on a timer.
                let app = tray.app_handle().clone();
                tauri::async_runtime::spawn(async move { refresh_tray(&app).await });
                toggle_tray_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

/// Starts the socket server, restores the Google sign-in, and pushes every
/// state change to the windows and tray.
fn start_core(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = handle.state::<AppState>();
        state.services.start().await;
        let started = match gatehouse_shared::paths::app_support_dir() {
            Some(dir) => SocketServer::start(state.services.gate.clone(), &dir)
                .await
                .map_err(|e| e.to_string()),
            None => Err("no home directory".to_owned()),
        };
        match started {
            Ok(server) => {
                *state.server.lock().unwrap_or_else(|e| e.into_inner()) = Some(server);
            }
            Err(e) => {
                tracing::error!(error = %e, "socket server failed to start");
                state.services.core.set_socket_error(e);
            }
        }
    });

    let handle = app.clone();
    let mut rx = app.state::<AppState>().services.core.subscribe();
    tauri::async_runtime::spawn(async move {
        // A change Claude wants to make opens the tray popover, once.
        let mut shown_up_to = 0;
        let mut alerted = false;
        while rx.changed().await.is_ok() {
            let snap = rx.borrow_and_update().clone();
            refresh_tray(&handle).await;
            let newest = snap
                .approvals
                .iter()
                .filter(|a| a.answer.is_none())
                .map(|a| a.id)
                .max()
                .unwrap_or(0);
            if newest > shown_up_to {
                shown_up_to = newest;
                show_tray_window(&handle);
            }
            // So does a failed check after Claude wrote to Jira, once.
            if snap.jira_alert.is_some() && !alerted {
                show_tray_window(&handle);
            }
            alerted = snap.jira_alert.is_some();
            let _ = handle.emit(STATUS_EVENT, status(&handle.state::<AppState>()));
        }
    });
}

pub fn run() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,gatehouse=info".into()),
        )
        .init();

    let client = oauth_client();
    if client.is_none() {
        tracing::warn!("no Google client compiled in; sign-in is disabled (see docs/release.md)");
    }
    let atlassian = atlassian_client();
    if atlassian.is_none() {
        tracing::warn!("no Atlassian client compiled in; Jira is disabled (see docs/release.md)");
    }
    let services = tauri::async_runtime::block_on(Services::with_clients(
        client,
        atlassian,
        secrets::platform_store(),
        gatehouse_shared::paths::app_support_dir(),
        gatehouse_shared::paths::default_audit_dir(),
    ));
    let app = tauri::Builder::default()
        // Must be registered first. A second launch just shows our window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app)
        }))
        // Used from Rust only, to open the sign-in page. The UI has no
        // permission to call it.
        .plugin(tauri_plugin_opener::init())
        // The audit folder picker. Rust only: no dialog permissions are
        // granted to the UI.
        .plugin(tauri_plugin_dialog::init())
        // Places the tray popover under the icon. Rust only.
        .plugin(tauri_plugin_positioner::init());
    // Lets the tray popover be a panel, so it opens over full-screen apps.
    #[cfg(target_os = "macos")]
    let app = app.plugin(tauri_nspanel::init());
    let app = app
        .manage(AppState {
            services,
            server: Mutex::new(None),
            tray_target: tokio::sync::watch::Sender::new(tray::Shape::Closed),
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            sign_in,
            cancel_sign_in,
            jira_sign_in,
            jira_cancel_sign_in,
            jira_sign_out,
            jira_projects,
            sign_out,
            browse,
            list_profiles,
            create_profile,
            save_profile,
            profile_history,
            restore_profile,
            duplicate_profile,
            archive_profile,
            editor_rows,
            editor_toggle,
            editor_remove_rule,
            start_session,
            profile_ratings,
            rate_services,
            jira_project_flags,
            jira_mark_outsiders,
            jira_colleague_group,
            set_jira_colleague_group,
            find_jira_groups,
            extend_session,
            end_session,
            open_main,
            close_tray,
            quit_app,
            size_tray,
            query_activity,
            activity_entry,
            export_activity_view,
            verify_audit,
            export_audit,
            audit_folder,
            choose_audit_folder,
            reset_audit_folder,
            show_audit_folder,
            answer_change,
            open_change,
            inspect_claude_config,
            write_claude_config
        ])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            tray_panel::install(app.handle(), TRAY_WINDOW);
            build_tray(app.handle())?;
            let images = TrayImages::load()?;
            let state = app.state::<AppState>();
            let target = state.tray_target.subscribe();
            let traffic = state.services.core.traffic();
            tauri::async_runtime::spawn(animate_tray(
                app.handle().clone(),
                images,
                target,
                traffic,
            ));
            start_core(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // Closing the window hides it; the app keeps running in the tray.
            WindowEvent::CloseRequested { api, .. } if window.label() == MAIN_WINDOW => {
                api.prevent_close();
                let _ = window.hide();
            }
            // The popover goes away when you click elsewhere.
            WindowEvent::Focused(false) if window.label() == TRAY_WINDOW => {
                let _ = window.hide();
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building Gatehouse");

    app.run(|app, event| match event {
        // Quitting stops the socket server, so the sidecar falls back to
        // "Gatehouse isn't running" straight away.
        RunEvent::Exit => {
            app.state::<AppState>().services.quitting();
            let server = app
                .state::<AppState>()
                .server
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(server) = server {
                tauri::async_runtime::block_on(server.shutdown());
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main_window(app),
        _ => {}
    });
}
