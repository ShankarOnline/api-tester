//! Secrets from the operating system's keychain: `{{keychain.NAME}}`.
//!
//! The keychain is where the system keeps passwords, encrypted and
//! unlocked when you sign in: Keychain on macOS, Credential Manager on
//! Windows, and the Secret Service (GNOME Keyring, KWallet) on Linux. A
//! secret kept there is in no file at all, so it can't be committed.
//!
//! `hermetic keychain set NAME` stores one (under the service name
//! `hermetic`), and `{{keychain.NAME}}` uses it in any request. A machine
//! with no keychain (a server, a container, most CI) says so: use a
//! `.env` file or an environment variable there.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context, Result, anyhow};
use keyring_core::{CredentialStore, Entry};

/// `{{keychain.NAME}}` is the keychain's secret NAME.
pub const PREFIX: &str = "keychain.";

/// What Hermetic's secrets are filed under in the keychain.
const SERVICE: &str = "hermetic";

/// Set by tests, to use a keychain in memory.
pub(crate) static STORE: Mutex<Option<Arc<CredentialStore>>> = Mutex::new(None);

/// Secrets already read, so a run asks the keychain once for each.
static READ: LazyLock<Mutex<HashMap<String, Option<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// This system's keychain.
fn system_store() -> keyring_core::Result<Arc<CredentialStore>> {
    #[cfg(target_os = "macos")]
    let store = apple_native_keyring_store::keychain::Store::new()?;
    #[cfg(windows)]
    let store = windows_native_keyring_store::Store::new()?;
    #[cfg(all(unix, not(target_os = "macos")))]
    let store = zbus_secret_service_keyring_store::Store::new()?;
    Ok(store)
}

/// Runs `f` with the entry for `name`, on a thread of its own: the
/// keychain calls block, and on Linux must not run inside the async
/// runtime the rest of Hermetic uses.
fn with_entry<T: Send + 'static>(
    name: &str,
    f: impl FnOnce(&Entry) -> keyring_core::Result<T> + Send + 'static,
) -> Result<T> {
    if name.is_empty() || !crate::vars::is_valid_name(name) {
        anyhow::bail!("bad keychain name {name:?}: use letters, digits, _ , - and .");
    }
    let test_store = STORE.lock().expect("keychain store").clone();
    let name = name.to_string();
    let result = std::thread::spawn(move || {
        let store = match test_store {
            Some(store) => store,
            None => system_store()?,
        };
        f(&Entry::new_in_store(&store, SERVICE, &name)?)
    })
    .join()
    .map_err(|_| anyhow!("the keychain stopped unexpectedly"))?;
    result.map_err(explain)
}

/// A keychain error in plain words.
fn explain(error: keyring_core::Error) -> anyhow::Error {
    use keyring_core::Error;
    match error {
        Error::NoStorageAccess(e) | Error::PlatformFailure(e) => anyhow!(
            "the keychain isn't available here ({e}): use a .env file or an environment variable instead"
        ),
        other => anyhow!("the keychain said: {other}"),
    }
}

/// The secret `name`, or None if the keychain has none by that name.
pub fn get(name: &str) -> Result<Option<String>> {
    if let Some(known) = READ.lock().expect("keychain cache").get(name) {
        return Ok(known.clone());
    }
    let value = with_entry(name, |entry| match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(e) => Err(e),
    })?;
    READ.lock()
        .expect("keychain cache")
        .insert(name.to_string(), value.clone());
    Ok(value)
}

/// Stores (or replaces) the secret `name`.
pub fn set(name: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        anyhow::bail!("no value given for {name}");
    }
    let secret = value.to_string();
    with_entry(name, move |entry| entry.set_password(&secret))
        .with_context(|| format!("couldn't store {name}"))?;
    READ.lock().expect("keychain cache").remove(name);
    Ok(())
}

/// Removes the secret `name`. False if there was none.
pub fn remove(name: &str) -> Result<bool> {
    let removed = with_entry(name, |entry| match entry.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring_core::Error::NoEntry) => Ok(false),
        Err(e) => Err(e),
    })?;
    READ.lock().expect("keychain cache").remove(name);
    Ok(removed)
}

/// Uses a keychain in memory, for tests.
#[cfg(test)]
pub(crate) fn use_memory() {
    let mut store = STORE.lock().expect("keychain store");
    if store.is_none() {
        let mock: Arc<CredentialStore> = keyring_core::mock::Store::new().expect("a mock store");
        *store = Some(mock);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vars::{Vars, is_set, render};

    #[test]
    fn set_use_and_remove() {
        use_memory();
        assert_eq!(get("kc_test_token").unwrap(), None);
        assert!(!is_set("keychain.kc_test_token", &Vars::new()));
        set("kc_test_token", "s3cret").unwrap();
        assert_eq!(get("kc_test_token").unwrap().as_deref(), Some("s3cret"));
        // In a request, like any variable.
        assert!(is_set("keychain.kc_test_token", &Vars::new()));
        assert_eq!(
            render("Bearer {{keychain.kc_test_token}}", &Vars::new()).unwrap(),
            "Bearer s3cret"
        );
        assert!(remove("kc_test_token").unwrap());
        assert!(!remove("kc_test_token").unwrap());
        let err = render("{{keychain.kc_test_token}}", &Vars::new()).unwrap_err();
        assert!(
            format!("{err:#}").contains("hermetic keychain set kc_test_token"),
            "{err:#}"
        );
        assert!(set("bad name", "x").is_err());
        assert!(set("kc_empty", "").is_err());
    }
}
