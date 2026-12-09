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
use tauri_nspanel::objc2::rc::Retained;
use tauri_nspanel::objc2::runtime::AnyObject;
use tauri_nspanel::objc2::{class, msg_send};
use tauri_nspanel::objc2_foundation::{NSEdgeInsets, NSPoint, NSRect};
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
/// False if there's no panel; then show it as a window. Call after placing
/// it under the menu bar icon.
pub fn show(app: &AppHandle, label: &str) -> bool {
    match app.get_webview_panel(label) {
        Ok(p) => {
            below_notch(p.as_panel());
            p.show_and_make_key();
            true
        }
        Err(_) => false,
    }
}

/// Moves the panel down, if need be, so its top is below the notch.
///
/// It's placed under the menu bar icon, but on a Mac with a notch the menu
/// bar is taller than the icon, so its top lands in the menu bar, behind
/// the notch. A normal window is kept out of the menu bar by macOS; a panel
/// at status level isn't. The screen's top safe-area inset is the notch's
/// height (0 without one, where placing it under the icon is right).
fn below_notch(panel: &tauri_nspanel::NSPanel) {
    // SAFETY: plain AppKit getters and a setter, on the main thread (every
    // caller runs there), with the types AppKit declares.
    unsafe {
        let frame: NSRect = msg_send![panel, frame];
        let top = frame.origin.y + frame.size.height;
        let mid = frame.origin.x + frame.size.width / 2.0;
        let screens: Retained<AnyObject> = msg_send![class!(NSScreen), screens];
        let count: usize = msg_send![&*screens, count];
        for i in 0..count {
            let screen: Retained<AnyObject> = msg_send![&*screens, objectAtIndex: i];
            let s: NSRect = msg_send![&*screen, frame];
            let on_it = mid >= s.origin.x && mid < s.origin.x + s.size.width;
            let screen_top = s.origin.y + s.size.height;
            if !on_it || top > screen_top + 1.0 || top < s.origin.y {
                continue;
            }
            let insets: NSEdgeInsets = msg_send![&*screen, safeAreaInsets];
            let limit = screen_top - insets.top;
            if insets.top > 0.0 && top > limit {
                let at = NSPoint::new(frame.origin.x, limit);
                let _: () = msg_send![panel, setFrameTopLeftPoint: at];
            }
            return;
        }
    }
}
