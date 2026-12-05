//! Where Gatehouse keeps its files. Platform-specific choices stay in this module.
//!
//! macOS: `~/Library/Application Support/Gatehouse/` (spec section 10).
//! Linux (development only for now): `$XDG_DATA_HOME/Gatehouse/`, usually
//! `~/.local/share/Gatehouse/`.

use std::path::PathBuf;

/// File name of the Unix domain socket inside [`app_support_dir`].
pub const SOCKET_FILE_NAME: &str = "mcp.sock";

/// The app's private directory. Created by the app with mode 0700, never by the sidecar.
///
/// Returns `None` if the platform has no notion of a per-user data directory
/// (for example, `HOME` is unset).
pub fn app_support_dir() -> Option<PathBuf> {
    // On macOS `dirs::data_dir()` is `~/Library/Application Support`.
    dirs::data_dir().map(|d| d.join("Gatehouse"))
}

/// Full path of the socket the sidecar connects to.
pub fn socket_path() -> Option<PathBuf> {
    app_support_dir().map(|d| d.join(SOCKET_FILE_NAME))
}

/// Where the audit log goes unless the user picks another folder:
/// `~/Library/Logs/Gatehouse` on macOS, where Console and log shippers
/// look for an app's logs; `<app_support_dir>/audit` elsewhere.
pub fn default_audit_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir().map(|h| h.join("Library").join("Logs").join("Gatehouse"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        app_support_dir().map(|d| d.join("audit"))
    }
}

/// The per-user settings directory other apps keep their config in:
/// `~/Library/Application Support` on macOS, `~/.config` on Linux.
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_dir()
}
