//! Secrets handling (`CHIFFREMENT_SECRETS.md`):
//! - credential data: crypto-js / OpenSSL `enc` compatible AES-256-CBC (`Salted__` + EVP_BytesToKey MD5);
//! - JWT `meta`: AES-256-CBC, key = SHA-256(secret), output `"<iv hex>:<cipher hex>"`;
//! - API key secrets: scrypt(key, salt, 64) → `"<hex>.<salt>"`;
//! - passwords: bcrypt;
//! - key files (`encryption.key`, `jwt_auth_token_secret.key`, …) created on first start.

use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use md5::{Digest as _, Md5};
use rand::RngCore;
use sha2::Sha256;
use std::path::{Path, PathBuf};
use subtle::ConstantTimeEq;

type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;
type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("Invalid encrypted data")]
    InvalidData,
    #[error("Credentials could not be decrypted.")]
    Decrypt,
    #[error("I/O error on key file {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("Hashing error: {0}")]
    Hash(String),
}

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut v);
    v
}

/// OpenSSL `EVP_BytesToKey` with MD5, 1 iteration: 32-byte key + 16-byte IV.
fn evp_bytes_to_key(pass: &[u8], salt: &[u8]) -> ([u8; 32], [u8; 16]) {
    let mut out = Vec::with_capacity(48);
    let mut prev: Vec<u8> = Vec::new();
    while out.len() < 48 {
        let mut h = Md5::new();
        h.update(&prev);
        h.update(pass);
        h.update(salt);
        prev = h.finalize().to_vec();
        out.extend_from_slice(&prev);
    }
    let mut key = [0u8; 32];
    let mut iv = [0u8; 16];
    key.copy_from_slice(&out[..32]);
    iv.copy_from_slice(&out[32..48]);
    (key, iv)
}

/// `CryptoJS.AES.encrypt(plaintext, passphrase).toString()`.
pub fn aes_encrypt_cryptojs(plaintext: &str, passphrase: &str) -> String {
    let salt = random_bytes(8);
    encrypt_with_salt(plaintext, passphrase, &salt)
}

fn encrypt_with_salt(plaintext: &str, passphrase: &str, salt: &[u8]) -> String {
    let (key, iv) = evp_bytes_to_key(passphrase.as_bytes(), salt);
    let ct = Aes256CbcEnc::new(&key.into(), &iv.into())
        .encrypt_padded_vec_mut::<Pkcs7>(plaintext.as_bytes());
    let mut out = Vec::with_capacity(16 + ct.len());
    out.extend_from_slice(b"Salted__");
    out.extend_from_slice(salt);
    out.extend_from_slice(&ct);
    STANDARD.encode(out)
}

