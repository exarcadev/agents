//! Keys the owner pastes in (Artificial Analysis, AIs they added). On a Mac
//! they live in the login Keychain, which only lets the app that saved an
//! item read it without asking. The database holds just a note that there is
//! one. Elsewhere there is no Keychain, so they stay in the database.

use anyhow::{anyhow, Result};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::hub::Hub;

/// Set for each key that is in the Keychain.
const SAVED: &str = "in_keychain:";
/// Set until the plain copies are also gone from the file's unused space.
const SCRUB: &str = "keys_scrub";

/// macOS asked the owner about a key, and they said no.
#[derive(Debug)]
pub struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("macOS was told not to share the saved key, so the app won't ask again until you quit and reopen it. Then choose Always Allow; or paste the key again now")
    }
}

impl std::error::Error for Refused {}

/// Somewhere safe to keep keys, by name.
pub trait KeyStore: Send + Sync {
    /// `None` when there is no such key; an error when it can't be read,
    /// [`Refused`] when that was the owner's choice.
    fn get(&self, name: &str) -> Result<Option<String>>;
    fn set(&self, name: &str, key: &str) -> Result<()>;
    /// Removing a key that isn't there is fine.
    fn delete(&self, name: &str) -> Result<()>;
}

/// The key store and what was read from it since the app started, so macOS
/// is asked once per key.
pub(crate) struct Keys {
    store: Option<Box<dyn KeyStore>>,
    read: Mutex<HashMap<String, String>>,
    /// Keys the owner refused since the app started: not asked for again.
    refused: Mutex<HashSet<String>>,
    /// One change at a time.
    changing: Mutex<()>,
}

impl Keys {
    pub fn new(store: Option<Box<dyn KeyStore>>) -> Self {
        Self { store, read: Default::default(), refused: Default::default(), changing: Default::default() }
    }

    /// Read a key from the store, unless the owner already refused it.
    fn ask(&self, store: &dyn KeyStore, name: &str) -> Result<Option<String>> {
        if self.refused.lock().unwrap().contains(name) {
            return Err(Refused.into());
        }
        let found = store.get(name);
        if found.as_ref().is_err_and(|e| e.is::<Refused>()) {
            self.refused.lock().unwrap().insert(name.to_owned());
        }
        found
    }
}

/// The owner's login Keychain. `service` keeps apart copies of the app that
/// have their own data.
#[cfg(target_os = "macos")]
pub struct Keychain {
    pub service: String,
}

#[cfg(target_os = "macos")]
impl KeyStore for Keychain {
    fn get(&self, name: &str) -> Result<Option<String>> {
        match security_framework::passwords::get_generic_password(&self.service, name) {
            Ok(b) => Ok(Some(String::from_utf8(b)?)),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) if REFUSED.contains(&e.code()) => Err(Refused.into()),
            Err(e) => Err(e.into()),
        }
    }
    fn set(&self, name: &str, key: &str) -> Result<()> {
        // Made anew, never updated: an item keeps the list of apps that may
        // read it, and another program could have made one by this name.
        self.delete(name)?;
        Ok(security_framework::passwords::set_generic_password(&self.service, name, key.as_bytes())?)
    }
    fn delete(&self, name: &str) -> Result<()> {
        match security_framework::passwords::delete_generic_password(&self.service, name) {
            Err(e) if e.code() != NOT_FOUND => Err(e.into()),
            _ => Ok(()),
        }
    }
}

/// errSecItemNotFound
#[cfg(target_os = "macos")]
const NOT_FOUND: i32 = -25300;

/// errSecUserCanceled and errSecAuthFailed: Deny, a wrong password, or Cancel
/// when macOS asks to unlock the Keychain. A locked Keychain that macOS can't
/// ask about right now gives another code, and is tried again.
#[cfg(target_os = "macos")]
const REFUSED: [i32; 2] = [-128, -25293];

impl Hub {
    fn setting(&self, name: &str) -> Option<String> {
        self.store().get_setting(name).ok().flatten().filter(|v| !v.is_empty())
    }

