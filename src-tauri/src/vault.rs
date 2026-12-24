//! The Vault: clips saved on purpose as `#key`, `#password` or `#token`.
//!
//! Each is encrypted with AES-256-GCM under a key kept in the login Keychain,
//! bound to its clip id. Touch ID (or the Mac password) is asked by this app
//! before anything is decrypted; the Keychain item itself isn't biometric,
//! which would need entitlements. Vault clips have no stored text, so search,
//! combine, tagging models and exports can't reach them.

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, State};

/// Locked again after this long without use.
pub const IDLE: Duration = Duration::from_secs(2 * 60);
/// The tags that send a clip to the Vault.
pub const LABELS: [&str; 3] = ["key", "password", "token"];
#[cfg(target_os = "macos")]
const SERVICE: &str = "dev.mouthpiece.vault";

pub type Key = [u8; 32];

#[derive(Default)]
pub struct VaultState {
    /// Both clocks: `Instant` stands still while the Mac sleeps, and the
    /// wall clock can be set back.
    used: Mutex<Option<(Instant, SystemTime)>>,
    key: Mutex<Option<Key>>,
    /// The last Keychain failure, so capture doesn't prompt on every copy.
    failed: Mutex<Option<(Instant, String)>>,
}

const RETRY_KEY_AFTER: Duration = Duration::from_secs(60);

impl VaultState {
    fn is_open(&self, now: Instant, wall: SystemTime) -> bool {
        self.used.lock().unwrap().is_some_and(|(used, used_wall)| {
            now.saturating_duration_since(used) < IDLE
                && wall.duration_since(used_wall).is_ok_and(|idle| idle < IDLE)
        })
    }

    fn open_now(&self) -> bool {
        self.is_open(Instant::now(), SystemTime::now())
    }

    fn touch(&self) {
        *self.used.lock().unwrap() = Some((Instant::now(), SystemTime::now()));
    }

    fn lock(&self) {
        *self.used.lock().unwrap() = None;
    }
}

fn cipher(key: &Key) -> Result<LessSafeKey, String> {
    UnboundKey::new(&AES_256_GCM, key)
        .map(LessSafeKey::new)
        .map_err(|_| "Couldn't prepare the Vault key.".to_string())
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Couldn't get random bytes.".to_string())?;
    Ok(bytes)
}

pub fn encrypt(key: &Key, id: &str, text: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let nonce: [u8; NONCE_LEN] = random()?;
    let mut data = text.as_bytes().to_vec();
    cipher(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(id.as_bytes()),
            &mut data,
        )
        .map_err(|_| "Couldn't encrypt the clip.".to_string())?;
    Ok((nonce.to_vec(), data))
}

pub fn decrypt(key: &Key, id: &str, nonce: &[u8], data: &[u8]) -> Result<String, String> {
    let failed = || "This Vault clip can't be decrypted with the key on this Mac.".to_string();
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| failed())?;
    let mut data = data.to_vec();
    let plain = cipher(key)?
        .open_in_place(nonce, Aad::from(id.as_bytes()), &mut data)
        .map_err(|_| failed())?;
    String::from_utf8(plain.to_vec()).map_err(|_| failed())
}

/// Lets capture recognize a value that is already in the Vault, so copying it
/// again doesn't put it back in history. Keyed, so it can't be guessed from
/// the database alone.
pub fn fingerprint(key: &Key, text: &str) -> String {
    let tag = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, key),
        text.trim().as_bytes(),
    );
    tag.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The Keychain key, made on first use.
#[cfg(target_os = "macos")]
fn keychain_key() -> Result<Key, String> {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    const NOT_FOUND: i32 = -25300;
    match get_generic_password(SERVICE, "key") {
        // A key of the wrong size is left alone rather than replaced: it may
        // be all that opens existing clips.
        Ok(bytes) => bytes
            .try_into()
            .map_err(|_| "The Vault key in Keychain is damaged.".to_string()),
        Err(err) if err.code() == NOT_FOUND => {
            let key: Key = random()?;
            set_generic_password(SERVICE, "key", &key)
                .map_err(|e| format!("Couldn't save the Vault key to Keychain: {e}"))?;
            Ok(key)
        }
        Err(err) => Err(format!("Couldn't read the Vault key from Keychain: {err}")),
    }
}