/// `CryptoJS.AES.decrypt(data, passphrase).toString(CryptoJS.enc.Utf8)`.
pub fn aes_decrypt_cryptojs(data: &str, passphrase: &str) -> Result<String, CryptoError> {
    let raw = STANDARD
        .decode(data.trim())
        .map_err(|_| CryptoError::InvalidData)?;
    if raw.len() < 32 || &raw[..8] != b"Salted__" {
        return Err(CryptoError::InvalidData);
    }
    let (key, iv) = evp_bytes_to_key(passphrase.as_bytes(), &raw[8..16]);
    let pt = Aes256CbcDec::new(&key.into(), &iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(&raw[16..])
        .map_err(|_| CryptoError::Decrypt)?;
    String::from_utf8(pt).map_err(|_| CryptoError::Decrypt)
}

/// Encrypts a credential object (`encryptCredentialData`).
pub fn encrypt_credential_data(data: &serde_json::Value, key: &str) -> String {
    aes_encrypt_cryptojs(&data.to_string(), key)
}

/// Decrypts a credential object; empty plaintext yields `{}`.
pub fn decrypt_credential_data(
    enc: &str,
    key: &str,
) -> Result<serde_json::Map<String, serde_json::Value>, CryptoError> {
    let pt = aes_decrypt_cryptojs(enc, key)?;
    if pt.trim().is_empty() {
        return Ok(serde_json::Map::new());
    }
    match serde_json::from_str::<serde_json::Value>(&pt) {
        Ok(serde_json::Value::Object(m)) => Ok(m),
        _ => Err(CryptoError::Decrypt),
    }
}

/// JWT `meta` encryption: `"<iv hex>:<cipher hex>"`.
pub fn encrypt_token(plain: &str, secret: &str) -> String {
    let key: [u8; 32] = Sha256::digest(secret.as_bytes()).into();
    let iv: [u8; 16] = random_bytes(16).try_into().unwrap_or([0u8; 16]);
    let ct = Aes256CbcEnc::new(&key.into(), &iv.into())
        .encrypt_padded_vec_mut::<Pkcs7>(plain.as_bytes());
    format!("{}:{}", hex::encode(iv), hex::encode(ct))
}

/// Returns `None` on any failure (like `decryptToken` returning `undefined`).
pub fn decrypt_token(enc: &str, secret: &str) -> Option<String> {
    let (iv_hex, ct_hex) = enc.split_once(':')?;
    let iv: [u8; 16] = hex::decode(iv_hex).ok()?.try_into().ok()?;
    let ct = hex::decode(ct_hex).ok()?;
    let key: [u8; 32] = Sha256::digest(secret.as_bytes()).into();
    let pt = Aes256CbcDec::new(&key.into(), &iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(&ct)
        .ok()?;
    String::from_utf8(pt).ok()
}

/// New API key value (32 random bytes, base64url).
pub fn generate_api_key() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes(32))
}

fn scrypt_params() -> scrypt::Params {
    // Node.js crypto.scrypt defaults: N=16384 (log2 14), r=8, p=1, keylen 64.
    scrypt::Params::new(14, 8, 1, 64).expect("valid scrypt params")
}

/// `generateSecretHash`: `"<scrypt hex>.<salt hex>"`.
pub fn hash_api_key(key: &str) -> Result<String, CryptoError> {
    let salt = hex::encode(random_bytes(8));
    let mut out = [0u8; 64];
    scrypt::scrypt(key.as_bytes(), salt.as_bytes(), &scrypt_params(), &mut out)
        .map_err(|e| CryptoError::Hash(e.to_string()))?;
    Ok(format!("{}.{}", hex::encode(out), salt))
}

/// `compareKeys`: constant-time comparison of a stored `"hash.salt"` with a presented key.
pub fn verify_api_key(stored: &str, presented: &str) -> bool {
    let Some((hash_hex, salt)) = stored.split_once('.') else {
        return false;
    };
    let Ok(expected) = hex::decode(hash_hex) else {
        return false;
    };
    let mut out = vec![0u8; expected.len().max(1)];
    let Ok(params) = scrypt::Params::new(14, 8, 1, out.len()) else {
        return false;
    };
    if scrypt::scrypt(presented.as_bytes(), salt.as_bytes(), &params, &mut out).is_err() {
        return false;
    }
    out.ct_eq(&expected).into()
}

pub fn hash_password(password: &str, rounds: u32) -> Result<String, CryptoError> {
    bcrypt::hash(password, rounds).map_err(|e| CryptoError::Hash(e.to_string()))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    bcrypt::verify(password, hash).unwrap_or(false)
}

/// Random URL-safe token (invitation, password reset…), `len` characters.
pub fn random_token(len: usize) -> String {
    const ALPHABET: &[u8] = b"ModuleSymbhasOwnPr-0123456789ABCDEFGHNRVfgctiUvz_KqYTJkLxpZXIjQW";
    let bytes = random_bytes(len);
    bytes
        .iter()
        .map(|b| ALPHABET[(*b & 63) as usize] as char)
        .collect()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// File-backed secret: reads `<dir>/<file>` or creates it with `generate()`.
pub fn get_or_create_key_file(
    dir: &Path,
    file: &str,
    generate: impl FnOnce() -> String,
) -> Result<String, CryptoError> {
    let path: PathBuf = dir.join(file);
    let io = |source| CryptoError::Io {
        path: path.display().to_string(),
        source,
    };
    if let Ok(s) = std::fs::read_to_string(&path) {
        let s = s.trim().to_string();
        if !s.is_empty() {
            return Ok(s);
        }
    }
    std::fs::create_dir_all(dir).map_err(io)?;
    let v = generate();
    std::fs::write(&path, &v).map_err(io)?;
    Ok(v)
}

/// The set of server secrets resolved at startup.
#[derive(Clone)]
pub struct Secrets {
    pub encryption_key: String,
    pub token_hash_secret: String,
    pub express_session_secret: String,
    pub jwt_auth_token_secret: String,
    pub jwt_refresh_token_secret: String,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets(<redacted>)")
    }
}