    /// Whether a key is saved. Doesn't read it, so macOS never asks for this.
    pub(crate) fn has_key(&self, name: &str) -> bool {
        self.setting(&format!("{SAVED}{name}")).is_some() || self.setting(name).is_some()
    }

    /// A saved key. An error means there is one, but macOS didn't hand it over.
    pub(crate) fn key(&self, name: &str) -> Result<Option<String>> {
        // A plain copy: no Keychain here, or not moved yet.
        if let Some(k) = self.setting(name) {
            return Ok(Some(k));
        }
        let (Some(store), true) = (&self.keys.store, self.has_key(name)) else { return Ok(None) };
        let read = || self.keys.read.lock().unwrap().get(name).cloned();
        if let Some(k) = read() {
            return Ok(Some(k));
        }
        let _one = self.keys.changing.lock().unwrap();
        // Someone else may have read it while this waited.
        if let Some(k) = read() {
            return Ok(Some(k));
        }
        let found = self.keys.ask(store.as_ref(), name).map_err(|e| {
            if e.is::<Refused>() {
                return e;
            }
            anyhow!("couldn't read the saved key from the Mac's Keychain ({e}). If macOS asks, choose Always Allow; or paste the key again")
        })?;
        match &found {
            Some(k) => drop(self.keys.read.lock().unwrap().insert(name.to_owned(), k.clone())),
            // The owner deleted it in Keychain Access.
            None => self.store().delete_setting(&format!("{SAVED}{name}"))?,
        }
        Ok(found)
    }

    /// Save a key; an empty one removes it. On a Mac it is never written to
    /// the database: when the Keychain refuses, nothing is saved.
    pub(crate) fn save_key(&self, name: &str, key: &str) -> Result<()> {
        let _one = self.keys.changing.lock().unwrap();
        self.save_key_now(name, key.trim())
    }

    fn save_key_now(&self, name: &str, key: &str) -> Result<()> {
        let mark = format!("{SAVED}{name}");
        let Some(store) = &self.keys.store else {
            return if key.is_empty() { self.store().delete_setting(name) } else { self.store().set_setting(name, key) };
        };
        let known = self.keys.read.lock().unwrap().remove(name);
        if key.is_empty() {
            if self.setting(&mark).is_some() {
                store.delete(name).map_err(|e| anyhow!("couldn't remove the key from the Mac's Keychain ({e})"))?;
            }
        } else {
            // Replacing removes the old key first, so keep it to put back.
            let old = known.or_else(|| self.keys.ask(store.as_ref(), name).ok().flatten());
            let lost = if old.is_none() && self.setting(&mark).is_some() { ". The old key may be gone too" } else { "" };
            // The refusal was about the old item.
            self.keys.refused.lock().unwrap().remove(name);
            let saved = match store.set(name, key) {
                Err(e) => Err(anyhow!("couldn't save the key in the Mac's Keychain ({e}), so it wasn't saved{lost}")),
                Ok(()) if store.get(name).ok().flatten().as_deref() == Some(key) => Ok(()),
                Ok(()) => Err(anyhow!("the Mac's Keychain didn't keep the key, so it wasn't saved{lost}")),
            };
            if let Err(e) = saved {
                if let Some(old) = old {
                    let _ = store.set(name, &old);
                }
                return Err(e);
            }
        }
        // The note first: a crash in between leaves the plain copy in use,
        // and the next start moves it again.
        if key.is_empty() {
            self.store().delete_setting(&mark)?;
        } else {
            self.store().set_setting(&mark, "1")?;
            self.keys.read.lock().unwrap().insert(name.to_owned(), key.to_owned());
        }
        self.store().delete_setting(name)
    }

