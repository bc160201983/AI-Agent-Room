//! Keeps API keys and the keys of other PCs unreadable on disk. Mirrors how Electron's `safeStorage` does it, in the
//! same files, so either app can read what the other saved on Windows.
//!
//! On Windows a random key locks the values, and Windows locks that key to the user's account. It is in the file
//! `Local State`, where Chromium keeps it too. Elsewhere the window hands over a key from the system's keychain.

use crate::model::ProviderId;
use crate::rooms::{Result, message};
use crate::store::Store;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

const FILE: &str = "secrets.enc.json";
/// What Chromium writes before a value locked this way.
const VERSION: &[u8] = b"v10";

pub type Key = [u8; 32];

/// A value as it is on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    pub encrypted: bool,
    pub value: String,
}

/// The key that locks everything else, once it was needed.
#[derive(Default)]
pub struct Vault(OnceLock<Option<Key>>);

/// What to show in place of a saved key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyStatus {
    Missing,
    /// Its first and last letters.
    Saved(String),
    /// Something is saved that can't be opened here, such as a key from another account.
    Locked,
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    // The system's generator only fails when the system itself is broken. Going on with a known key would be worse.
    SystemRandom::new().fill(&mut bytes).expect("the system gives random numbers");
    bytes
}

fn mask(value: &str) -> String {
    let letters: Vec<char> = value.chars().collect();
    if letters.len() <= 8 { "••••••••".into() } else { format!("{}••••{}", letters[..4].iter().collect::<String>(), letters[letters.len() - 4..].iter().collect::<String>()) }
}

fn cipher(key: &Key) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).expect("a key of the right length"))
}

fn lock(key: &Key, text: &str) -> Vec<u8> {
    let nonce = random::<NONCE_LEN>();
    let mut data = text.as_bytes().to_vec();
    cipher(key).seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data).expect("a short text");
    [VERSION, &nonce, &data].concat()
}

fn unlock(key: &Key, data: &[u8]) -> Option<String> {
    let rest = data.strip_prefix(VERSION)?;
    let (nonce, locked) = rest.split_at_checked(NONCE_LEN)?;
    let mut data = locked.to_vec();
    let text = cipher(key).open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::empty(), &mut data).ok()?;
    String::from_utf8(text.to_vec()).ok()
}

impl Store {
    /// Uses a key from the system's keychain. Windows needs none, because it can lock a key by itself.
    pub fn use_key(&self, key: Option<Key>) {
        let _ = self.vault.0.set(key);
    }

    fn key(&self) -> Option<&Key> {
        self.vault.0.get_or_init(|| self.system_key()).as_ref()
    }

    /// Whether what is saved here can be locked.
    pub fn locks_secrets(&self) -> bool {
        self.key().is_some()
    }

    #[cfg(windows)]
    fn system_key(&self) -> Option<Key> {
        const FILE: &str = "Local State";
        const MARK: &[u8] = b"DPAPI";
        let mut state = self.read_object(FILE);
        if let Some(saved) = state.get("os_crypt").and_then(|s| s.get("encrypted_key")).and_then(Value::as_str) {
            let locked = BASE64.decode(saved).ok()?;
            return windows::open(locked.strip_prefix(MARK)?)?.try_into().ok();
        }
        // Another file with this name is Chromium's own and stays as it is.
        if !self.writes() || (state.is_empty() && self.folder().join(FILE).exists()) {
            return None;
        }
        let key = random::<32>();
        let locked = BASE64.encode([MARK, &windows::close(&key)?].concat());
        let place = state.entry("os_crypt").or_insert_with(|| Value::Object(Default::default()));
        place.as_object_mut()?.insert("encrypted_key".into(), locked.into());
        self.write_json(FILE, &state).ok()?;
        Some(key)
    }

    #[cfg(not(windows))]
    fn system_key(&self) -> Option<Key> {
        None
    }

    pub fn seal(&self, text: &str) -> Sealed {
        match self.key() {
            Some(key) => Sealed { encrypted: true, value: BASE64.encode(lock(key, text)) },
            None => Sealed { encrypted: false, value: BASE64.encode(text) },
        }
    }

    pub fn unseal(&self, sealed: &Sealed) -> Option<String> {
        let data = BASE64.decode(&sealed.value).ok()?;
        if sealed.encrypted { unlock(self.key()?, &data) } else { String::from_utf8(data).ok() }
    }

    fn saved_key(&self, id: &ProviderId) -> Option<Sealed> {
        serde_json::from_value(self.read_object(FILE).remove(id.as_str())?).ok()
    }

    pub fn api_key(&self, id: &ProviderId) -> Option<String> {
        self.saved_key(id).and_then(|sealed| self.unseal(&sealed)).filter(|key| !key.is_empty())
    }

    /// Saves a key, or forgets it when there is nothing in it.
    pub fn save_api_key(&self, id: &ProviderId, key: &str) -> Result<()> {
        let _turn = self.one_at_a_time();
        let mut all = self.read_object(FILE);
        if all.is_empty() && self.folder().join(FILE).metadata().is_ok_and(|file| file.len() > 2) {
            return message("The saved API keys could not be read, so nothing was changed. The file is secrets.enc.json.");
        }
        match key.trim() {
            "" => drop(all.remove(id.as_str())),
            key => drop(all.insert(id.as_str().into(), serde_json::to_value(self.seal(key))?)),
        }
        self.write_json(FILE, &all)
    }

    pub fn key_status(&self, id: &ProviderId) -> KeyStatus {
        match self.saved_key(id) {
            None => KeyStatus::Missing,
            Some(sealed) => self.unseal(&sealed).filter(|key| !key.is_empty()).map_or(KeyStatus::Locked, |key| KeyStatus::Saved(mask(&key))),
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() }
    }

