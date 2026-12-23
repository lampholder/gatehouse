//! Tauri build step, plus the Google and Atlassian OAuth clients.
//!
//! The client ID and secret are compiled in (spec 4.1). They come from the
//! environment (`GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET`, and for Jira
//! `ATLASSIAN_CLIENT_ID`, `ATLASSIAN_CLIENT_SECRET`; the release
//! workflow sets these from the `release` environment's secrets) or, for
//! local builds, from `.env.local` at the repository root, which is
//! gitignored. Without them the app builds but that sign-in is disabled.

use std::path::Path;

const VARS: [&str; 4] = [
    "GOOGLE_CLIENT_ID",
    "GOOGLE_CLIENT_SECRET",
    "ATLASSIAN_CLIENT_ID",
    "ATLASSIAN_CLIENT_SECRET",
];

fn main() {
    let env_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env.local");
    println!("cargo:rerun-if-changed={}", env_file.display());
    let from_file = std::fs::read_to_string(&env_file).unwrap_or_default();
    for var in VARS {
        println!("cargo:rerun-if-env-changed={var}");
        let value = std::env::var(var)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| read_var(&from_file, var));
        if let Some(v) = value {
            // Never printed anywhere else; cargo keeps build script output
            // to itself unless run with -vv.
            println!("cargo:rustc-env={var}={}", v.trim());
        }
    }

    // Only these commands exist, and the capability file allowlists them.
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "get_status",
            "sign_in",
            "cancel_sign_in",
            "jira_sign_in",
            "jira_cancel_sign_in",
            "jira_sign_out",
            "jira_projects",
            "sign_out",
            "browse",
            "list_profiles",
            "create_profile",
            "save_profile",
            "profile_history",
            "restore_profile",
            "duplicate_profile",
            "archive_profile",
            "editor_rows",
            "editor_toggle",
            "editor_remove_rule",
            "start_session",
            "profile_ratings",
            "rate_services",
            "jira_project_flags",
            "jira_mark_outsiders",
            "jira_colleague_group",
            "set_jira_colleague_group",
            "find_jira_groups",
            "extend_session",
            "end_session",
            "open_main",
            "close_tray",
            "quit_app",
            "size_tray",
            "query_activity",
            "activity_entry",
            "export_activity_view",
            "verify_audit",
            "export_audit",
            "audit_folder",
            "choose_audit_folder",
            "reset_audit_folder",
            "show_audit_folder",
            "answer_change",
            "open_change",
            "inspect_claude_config",
            "write_claude_config",
        ]),
    ))
    .expect("failed to run tauri-build");
}

/// `KEY=value` lines; `#` comments; optional quotes around the value.
fn read_var(file: &str, key: &str) -> Option<String> {
    file.lines().find_map(|line| {
        let (k, v) = line.trim().split_once('=')?;
        if k.trim().trim_start_matches("export ").trim() != key {
            return None;
        }
        let v = v.trim().trim_matches('"').trim_matches('\'').to_owned();
        (!v.is_empty()).then_some(v)
    })
}
