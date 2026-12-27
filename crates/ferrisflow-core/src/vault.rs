//! Envelope encryption for secrets at rest.
//!
//! Every secret is sealed with its own random data key (DEK) using XChaCha20-Poly1305. The data key
//! is then sealed with the master key (KEK), and both travel together in one text value:
//!
//! ```text
//! ffenc:v1:<key id>:<wrapped data key>:<sealed data>
//! ```
//!
//! The master key never touches the database. It comes from `FERRISFLOW_MASTER_KEY` (base64 or hex
//! of 32 bytes), from the file named by `FERRISFLOW_MASTER_KEY_FILE`, or, for a local SQLite store,
//! from a key file that sits beside the database and is created on first use.
//!
//! The key id is an HMAC-SHA256 of the key over a fixed context, so it can be logged and stored
//! without revealing the key. It lets a wrong key be reported as such, and lets a store being
//! rotated open values under the key it is moving away from (`FERRISFLOW_PREVIOUS_MASTER_KEY`, or
//! `<key file>.old`) while it seals under the current one. A `context` string, which callers make
//! from the table, column and row id, is bound to each seal, so a value copied to another row or
//! column no longer opens.

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hmac::{Hmac, Mac as _};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Prefix of every sealed value.
pub const PREFIX: &str = "ffenc:v1:";
/// The environment variable that holds the master key.
pub const KEY_ENV: &str = "FERRISFLOW_MASTER_KEY";
/// Keys being rotated away from, comma separated. Values sealed under them still open and are
/// sealed again under the current key.
pub const PREVIOUS_KEYS_ENV: &str = "FERRISFLOW_PREVIOUS_MASTER_KEY";
/// The environment variable that names a file holding the master key.
pub const KEY_FILE_ENV: &str = "FERRISFLOW_MASTER_KEY_FILE";

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const WRAP_CONTEXT: &[u8] = b"ferrisflow.dek";

/// Why a value could not be sealed, opened or the key loaded.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VaultError {
    #[error("{0}")]
    Key(String),
    #[error("This value was sealed with a different master key (key id {found}, this store has {have}).")]
    WrongKey { found: String, have: String },
    #[error("The stored secret is damaged or was sealed for another place and cannot be opened.")]
    Damaged,
}

/// A key with its public id.
struct Named {
    key: Zeroizing<[u8; KEY_LEN]>,
    id: String,
    /// What the first version of this format used as an id (a bare hash). Values that carry it
    /// still open, and are sealed again under the current id.
    legacy_id: String,
}

impl Named {
    fn new(bytes: [u8; KEY_LEN]) -> Self {
        Self { id: key_id(&bytes), legacy_id: hex(&Sha256::digest(bytes)[..6]), key: Zeroizing::new(bytes) }
    }

    fn matches(&self, id: &str) -> bool {
        id == self.id || id == self.legacy_id
    }
}

/// The first 8 bytes of HMAC-SHA256 keyed by the key over a fixed, versioned context.
fn key_id(key: &[u8; KEY_LEN]) -> String {
    let mut mac = <Hmac<Sha256> as hmac::Mac>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(b"ferrisflow-encryption-key-id-v1");
    hex(&mac.finalize().into_bytes()[..8])
}

/// The master key and the operations built on it.
pub struct Vault {
    current: Named,
    /// Keys being rotated away from: they open, they never seal.
    previous: Vec<Named>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault").field("key_id", &self.current.id).finish_non_exhaustive()
    }
}

/// Whether a stored value is already sealed.
pub fn is_sealed(value: &str) -> bool {
    value.starts_with(PREFIX)
}

/// Where the current master key came from, which decides whether it can be rotated from the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeySource {
    /// `FERRISFLOW_MASTER_KEY`: owned by whoever runs the server, so the app cannot change it.
    Environment,
    /// A key file the app can write.
    File(PathBuf),
    /// A key that lives only as long as the process.
    Ephemeral,
}