    fn take(done: i32, out: CRYPT_INTEGER_BLOB) -> Option<Vec<u8>> {
        if done == 0 || out.pbData.is_null() {
            return None;
        }
        // SAFETY: Windows filled `out` with a buffer of this length, which is freed once, here.
        unsafe {
            let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData.cast());
            Some(data)
        }
    }

    /// Locks data to the user's Windows account.
    pub fn close(data: &[u8]) -> Option<Vec<u8>> {
        let mut out = blob(&[]);
        out.pbData = null_mut();
        // SAFETY: the pointers describe `data` and `out`, which outlive the call. Windows doesn't write to the input.
        let done = unsafe { CryptProtectData(&blob(data), null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        take(done, out)
    }

    pub fn open(data: &[u8]) -> Option<Vec<u8>> {
        let mut out = blob(&[]);
        out.pbData = null_mut();
        // SAFETY: as above.
        let done = unsafe { CryptUnprotectData(&blob(data), null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        take(done, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rooms::Access;
    use std::fs;

    #[test]
    fn locks_and_unlocks() {
        let key = [7; 32];
        let locked = lock(&key, "sk-made-up-1234567890");
        assert!(locked.starts_with(b"v10") && locked.len() == 3 + 12 + 21 + 16);
        assert_eq!(unlock(&key, &locked).as_deref(), Some("sk-made-up-1234567890"));
        assert_ne!(locked, lock(&key, "sk-made-up-1234567890"));
        assert_eq!(unlock(&[8; 32], &locked), None);
        let mut changed = locked.clone();
        changed[20] ^= 1;
        assert_eq!(unlock(&key, &changed), None);
        assert_eq!(unlock(&key, b"v10short"), None);
    }

    #[test]
    fn keeps_a_key_out_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        if cfg!(not(windows)) {
            store.use_key(Some([3; 32]));
        }
        assert_eq!(store.key_status(&ProviderId::Claude), KeyStatus::Missing);
        store.save_api_key(&ProviderId::Claude, "  sk-made-up-1234567890 ").unwrap();
        store.save_api_key(&ProviderId::OpenRouter, "short").unwrap();
        let file = fs::read_to_string(dir.path().join(FILE)).unwrap();
        assert!(!file.contains("made-up") && !file.contains(&BASE64.encode("sk-made-up-1234567890")) && file.contains("\"encrypted\": true"), "{file}");
        assert_eq!(store.key_status(&ProviderId::Claude), KeyStatus::Saved("sk-m••••7890".into()));
        assert_eq!(store.key_status(&ProviderId::OpenRouter), KeyStatus::Saved("••••••••".into()));
        // Another start of the app reads the same key.
        let again = Store::open(dir.path(), Access::ReadWrite);
        if cfg!(not(windows)) {
            again.use_key(Some([3; 32]));
        }
        assert_eq!(again.api_key(&ProviderId::Claude).as_deref(), Some("sk-made-up-1234567890"));
        again.save_api_key(&ProviderId::Claude, " ").unwrap();
        assert_eq!((again.api_key(&ProviderId::Claude), again.api_key(&ProviderId::OpenRouter).as_deref()), (None, Some("short")));
    }

    #[test]
    fn reads_plain_entries_and_leaves_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let entry = |encrypted: bool, value: &str| serde_json::json!({ "encrypted": encrypted, "value": BASE64.encode(value) });
        fs::write(dir.path().join(FILE), serde_json::json!({ "claude": entry(false, "sk-plain-123456"), "gemini": entry(true, "v10 not ours at all, really not") }).to_string()).unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        assert_eq!(store.api_key(&ProviderId::Claude).as_deref(), Some("sk-plain-123456"));
        assert_eq!(store.key_status(&ProviderId::Gemini), KeyStatus::Locked);
        fs::write(dir.path().join(FILE), "{ broken").unwrap();
        assert!(store.save_api_key(&ProviderId::Claude, "new").is_err());
        assert_eq!(fs::read_to_string(dir.path().join(FILE)).unwrap(), "{ broken");
    }

    /// The same steps Electron takes: a key in `Local State`, locked by Windows, and a value locked with it.
    #[cfg(windows)]
    #[test]
    fn opens_what_electron_saved() {
        let dir = tempfile::tempdir().unwrap();
        let key = random::<32>();
        let state = serde_json::json!({ "browser": { "x": 1 }, "os_crypt": { "audit_enabled": true, "encrypted_key": BASE64.encode([b"DPAPI", &windows::close(&key).unwrap()[..]].concat()) } });
        fs::write(dir.path().join("Local State"), state.to_string()).unwrap();
        fs::write(dir.path().join(FILE), serde_json::json!({ "chatgpt": { "encrypted": true, "value": BASE64.encode(lock(&key, "sk-from-electron")) } }).to_string()).unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        assert_eq!(store.api_key(&ProviderId::ChatGpt).as_deref(), Some("sk-from-electron"));
        // Its own file stays the way it was.
        assert_eq!(fs::read_to_string(dir.path().join("Local State")).unwrap(), state.to_string());
    }

    /// Run by hand with a folder the Electron app wrote to: AGENT_ROOM_SEALED=<folder> cargo test -- --ignored
    #[ignore = "needs a folder written by Electron"]
    #[test]
    fn trades_keys_with_electron() {
        let store = Store::open(std::env::var_os("AGENT_ROOM_SEALED").expect("a folder"), Access::ReadWrite);
        assert_eq!(store.api_key(&ProviderId::Claude).as_deref(), Some("sk-made-up-by-electron"));
        store.save_api_key(&ProviderId::Gemini, "made-up-by-rust").unwrap();
    }
}
