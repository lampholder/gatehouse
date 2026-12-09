//! The menu bar popover as a macOS panel (`NSPanel`), so it opens over
//! full-screen apps.
//!
//! A normal window can't: showing it activates Gatehouse, and macOS leaves
//! the full-screen Space for one Gatehouse is allowed on, so the popover
//! never appears where you clicked. A panel that doesn't activate the app,
//! can join every Space and may sit beside a full-screen window opens where
//! you are, and still takes the keyboard (Escape, Tab). Its delegate is
//! still Tauri's, so losing focus still hides it.
//!
//! Panel calls must run on the main thread.

// `tauri_panel!` generates helpers this app doesn't call.
#![allow(dead_code)]

use tauri::{AppHandle, Manager};
use tauri_nspanel::{
    CollectionBehavior, ManagerExt, PanelLevel, StyleMask, WebviewWindowExt, tauri_panel,
};

tauri_panel! {
    panel!(TrayPanel {
        config: {
            can_become_key_window: true,
            can_become_main_window: false,
            is_floating_panel: true
        }
    })
}

/// Turns the tray window into the panel. Once, from setup. If it fails, the
/// popover stays a normal window (and won't open over full-screen apps).
pub fn install(app: &AppHandle, label: &str) {
    let Some(w) = app.get_webview_window(label) else {
        return;
    };
    let panel = match w.to_panel::<TrayPanel>() {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "couldn't make the tray window a panel");
            return;
        }
    };
    // Above full-screen windows, like the menu bar's own menus.
    panel.set_level(PanelLevel::Status.value());
    panel.set_collection_behavior(
        CollectionBehavior::new()
            .can_join_all_spaces()
            .full_screen_auxiliary()
            .ignores_cycle()
            .value(),
    );
    if let Err(e) = panel.add_style_mask(StyleMask::empty().nonactivating_panel().value()) {
        tracing::warn!(error = %e, "couldn't stop the tray panel activating Gatehouse");
    }
}

/// Shows the panel and gives it the keyboard without activating Gatehouse.
/// False if there's no panel; then show it as a window.
pub fn show(app: &AppHandle, label: &str) -> bool {
    match app.get_webview_panel(label) {
        Ok(p) => {
            p.show_and_make_key();
            true
        }
        Err(_) => false,
    }
}