impl Vault {
    /// A vault around 32 key bytes.
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self { current: Named::new(bytes), previous: Vec::new() }
    }

    /// Also open values sealed under these keys, so they can be sealed again under the current
    /// one. A key equal to the current one, or to an earlier one in the list, is dropped.
    pub fn with_previous(mut self, keys: Vec<[u8; KEY_LEN]>) -> Self {
        for bytes in keys {
            let key = Named::new(bytes);
            if key.id != self.current.id && self.previous.iter().all(|known| known.id != key.id) {
                self.previous.push(key);
            }
        }
        self
    }

    /// A vault with a new random key. Nothing sealed with it survives the process.
    pub fn ephemeral() -> Self {
        Self::from_bytes(rand::random())
    }

    /// Read a key written as base64 (standard or URL-safe) or as 64 hex digits.
    pub fn from_text(text: &str) -> Result<Self, VaultError> {
        Ok(Self::from_bytes(key_bytes(text)?))
    }

    /// A password for something the server sets up for itself, the same after every restart and
    /// of no use for finding the key.
    pub(crate) fn derived_password(&self, purpose: &str) -> String {
        let mut mac = <Hmac<Sha256> as hmac::Mac>::new_from_slice(self.current.key.as_slice())
            .expect("HMAC accepts keys of any length");
        mac.update(b"ferrisflow-derived-password-v1:");
        mac.update(purpose.as_bytes());
        hex(&mac.finalize().into_bytes())
    }

    /// A short, public name for the key, safe to log and show.
    pub fn key_id(&self) -> &str {
        &self.current.id
    }

    /// Whether a sealed value is in the current form: sealed under the current key, with the
    /// current key id. Anything else should be sealed again.
    pub fn is_current(&self, sealed: &str) -> bool {
        sealed.strip_prefix(PREFIX).and_then(|rest| rest.split(':').next()) == Some(self.current.id.as_str())
    }

    /// Seal `plaintext` for `context`. The result is safe to store as text.
    pub fn seal(&self, plaintext: &[u8], context: &str) -> String {
        let dek: Zeroizing<[u8; KEY_LEN]> = Zeroizing::new(rand::random());
        let data = encrypt(&dek[..], plaintext, context.as_bytes());
        let wrapped = encrypt(&self.current.key[..], &dek[..], WRAP_CONTEXT);
        format!("{PREFIX}{}:{}:{}", self.current.id, URL_SAFE_NO_PAD.encode(wrapped), URL_SAFE_NO_PAD.encode(data))
    }

    /// Seal text.
    pub fn seal_str(&self, plaintext: &str, context: &str) -> String {
        self.seal(plaintext.as_bytes(), context)
    }

    /// Open a sealed value for `context`.
    pub fn open(&self, sealed: &str, context: &str) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let rest = sealed.strip_prefix(PREFIX).ok_or(VaultError::Damaged)?;
        let mut parts = rest.split(':');
        let (Some(id), Some(wrapped), Some(data), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(VaultError::Damaged);
        };
        let Some(key) = std::iter::once(&self.current).chain(&self.previous).find(|key| key.matches(id)) else {
            return Err(VaultError::WrongKey { found: id.to_owned(), have: self.current.id.clone() });
        };
        let wrapped = URL_SAFE_NO_PAD.decode(wrapped).map_err(|_| VaultError::Damaged)?;
        let data = URL_SAFE_NO_PAD.decode(data).map_err(|_| VaultError::Damaged)?;
        let dek = decrypt(&key.key[..], &wrapped, WRAP_CONTEXT).ok_or(VaultError::Damaged)?;
        let plain = decrypt(&dek, &data, context.as_bytes()).ok_or(VaultError::Damaged)?;
        Ok(Zeroizing::new(plain))
    }

    /// Open a sealed text value.
    pub fn open_str(&self, sealed: &str, context: &str) -> Result<Zeroizing<String>, VaultError> {
        let bytes = self.open(sealed, context)?;
        String::from_utf8(bytes.to_vec()).map(Zeroizing::new).map_err(|_| VaultError::Damaged)
    }

    /// The master key for a store: the environment first, then a key file, then (for a local
    /// SQLite store or an in-memory one) a key file created beside the database.
    ///
    /// A server on another database must be given a key: guessing one would make every secret
    /// unreadable the next time the container is replaced.
    pub fn for_store(database_url: &str) -> Result<(Self, KeySource), VaultError> {
        let (vault, file) = if let Some(text) = env_value(KEY_ENV) {
            (Self::from_text(&text)?, None)
        } else if let Some(path) = env_value(KEY_FILE_ENV) {
            let text = std::fs::read_to_string(&path).map_err(|error| {
                VaultError::Key(format!("Could not read the master key file {path}: {error}"))
            })?;
            (Self::from_text(&text)?, Some(PathBuf::from(path)))
        } else if database_url.contains(":memory:") || database_url.contains("mode=memory") {
            return Ok((Self::ephemeral(), KeySource::Ephemeral));
        } else {
            match sqlite_path(database_url) {
                Some(database) => {
                    let file = database.with_extension("key");
                    (Self::from_file_or_create(&file)?, Some(file))
                }
                None => {
                    return Err(VaultError::Key(format!(
                        "Set {KEY_ENV} (or {KEY_FILE_ENV}) so secrets can be stored encrypted. Make a key with `openssl rand -base64 32`."
                    )));
                }
            }
        };
        // Keys being rotated away from: named in the environment, or kept beside the key file as
        // `<key file>.old`.
        let mut previous = Vec::new();
        for text in env_value(PREVIOUS_KEYS_ENV).iter().flat_map(|list| list.split(',')) {
            previous.push(key_bytes(text)?);
        }
        if let Some(file) = &file
            && let Ok(text) = std::fs::read_to_string(old_key_path(file))
        {
            previous.push(key_bytes(&text)?);
        }
        let source = file.map_or(KeySource::Environment, KeySource::File);
        Ok((vault.with_previous(previous), source))
    }

    /// How many keys are being rotated away from.
    pub fn previous_keys(&self) -> usize {
        self.previous.len()
    }

    /// Make a new random master key to replace this one, and write it to `file`. The key in use
    /// goes to `<file>.old` first, so a crash half way leaves both on disk. Returns the vault that
    /// seals under the new key and still opens everything this one opens.
    pub fn rotate_file(&self, file: &Path) -> Result<Vault, VaultError> {
        use base64::engine::general_purpose::STANDARD;
        let fail = |what: &str, error: std::io::Error| {
            VaultError::Key(format!("Could not {what} the master key file {}: {error}", file.display()))
        };
        let new_bytes: [u8; KEY_LEN] = rand::random();
        let old_path = old_key_path(file);
        write_key_file(&old_path, &STANDARD.encode(&self.current.key[..]), true).map_err(|e| fail("keep the old copy of", e))?;
        let next = {
            let mut next = file.as_os_str().to_owned();
            next.push(".next");
            PathBuf::from(next)
        };
        write_key_file(&next, &STANDARD.encode(new_bytes), true).map_err(|e| fail("write", e))?;
        std::fs::rename(&next, file).map_err(|e| fail("replace", e))?;
        let mut previous = vec![*self.current.key];
        previous.extend(self.previous.iter().map(|key| *key.key));
        Ok(Vault::from_bytes(new_bytes).with_previous(previous))
    }

    /// Read the key file, or create it with a new random key readable only by this user.
    pub fn from_file_or_create(path: &Path) -> Result<Self, VaultError> {
        match std::fs::read_to_string(path) {
            Ok(text) => return Self::from_text(&text),
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(VaultError::Key(format!(
                    "Could not read the master key file {}: {error}",
                    path.display()
                )));
            }
            Err(_) => {}
        }
        let bytes: [u8; KEY_LEN] = rand::random();
        write_new_key_file(path, &base64::engine::general_purpose::STANDARD.encode(bytes))?;
        Ok(Self::from_bytes(bytes))
    }
}

