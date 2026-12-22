//! The user's settings, in `settings.json` in the app directory. Only what
//! the Settings page changes lives here; profiles have their own file.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "settings.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The audit log's folder, if the user chose one. `None` is the
    /// default ([`gatehouse_shared::paths::default_audit_dir`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_dir: Option<PathBuf>,
    /// The Jira group whose members Claude may assign and @mention, with
    /// approval (Jira write handoff, open question 1). Without one,
    /// assigning, reassigning and mentions aren't available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jira_colleagues: Option<ColleagueGroup>,
}

/// A Jira group, on one site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColleagueGroup {
    pub cloud_id: String,
    pub group_id: String,
    pub name: String,
}

pub struct SettingsStore {
    /// `None` keeps settings in memory only.
    path: Option<PathBuf>,
    current: Mutex<Settings>,
}

impl SettingsStore {
    /// Reads the file in `dir`. A missing or unreadable file means the
    /// defaults; an unreadable one is logged and replaced on the next save.
    pub fn load(dir: Option<&Path>) -> Self {
        let path = dir.map(|d| d.join(FILE_NAME));
        let current = path
            .as_ref()
            .and_then(|p| match std::fs::read(p) {
                Ok(bytes) => serde_json::from_slice(&bytes)
                    .inspect_err(|e| tracing::warn!(error = %e, "settings.json unreadable"))
                    .ok(),
                Err(_) => None,
            })
            .unwrap_or_default();
        Self {
            path,
            current: Mutex::new(current),
        }
    }

    pub fn get(&self) -> Settings {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub async fn set(&self, s: Settings) -> std::io::Result<()> {
        if let Some(path) = &self.path {
            let json = serde_json::to_vec_pretty(&s).map_err(std::io::Error::other)?;
            crate::fsutil::write_atomic(path, &json).await?;
        }
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = s;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn saved_settings_load_again() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::load(Some(dir.path()));
        assert_eq!(store.get(), Settings::default());
        let s = Settings {
            audit_dir: Some("/logs/gatehouse".into()),
            ..Settings::default()
        };
        store.set(s.clone()).await.unwrap();
        assert_eq!(SettingsStore::load(Some(dir.path())).get(), s);
        // A broken file means the defaults.
        std::fs::write(dir.path().join(FILE_NAME), b"{nope").unwrap();
        assert_eq!(
            SettingsStore::load(Some(dir.path())).get(),
            Settings::default()
        );
    }
}