    /// Keys saved by versions before the Keychain: move them there, then
    /// clear what the database file still holds of them. A key that can't be
    /// moved stays where it is and works; the next start tries again.
    pub(crate) fn move_keys(&self) {
        if self.keys.store.is_none() {
            return;
        }
        let _one = self.keys.changing.lock().unwrap();
        let old = self.store().settings_named(&[crate::scores::AA_KEY, crate::others::API_KEY]).unwrap_or_default();
        for (name, key) in old {
            // Also when it's empty: older versions blanked a removed key.
            let _ = self.store().set_setting(SCRUB, "1");
            if key.is_empty() {
                let _ = self.store().delete_setting(&name);
            } else if let Err(e) = self.save_key_now(&name, &key) {
                tracing::warn!("a saved key stays in the database for now: {e:#}");
            }
        }
        if self.setting(SCRUB).is_some() {
            let done = self.store().scrub();
            match done {
                Ok(()) => drop(self.store().delete_setting(SCRUB)),
                Err(e) => tracing::warn!("clearing old copies of keys: {e:#}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A pretend Keychain that can be made to refuse.
    #[derive(Default, Clone)]
    struct Fake(Arc<Mutex<HashMap<String, String>>>, Arc<AtomicBool>);

    impl Fake {
        fn check(&self) -> Result<()> {
            if self.1.load(Ordering::SeqCst) { Err(anyhow!("locked")) } else { Ok(()) }
        }
    }

    impl KeyStore for Fake {
        fn get(&self, name: &str) -> Result<Option<String>> {
            self.check()?;
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, key: &str) -> Result<()> {
            self.check()?;
            self.0.lock().unwrap().insert(name.into(), key.into());
            Ok(())
        }
        fn delete(&self, name: &str) -> Result<()> {
            self.check()?;
            self.0.lock().unwrap().remove(name);
            Ok(())
        }
    }

    /// A Keychain where the owner clicks Deny on one item until it is replaced.
    #[derive(Default, Clone)]
    struct Denies(Arc<AtomicUsize>, Arc<Mutex<Option<String>>>, Arc<AtomicBool>);

    impl KeyStore for Denies {
        fn get(&self, _: &str) -> Result<Option<String>> {
            if let Some(k) = &*self.1.lock().unwrap() {
                return Ok(Some(k.clone()));
            }
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(Refused.into())
        }
        fn set(&self, _: &str, key: &str) -> Result<()> {
            if self.2.load(Ordering::SeqCst) {
                return Err(anyhow!("full"));
            }
            *self.1.lock().unwrap() = Some(key.into());
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_refusal_is_asked_once_until_the_key_is_pasted_again() -> Result<()> {
        let mac = Denies::default();
        let hub = Hub::with_store_and_keys(Store::in_memory()?, None, Some(Box::new(mac.clone()))).await?;
        hub.store().set_setting(&format!("{SAVED}k"), "1")?;
        for _ in 0..3 {
            assert!(hub.key("k").unwrap_err().is::<Refused>());
        }
        assert!(hub.has_key("k"), "refused isn't removed");
        assert_eq!(mac.0.load(Ordering::SeqCst), 1);
        mac.2.store(true, Ordering::SeqCst);
        let e = hub.save_key("k", "new").unwrap_err().to_string();
        assert!(e.contains("old key may be gone"), "{e}");
        // What happened to the item isn't known now, so it is looked at once more.
        assert!(hub.key("k").is_err() && hub.key("k").is_err());
        assert_eq!(mac.0.swap(1, Ordering::SeqCst), 2);
        mac.2.store(false, Ordering::SeqCst);
        hub.save_key("k", "new")?;
        assert_eq!(mac.0.load(Ordering::SeqCst), 1, "replacing it doesn't ask for the old one");
        hub.keys.read.lock().unwrap().clear();
        assert_eq!(hub.key("k")?.as_deref(), Some("new"));
        Ok(())
    }

    #[tokio::test]
    async fn a_locked_keychain_is_tried_again() -> Result<()> {
        let fake = Fake::default();
        let hub = hub(Store::in_memory()?, &fake).await?;
        hub.save_key("k", "one")?;
        hub.keys.read.lock().unwrap().clear();
        fake.1.store(true, Ordering::SeqCst);
        assert!(hub.key("k").is_err());
        fake.1.store(false, Ordering::SeqCst);
        assert_eq!(hub.key("k")?.as_deref(), Some("one"));
        Ok(())
    }

    async fn hub(store: Store, fake: &Fake) -> Result<Arc<Hub>> {
        Hub::with_store_and_keys(store, None, Some(Box::new(fake.clone()))).await
    }

    fn on_disk(db: &std::path::Path, text: &str) -> bool {
        ["", "-wal"].iter().any(|end| {
            let bytes = std::fs::read(format!("{}{end}", db.display())).unwrap_or_default();
            bytes.windows(text.len()).any(|w| w == text.as_bytes())
        })
    }

    #[tokio::test]
    async fn old_keys_move_and_leave_no_copy_in_the_file() -> Result<()> {
        let db = std::env::temp_dir().join(format!("keys-{}.db", uuid::Uuid::new_v4()));
        let other = format!("{}{}", crate::others::API_KEY, uuid::Uuid::new_v4());
        let s = Store::open(&db)?;
        s.set_setting(crate::scores::AA_KEY, "PLAINKEY-one")?;
        s.set_setting(&other, "PLAINKEY-two")?;
        assert!(on_disk(&db, "PLAINKEY"));
        let fake = Fake::default();
        // The Keychain says no: everything keeps working as it was.
        fake.1.store(true, Ordering::SeqCst);
        let hub = hub(s, &fake).await?;
        hub.move_keys();
        assert_eq!(hub.key(&other)?.as_deref(), Some("PLAINKEY-two"));
        fake.1.store(false, Ordering::SeqCst);
        hub.move_keys();
        assert!(!on_disk(&db, "PLAINKEY"));
        assert_eq!(hub.key(&other)?.as_deref(), Some("PLAINKEY-two"));
        assert_eq!(hub.key(crate::scores::AA_KEY)?.as_deref(), Some("PLAINKEY-one"));
        assert!(hub.scores_status().has_aa_key);
        Ok(())
    }

    #[tokio::test]
    async fn a_new_key_goes_only_to_the_keychain() -> Result<()> {
        let fake = Fake::default();
        let hub = hub(Store::in_memory()?, &fake).await?;
        fake.1.store(true, Ordering::SeqCst);
        assert!(hub.save_key("k", "one").is_err());
        assert!(!hub.has_key("k") && hub.setting("k").is_none(), "refused means not saved, and never in the database");
        fake.1.store(false, Ordering::SeqCst);
        hub.save_key("k", " one ")?;
        assert_eq!((hub.key("k")?.as_deref(), hub.setting("k")), (Some("one"), None));
        // Saved, but macOS won't hand it over: an error, not "no key".
        hub.keys.read.lock().unwrap().clear();
        fake.1.store(true, Ordering::SeqCst);
        assert!(hub.has_key("k") && hub.key("k").is_err());
        fake.1.store(false, Ordering::SeqCst);
        hub.save_key("k", "")?;
        assert!(!hub.has_key("k") && fake.0.lock().unwrap().is_empty());
        // Deleted in Keychain Access.
        hub.save_key("k", "two")?;
        fake.0.lock().unwrap().clear();
        hub.keys.read.lock().unwrap().clear();
        assert_eq!(hub.key("k")?, None);
        assert!(!hub.has_key("k"));
        Ok(())
    }

    /// The real login Keychain, with a throwaway item. By hand, on a Mac:
    /// `cargo test -p hub-core the_real_keychain -- --ignored`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn the_real_keychain_keeps_replaces_and_forgets_a_key() -> Result<()> {
        let k = Keychain { service: format!("exarca-agents-test-{}", uuid::Uuid::new_v4()) };
        assert_eq!(k.get("a")?, None);
        k.delete("a")?;
        k.set("a", "one")?;
        k.set("a", "two")?;
        let got = k.get("a");
        k.delete("a")?;
        assert_eq!(got?.as_deref(), Some("two"));
        assert_eq!(k.get("a")?, None);
        Ok(())
    }
}