#[cfg(not(target_os = "macos"))]
fn keychain_key() -> Result<Key, String> {
    Err("The Vault needs macOS.".to_string())
}

pub fn key(app: &AppHandle) -> Result<Key, String> {
    let state = app.state::<VaultState>();
    let mut cached = state.key.lock().unwrap();
    if let Some(key) = *cached {
        return Ok(key);
    }
    if let Some((at, err)) = state.failed.lock().unwrap().as_ref() {
        if at.elapsed() < RETRY_KEY_AFTER {
            return Err(err.clone());
        }
    }
    match keychain_key() {
        Ok(key) => {
            *cached = Some(key);
            *state.failed.lock().unwrap() = None;
            Ok(key)
        }
        Err(err) => {
            *state.failed.lock().unwrap() = Some((Instant::now(), err.clone()));
            crate::screen_ocr::notice(
                app,
                "Clipboard capture is paused: the Vault key can't be read.".to_string(),
                true,
            );
            Err(err)
        }
    }
}

/// Fails while locked; each successful use restarts the idle timer.
pub fn require_open(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<VaultState>();
    if !state.open_now() {
        return Err("The Vault is locked.".to_string());
    }
    state.touch();
    expire_later(app);
    Ok(())
}

/// Tells windows when the idle time runs out.
fn expire_later(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(IDLE + Duration::from_millis(100));
        if !app.state::<VaultState>().open_now() {
            let _ = app.emit("vault-changed", VaultStatus { unlocked: false });
        }
    });
}

#[derive(Clone, Serialize)]
pub struct VaultStatus {
    pub unlocked: bool,
}

#[tauri::command]
pub fn get_vault_status(state: State<VaultState>) -> VaultStatus {
    VaultStatus {
        unlocked: state.open_now(),
    }
}

#[tauri::command(async)]
pub fn unlock_vault(app: AppHandle) -> Result<VaultStatus, String> {
    crate::popup::authenticate(&app, "open your clipboard Vault")?;
    // Asking again is the way to retry a Keychain that refused.
    *app.state::<VaultState>().failed.lock().unwrap() = None;
    app.state::<VaultState>().touch();
    expire_later(&app);
    let status = VaultStatus { unlocked: true };
    let _ = app.emit("vault-changed", status.clone());
    Ok(status)
}

#[tauri::command]
pub fn lock_vault(app: AppHandle) {
    app.state::<VaultState>().lock();
    let _ = app.emit("vault-changed", VaultStatus { unlocked: false });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_opens_only_with_its_key_and_id() {
        let (key, other) = ([7u8; 32], [8u8; 32]);
        let (nonce, data) = encrypt(&key, "a", "hunter2").unwrap();
        assert!(!data.windows(7).any(|w| w == b"hunter2"));
        assert_eq!(decrypt(&key, "a", &nonce, &data).unwrap(), "hunter2");
        assert!(decrypt(&other, "a", &nonce, &data).is_err());
        assert!(decrypt(&key, "b", &nonce, &data).is_err());
        assert_ne!(encrypt(&key, "a", "hunter2").unwrap().0, nonce);
        assert_eq!(fingerprint(&key, "x\n"), fingerprint(&key, "x"));
        assert_ne!(fingerprint(&key, "x"), fingerprint(&other, "x"));
    }

    #[test]
    fn the_vault_closes_after_two_idle_minutes_of_either_clock() {
        let state = VaultState::default();
        assert!(!state.open_now());
        state.touch();
        let (now, wall) = (Instant::now(), SystemTime::now());
        let (soon, late) = (IDLE - Duration::from_secs(1), IDLE + Duration::from_secs(1));
        assert!(state.is_open(now + soon, wall + soon));
        assert!(!state.is_open(now + late, wall + late));
        // Asleep: only the wall clock moved. Clock set back: closed too.
        assert!(!state.is_open(now, wall + late));
        assert!(!state.is_open(now, wall - late));
        state.lock();
        assert!(!state.open_now());
    }
}