fn key_bytes(text: &str) -> Result<[u8; KEY_LEN], VaultError> {
    decode_key(text.trim()).ok_or_else(|| {
        VaultError::Key(
            "The master key must be 32 bytes written as base64 or hex. Make one with `openssl rand -base64 32`."
                .into(),
        )
    })
}

/// The file a key is moved to while a store is being rotated away from it.
fn old_key_path(file: &Path) -> PathBuf {
    let mut old = file.as_os_str().to_owned();
    old.push(".old");
    PathBuf::from(old)
}

/// Write a key file readable only by this user. With `replace`, an existing file is overwritten.
fn write_key_file(path: &Path, text: &str, replace: bool) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if replace {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

fn write_new_key_file(path: &Path, text: &str) -> Result<(), VaultError> {
    let fail = |error: std::io::Error| {
        VaultError::Key(format!("Could not create the master key file {}: {error}", path.display()))
    };
    match write_key_file(path, text, false) {
        Ok(()) => Ok(()),
        // Another process won the race to create it; the caller reads what it wrote.
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(fail(error)),
    }
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.trim().is_empty())
}

/// The file behind a `sqlite://path?options` URL.
fn sqlite_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("sqlite://").or_else(|| url.strip_prefix("sqlite:"))?;
    let path = rest.split('?').next().filter(|path| !path.is_empty())?;
    Some(PathBuf::from(path))
}

