//! Where the Google refresh token lives: the macOS Keychain, and nowhere else
//! on disk (spec 4.1 step 6, spec 10).
//!
//! Calls may block (macOS can show an access prompt), so callers run them
//! with `spawn_blocking`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Keychain service name for every Gatehouse secret. The account is the
/// Google account's email address.
pub const KEYCHAIN_SERVICE: &str = "io.element.gatehouse";

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, StoreError>;
    fn set(&self, account: &str, secret: &str) -> Result<(), StoreError>;
    /// Deleting something that isn't there is not an error.
    fn delete(&self, account: &str) -> Result<(), StoreError>;
}

/// The platform's secure store: the Keychain on macOS. Other platforms have
/// no secure store yet, so they get an in-memory one and sign-in doesn't
/// survive a restart (fine for Linux development; macOS is the only target).
pub fn platform_store() -> Arc<dyn SecretStore> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(KeychainStore)
    }
    #[cfg(not(target_os = "macos"))]
    {
        tracing::warn!("no secure store on this platform; sign-in won't survive a restart");
        Arc::new(MemoryStore::default())
    }
}

#[cfg(target_os = "macos")]
pub struct KeychainStore;

#[cfg(target_os = "macos")]
impl KeychainStore {
    /// `errSecItemNotFound`.
    const NOT_FOUND: i32 = -25300;
}

#[cfg(target_os = "macos")]
impl SecretStore for KeychainStore {
    fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
        use security_framework::passwords::get_generic_password;
        match get_generic_password(KEYCHAIN_SERVICE, account) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| StoreError("Keychain item isn't text".into())),
            Err(e) if e.code() == Self::NOT_FOUND => Ok(None),
            Err(e) => Err(StoreError(format!("Keychain: {e}"))),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), StoreError> {
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            account,
            secret.as_bytes(),
        )
        .map_err(|e| StoreError(format!("Keychain: {e}")))
    }

    fn delete(&self, account: &str) -> Result<(), StoreError> {
        match security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == Self::NOT_FOUND => Ok(()),
            Err(e) => Err(StoreError(format!("Keychain: {e}"))),
        }
    }
}

/// For tests, and for platforms with no secure store yet.
#[derive(Default)]
pub struct MemoryStore {
    items: Mutex<HashMap<String, String>>,
}

impl MemoryStore {
    fn items(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.items.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
        Ok(self.items().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), StoreError> {
        self.items().insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), StoreError> {
        self.items().remove(account);
        Ok(())
    }
}
