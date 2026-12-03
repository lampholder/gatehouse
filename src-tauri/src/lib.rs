//! Gatehouse app shell: window, tray and the bridge between the web UI and
//! `gatehouse-core`. Keep logic out of here; it belongs in the core crate.
//!
//! The UI talks to the core only through the commands registered below, and
//! the capability file (`capabilities/main.json`) allows only those. No
//! command ever returns a token.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gatehouse_core::auth::{Auth, OAuthClient, Secret};
use gatehouse_core::drive::{BrowsePage, DriveClient, Listing};
use gatehouse_core::policy::{self, EditorNode, RowView, Rule};
use gatehouse_core::profiles::{Profile, ProfileEdit, ProfileList, ProfileStore};
use gatehouse_core::socket::SocketServer;
use gatehouse_core::{Core, GoogleStatus, Snapshot, claude_config, secrets};
use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_opener::OpenerExt;

const MAIN_WINDOW: &str = "main";
const TRAY_ID: &str = "gatehouse";
const STATUS_EVENT: &str = "status-changed";

struct AppState {
    core: Core,
    server: Mutex<Option<SocketServer>>,
    auth: Arc<Auth>,
    drive: DriveClient,
    profiles: ProfileStore,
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

/// Everything the UI shows in M0. Contains no secrets.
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

fn status(core: &Core) -> Status {
    let sidecar = sidecar_path();
    Status {
        snapshot: core.snapshot(),
        sidecar_found: sidecar.is_file(),
        config_snippet: claude_config::snippet(&sidecar),
        sidecar_path: sidecar.to_string_lossy().into_owned(),
    }
}

#[tauri::command]
fn get_status(state: tauri::State<'_, AppState>) -> Status {
    status(&state.core)
}

/// Starts Google sign-in in the system browser and returns straight away.
/// Progress and errors arrive through `status-changed`.
#[tauri::command]
fn sign_in(app: AppHandle, state: tauri::State<'_, AppState>) {
    let auth = state.auth.clone();
    tauri::async_runtime::spawn(async move {
        let opener = app.clone();
        let result = auth
            .sign_in(move |url| {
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
    state.auth.cancel_sign_in();
}

#[tauri::command]
async fn sign_out(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.auth.sign_out().await.map_err(|e| e.to_string())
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
        .drive
        .browse(&listing, page_token.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_profiles(state: tauri::State<'_, AppState>) -> Result<ProfileList, String> {
    Ok(state.profiles.list().await)
}

#[tauri::command]
async fn create_profile(state: tauri::State<'_, AppState>) -> Result<Profile, String> {
    state.profiles.create().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_profile(
    state: tauri::State<'_, AppState>,
    profile: ProfileEdit,
) -> Result<Profile, String> {
    state
        .profiles
        .save(profile)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn duplicate_profile(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<Profile, String> {
    state
        .profiles
        .duplicate(&id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_profile(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    state.profiles.delete(&id).await.map_err(|e| e.to_string())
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

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn tray_tooltip(s: &Snapshot) -> String {
    if matches!(s.google, GoogleStatus::NeedsSignIn { .. }) {
        return "Gatehouse: sign in to Google again".into();
    }
    match (s.claude_connections, &s.socket_error) {
        (_, Some(_)) => "Gatehouse: not listening for Claude".into(),
        (0, None) => "Gatehouse: Claude not connected".into(),
        _ => "Gatehouse: Claude connected".into(),
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItemBuilder::with_id("open", "Open Gatehouse").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "Quit Gatehouse").build(app)?;
    let menu = MenuBuilder::new(app)
        .item(&open)
        .separator()
        .item(&quit)
        .build()?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .tooltip("Gatehouse")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            // Exit runs RunEvent::Exit below, which stops the socket server.
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

/// Starts the socket server, restores the Google sign-in, and pushes every
/// state change to the UI and tray.
fn start_core(app: &AppHandle, core: Core) {
    let auth = app.state::<AppState>().auth.clone();
    tauri::async_runtime::spawn(async move { auth.load().await });

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let started = match gatehouse_shared::paths::app_support_dir() {
            Some(dir) => SocketServer::start(core.clone(), &dir)
                .await
                .map_err(|e| e.to_string()),
            None => Err("no home directory".to_owned()),
        };
        match started {
            Ok(server) => {
                if let Some(state) = handle.try_state::<AppState>() {
                    *state.server.lock().unwrap_or_else(|e| e.into_inner()) = Some(server);
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "socket server failed to start");
                core.set_socket_error(e);
            }
        }
    });

    let handle = app.clone();
    let mut rx = app.state::<AppState>().core.subscribe();
    tauri::async_runtime::spawn(async move {
        while rx.changed().await.is_ok() {
            let snap = rx.borrow_and_update().clone();
            if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                let _ = tray.set_tooltip(Some(tray_tooltip(&snap)));
            }
            let core = handle.state::<AppState>().core.clone();
            let _ = handle.emit(STATUS_EVENT, status(&core));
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

    let core = Core::new();
    let client = oauth_client();
    if client.is_none() {
        tracing::warn!("no Google client compiled in; sign-in is disabled (see docs/release.md)");
    }
    let auth = Arc::new(Auth::new(
        core.clone(),
        client,
        secrets::platform_store(),
        gatehouse_shared::paths::app_support_dir(),
        Auth::http_client(),
        Default::default(),
    ));
    let profiles = tauri::async_runtime::block_on(ProfileStore::load(
        gatehouse_shared::paths::app_support_dir(),
    ));
    let app = tauri::Builder::default()
        // Must be registered first. A second launch just shows our window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app)
        }))
        // Used from Rust only, to open the sign-in page. The UI has no
        // permission to call it.
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            core: core.clone(),
            server: Mutex::new(None),
            drive: DriveClient::new(auth.clone()),
            auth,
            profiles,
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            sign_in,
            cancel_sign_in,
            sign_out,
            browse,
            list_profiles,
            create_profile,
            save_profile,
            duplicate_profile,
            delete_profile,
            editor_rows,
            editor_toggle,
            editor_remove_rule
        ])
        .setup(move |app| {
            build_tray(app.handle())?;
            start_core(app.handle(), core);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window hides it; the app keeps running in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == MAIN_WINDOW
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Gatehouse");

    app.run(|app, event| match event {
        // Quitting stops the socket server, so the sidecar falls back to
        // "Gatehouse isn't running" straight away.
        RunEvent::Exit => {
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