fn decode_key(text: &str) -> Option<[u8; KEY_LEN]> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE};
    if text.len() == KEY_LEN * 2 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        let mut bytes = [0u8; KEY_LEN];
        for (index, pair) in text.as_bytes().chunks(2).enumerate() {
            bytes[index] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        return Some(bytes);
    }
    [STANDARD.decode(text), STANDARD_NO_PAD.decode(text), URL_SAFE.decode(text), URL_SAFE_NO_PAD.decode(text)]
        .into_iter()
        .flatten()
        .find_map(|bytes| bytes.try_into().ok())
}

fn encrypt(key: &[u8], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce: [u8; NONCE_LEN] = rand::random();
    let sealed = cipher
        .encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad })
        .expect("XChaCha20-Poly1305 encryption cannot fail for in-memory input");
    [nonce.to_vec(), sealed].concat()
}

fn decrypt(key: &[u8], blob: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    if blob.len() < NONCE_LEN || key.len() != KEY_LEN {
        return None;
    }
    let (nonce, sealed) = blob.split_at(NONCE_LEN);
    let nonce: [u8; NONCE_LEN] = nonce.try_into().ok()?;
    XChaCha20Poly1305::new(key.into())
        .decrypt(&XNonce::from(nonce), Payload { msg: sealed, aad })
        .ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(byte: u8) -> Vault {
        Vault::from_bytes([byte; KEY_LEN])
    }

    #[test]
    fn a_sealed_value_opens_again_and_hides_the_text() {
        let vault = vault(1);
        let sealed = vault.seal_str("sk-live-123", "ai_providers.api_key");
        assert!(is_sealed(&sealed));
        assert!(!sealed.contains("sk-live-123"));
        assert_eq!(&*vault.open_str(&sealed, "ai_providers.api_key").unwrap(), "sk-live-123");
    }

    #[test]
    fn sealing_the_same_text_twice_gives_different_values() {
        let vault = vault(1);
        assert_ne!(vault.seal_str("same", "c"), vault.seal_str("same", "c"));
    }

    #[test]
    fn a_value_does_not_open_for_another_context() {
        let vault = vault(1);
        let sealed = vault.seal_str("secret", "credentials.secret");
        assert_eq!(vault.open_str(&sealed, "variables.value"), Err(VaultError::Damaged));
    }

    #[test]
    fn another_master_key_is_named_as_such() {
        let sealed = vault(1).seal_str("secret", "c");
        assert!(matches!(vault(2).open_str(&sealed, "c"), Err(VaultError::WrongKey { .. })));
    }

    #[test]
    fn a_changed_value_is_refused() {
        let vault = vault(1);
        let sealed = vault.seal_str("secret", "c");
        let mut bytes = sealed.into_bytes();
        let last = bytes.len() - 2;
        bytes[last] = if bytes[last] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(bytes).unwrap();
        assert_eq!(vault.open_str(&tampered, "c"), Err(VaultError::Damaged));
        assert_eq!(vault.open_str("ffenc:v1:nonsense", "c"), Err(VaultError::Damaged));
        assert_eq!(vault.open_str("plain", "c"), Err(VaultError::Damaged));
    }

    #[test]
    fn keys_read_as_base64_or_hex_and_nothing_else() {
        let bytes = [7u8; KEY_LEN];
        let hexed = hex(&bytes);
        let based = base64::engine::general_purpose::STANDARD.encode(bytes);
        assert_eq!(Vault::from_text(&hexed).unwrap().key_id(), Vault::from_bytes(bytes).key_id());
        assert_eq!(Vault::from_text(&format!("{based}\n")).unwrap().key_id(), Vault::from_bytes(bytes).key_id());
        assert!(Vault::from_text("too short").is_err());
        assert!(Vault::from_text(&base64::engine::general_purpose::STANDARD.encode([1u8; 16])).is_err());
    }

    #[test]
    fn the_key_id_is_an_hmac_that_names_the_key_without_revealing_it() {
        let id = vault(1).key_id().to_owned();
        assert_eq!(id.len(), 16);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(id, vault(1).key_id());
        assert_ne!(id, vault(2).key_id());
        assert_ne!(id, hex(&Sha256::digest([1u8; KEY_LEN])[..8]), "not a bare hash of the key");
    }

    #[test]
    fn a_store_being_rotated_opens_old_values_and_seals_under_the_new_key() {
        let old = vault(1);
        let sealed_before = old.seal_str("secret", "c");
        let rotating = vault(2).with_previous(vec![[1u8; KEY_LEN], [2u8; KEY_LEN], [1u8; KEY_LEN]]);
        assert_eq!(&*rotating.open_str(&sealed_before, "c").unwrap(), "secret");
        assert!(!rotating.is_current(&sealed_before), "the old value should be sealed again");
        let sealed_after = rotating.seal_str("secret", "c");
        assert!(rotating.is_current(&sealed_after));
        // After the rotation is finished the old key is dropped and old values are named as such.
        assert!(matches!(vault(2).open_str(&sealed_before, "c"), Err(VaultError::WrongKey { .. })));
        assert_eq!(rotating.previous.len(), 1, "a repeated or current key is not kept twice");
    }

    #[test]
    fn a_value_from_the_first_format_still_opens_and_is_not_current() {
        let bytes = [3u8; KEY_LEN];
        let dek = [9u8; KEY_LEN];
        let legacy_id = hex(&Sha256::digest(bytes)[..6]);
        let sealed = format!(
            "{PREFIX}{legacy_id}:{}:{}",
            URL_SAFE_NO_PAD.encode(encrypt(&bytes, &dek, WRAP_CONTEXT)),
            URL_SAFE_NO_PAD.encode(encrypt(&dek, b"old value", b"c"))
        );
        let vault = Vault::from_bytes(bytes);
        assert_eq!(&*vault.open_str(&sealed, "c").unwrap(), "old value");
        assert!(!vault.is_current(&sealed));
    }

    #[test]
    fn the_debug_output_never_shows_the_key() {
        let shown = format!("{:?}", vault(9));
        assert!(shown.contains("key_id"));
        assert!(!shown.contains("09090909"));
    }

    #[test]
    fn a_local_store_makes_its_key_file_once_and_keeps_it() {
        let dir = std::env::temp_dir().join(format!("ff-vault-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.key");
        let first = Vault::from_file_or_create(&path).unwrap();
        let second = Vault::from_file_or_create(&path).unwrap();
        assert_eq!(first.key_id(), second.key_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_key_file_sits_beside_the_sqlite_database() {
        assert_eq!(
            sqlite_path("sqlite:///data/ferrisflow.db?mode=rwc"),
            Some(PathBuf::from("/data/ferrisflow.db"))
        );
        assert_eq!(sqlite_path("postgres://db/ferrisflow"), None);
    }
}