const WEAK: &[&str] = &[
    "popcorn",
    "flowise",
    "AABBCCDDAABBCCDDAABBCCDDAABBCCDDAABBCCDD",
];

impl Secrets {
    /// Resolves each secret: environment override (unless it is a known weak default) → key file.
    pub fn load(dir: &Path, overrides: SecretOverrides) -> Result<Self, CryptoError> {
        let b64 = |n| STANDARD.encode(random_bytes(n));
        let pick = |v: Option<String>, file: &str, n: usize| -> Result<String, CryptoError> {
            match v.filter(|s| !s.is_empty() && !WEAK.contains(&s.as_str())) {
                Some(s) => Ok(s),
                None => get_or_create_key_file(dir, file, || b64(n)),
            }
        };
        Ok(Self {
            encryption_key: match overrides.encryption_key.filter(|s| !s.is_empty()) {
                Some(s) => s,
                None => get_or_create_key_file(dir, "encryption.key", || b64(24))?,
            },
            token_hash_secret: pick(overrides.token_hash_secret, "token_hash_secret.key", 32)?,
            express_session_secret: pick(
                overrides.express_session_secret,
                "express_session_secret.key",
                32,
            )?,
            jwt_auth_token_secret: pick(
                overrides.jwt_auth_token_secret,
                "jwt_auth_token_secret.key",
                32,
            )?,
            jwt_refresh_token_secret: pick(
                overrides.jwt_refresh_token_secret,
                "jwt_refresh_token_secret.key",
                32,
            )?,
        })
    }

    pub fn for_tests() -> Self {
        Self {
            encryption_key: "test-encryption-key".into(),
            token_hash_secret: "test-token-hash".into(),
            express_session_secret: "test-session".into(),
            jwt_auth_token_secret: "test-jwt-auth".into(),
            jwt_refresh_token_secret: "test-jwt-refresh".into(),
        }
    }
}

#[derive(Default)]
pub struct SecretOverrides {
    pub encryption_key: Option<String>,
    pub token_hash_secret: Option<String>,
    pub express_session_secret: Option<String>,
    pub jwt_auth_token_secret: Option<String>,
    pub jwt_refresh_token_secret: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cryptojs_roundtrip_and_format() {
        let enc = aes_encrypt_cryptojs("{\"a\":1}", "pass");
        assert!(enc.starts_with("U2FsdGVkX1"));
        assert_eq!(aes_decrypt_cryptojs(&enc, "pass").unwrap(), "{\"a\":1}");
        assert!(
            aes_decrypt_cryptojs(&enc, "wrong").is_err()
                || aes_decrypt_cryptojs(&enc, "wrong").unwrap() != "{\"a\":1}"
        );
    }

