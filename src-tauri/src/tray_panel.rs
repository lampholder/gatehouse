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
use tauri_nspanel::{CollectionBehavior, ManagerExt, PanelLevel, StyleMask, WebviewWindowExt};

use class::TrayPanel;

/// `tauri_panel!` adds its own `use` lines (`msg_send`, `NSRect`…) to the
/// module it's called in, so it gets a module to itself.
mod class {
    tauri_nspanel::tauri_panel! {
        panel!(TrayPanel {
            config: {
                can_become_key_window: true,
                can_become_main_window: false,
                is_floating_panel: true
            }
        })
    }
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
    round(panel.as_panel());
}

/// The popup's corner radius, matching the card's in CSS.
const RADIUS: f64 = 14.0;

/// Lets AppKit draw the popup's shape: a clear window whose content is
/// clipped to rounded corners, with the system shadow around that shape.
/// A transparent window left to itself gets corners clipped by the web
/// view alone, which look rough, and a shadow that doesn't follow them.
fn round(panel: &tauri_nspanel::NSPanel) {
    // SAFETY: plain AppKit setters with the types AppKit declares, on the
    // main thread (setup runs there).
    unsafe {
        let clear: Retained<AnyObject> = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![panel, setOpaque: false];
        let _: () = msg_send![panel, setBackgroundColor: &*clear];
        let _: () = msg_send![panel, setHasShadow: true];
        let view: Option<Retained<AnyObject>> = msg_send![panel, contentView];
        let Some(view) = view else { return };
        let _: () = msg_send![&*view, setWantsLayer: true];
        let layer: Option<Retained<AnyObject>> = msg_send![&*view, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: RADIUS];
            let _: () = msg_send![&*layer, setMasksToBounds: true];
        }
    }
}

/// Redraws the shadow for the popup's current shape and size. Main thread.
pub fn reshadow(app: &AppHandle, label: &str) {
    if let Ok(p) = app.get_webview_panel(label) {
        // SAFETY: an AppKit call with no arguments, on the main thread.
        unsafe {
            let _: () = msg_send![p.as_panel(), invalidateShadow];
        }
    }
}

/// Shows the panel and gives it the keyboard without activating Gatehouse.
/// False if there's no panel; then show it as a window. Call after placing
/// it under the menu bar icon.
pub fn show(app: &AppHandle, label: &str) -> bool {
    match app.get_webview_panel(label) {
        Ok(p) => {
            below_menu_bar(p.as_panel());
            p.show_and_make_key();
            // SAFETY: an AppKit call with no arguments, on the main thread.
            unsafe {
                let _: () = msg_send![p.as_panel(), invalidateShadow];
            }
            true
        }
        Err(_) => false,
    }
}

/// Moves the panel down, if need be, so its top is below the menu bar.
///
/// It's placed under the menu bar icon, but that placement can put it over
/// the menu bar, and on a Mac with a notch the menu bar is taller than the
/// icon. A normal window is kept out of the menu bar by macOS; a panel at
/// status level isn't, so this does it. The menu bar's height is the
/// largest of: the screen's top safe-area inset (the notch), the strip
/// above its visible frame (the menu bar on a normal desktop), and the
/// status bar's thickness (in a full-screen Space, where the visible frame
/// may reach the top).
fn below_menu_bar(panel: &tauri_nspanel::NSPanel) {
    // SAFETY: plain AppKit getters and a setter, on the main thread (every
    // caller runs there), with the types AppKit declares.
    unsafe {
        let frame: NSRect = msg_send![panel, frame];
        let top = frame.origin.y + frame.size.height;
        let mid = frame.origin.x + frame.size.width / 2.0;
        let bar: Retained<AnyObject> = msg_send![class!(NSStatusBar), systemStatusBar];
        let thickness: f64 = msg_send![&*bar, thickness];
        let screens: Retained<AnyObject> = msg_send![class!(NSScreen), screens];
        let count: usize = msg_send![&*screens, count];
        for i in 0..count {
            let screen: Retained<AnyObject> = msg_send![&*screens, objectAtIndex: i];
            let s: NSRect = msg_send![&*screen, frame];
            if mid < s.origin.x || mid >= s.origin.x + s.size.width {
                continue;
            }
            let screen_top = s.origin.y + s.size.height;
            let visible: NSRect = msg_send![&*screen, visibleFrame];
            let insets: NSEdgeInsets = msg_send![&*screen, safeAreaInsets];
            let menu_bar = insets
                .top
                .max(screen_top - (visible.origin.y + visible.size.height))
                .max(thickness);
            let limit = screen_top - menu_bar;
            if top > limit {
                let at = NSPoint::new(frame.origin.x, limit);
                let _: () = msg_send![panel, setFrameTopLeftPoint: at];
            }
            return;
        }
    }
}