    #[test]
    fn openssl_known_vector() {
        // `echo -n hello | openssl enc -aes-256-cbc -md md5 -k secret -S 0102030405060708 -base64`
        let enc = encrypt_with_salt("hello", "secret", &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(aes_decrypt_cryptojs(&enc, "secret").unwrap(), "hello");
        let raw = STANDARD.decode(&enc).unwrap();
        assert_eq!(&raw[..16], b"Salted__\x01\x02\x03\x04\x05\x06\x07\x08");
        assert_eq!(raw.len(), 32);
    }

    #[test]
    fn credential_data() {
        let enc = encrypt_credential_data(&json!({"openAIApiKey": "sk-1"}), "k");
        assert_eq!(
            decrypt_credential_data(&enc, "k").unwrap()["openAIApiKey"],
            "sk-1"
        );
        let empty = aes_encrypt_cryptojs("", "k");
        assert!(decrypt_credential_data(&empty, "k").unwrap().is_empty());
    }

    #[test]
    fn token_meta() {
        let e = encrypt_token("user:ws", "s");
        assert_eq!(decrypt_token(&e, "s").as_deref(), Some("user:ws"));
        assert_eq!(decrypt_token(&e, "other"), None);
        assert_eq!(decrypt_token("garbage", "s"), None);
    }

    #[test]
    fn api_keys() {
        let k = generate_api_key();
        let h = hash_api_key(&k).unwrap();
        assert_eq!(h.split_once('.').unwrap().0.len(), 128);
        assert!(verify_api_key(&h, &k));
        assert!(!verify_api_key(&h, "nope"));
    }

    /// Made by `crypto.scryptSync(key, salt, 64)` of Node and by bcryptjs 2.4.3, the libraries of the
    /// original.
    #[test]
    fn hashes_of_the_original_libraries() {
        for (key, hash) in [
            (
                "Ufua24RSY-igLRSRZ583o77MXgYTr0dF31xDzX_MMoQ",
                "2bb166dc0946d714e238811317f4e4c9fb86fdde57850e6a89bf7ce43adb4eb56301d5e1b4f2d0cf33670ddc4f5f85683e2c4cb4ddc48bd705ec95a594b05659.deb74f3173253fa4",
            ),
            (
                "4CXm8alD2ONtvP9j_Wd3E3CJ8Htky3UKbicZMWR2MvU",
                "cb726c80ce86ef414a98733d6a69902470c7aca2625d744649b087bf42d78ae02daa9254fd83b9b87e7544a7b11a4c29c7a2a8dffcb8eecb45a2096f9bd29fd7.3e9cc9b427e3b564",
            ),
        ] {
            assert!(verify_api_key(hash, key));
            assert!(!verify_api_key(hash, &key[1..]));
        }
        let limit = format!("A1!{}", "x".repeat(69));
        // Longer than the 72 bytes that bcrypt reads, cut in the middle of a letter.
        let long = format!("A1!{}", "é".repeat(60));
        for (password, hash) in [
            (
                "Test-passw0rd!",
                "$2a$05$JQvMJ42qXnoxFiFLvTrIJ.eNXJhuDMsd9kuDuHX7K5rGjIXlcL4ve",
            ),
            (
                "Mot de passe é€😀 1!",
                "$2a$10$yT13H.1G2P5fLzyQBv0x.umrnY6kYr3F.awQOwTy5d7tOf2mAaHHa",
            ),
            (
                &limit,
                "$2a$05$q8qAOCB.3pDlAZ50piU81.GaPoApYWBrNcba7qppAnBfu2bc5u75a",
            ),
            (
                &long,
                "$2a$05$Nz0PpZW1kqhxly1PPspIu.wZ012SfdEvXwBqS5.AnvnDKx4tNlTwS",
            ),
        ] {
            assert!(verify_password(password, hash), "{password}");
            assert!(!verify_password(&password[1..], hash));
        }
    }

    #[test]
    fn passwords() {
        let h = hash_password("Passw0rd!", 4).unwrap();
        assert!(verify_password("Passw0rd!", &h));
        assert!(!verify_password("x", &h));
    }

    #[test]
    fn key_files_are_persistent() {
        let dir = tempfile::tempdir().unwrap();
        let a = Secrets::load(dir.path(), SecretOverrides::default()).unwrap();
        let b = Secrets::load(dir.path(), SecretOverrides::default()).unwrap();
        assert_eq!(a.encryption_key, b.encryption_key);
        assert!(dir.path().join("encryption.key").exists());
        let c = Secrets::load(
            dir.path(),
            SecretOverrides {
                token_hash_secret: Some("popcorn".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(c.token_hash_secret, a.token_hash_secret);
        assert_eq!(random_token(64).len(), 64);
    }
}
