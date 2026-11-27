//! `.radha` share files from the RADHA patient app (format: RADHA's docs/share-format.md, version 1).
//!
//! The patient's app encrypts their profile and reports with a 12-character share code:
//! scrypt(N=2^15, r=8, p=1) → 256-bit key, AES-256-GCM (AAD "radha-share/1") over gzipped JSON.
//! MOHAN decrypts on import and encrypts a new file (role "doctor") when the doctor sends changes back.
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use rand::{Rng, RngCore};
use serde_json::{Value, json};
use std::io::{Read, Write};

pub const FORMAT: &str = "radha-share";
pub const PAYLOAD_FORMAT: &str = "radha-share-payload";
pub const VERSION: i64 = 1;
const AAD: &[u8] = b"radha-share/1";
const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"; // Crockford base 32
const LOG_N: u8 = 15;
const R: u32 = 8;
const P: u32 = 1;
/// Upper bound for a decompressed payload (protects the server from a gzip bomb).
const MAX_PLAIN: u64 = 64 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub enum ShareError {
    NotAShareFile,
    UnsupportedVersion(i64),
    Damaged(&'static str),
    BadCode,
    WrongCodeOrDamaged,
}

impl std::fmt::Display for ShareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShareError::NotAShareFile => write!(f, "This is not a RADHA share file."),
            ShareError::UnsupportedVersion(v) => write!(f, "This share file uses format version {v}; MOHAN reads version {VERSION}."),
            ShareError::Damaged(what) => write!(f, "The share file is incomplete or damaged ({what})."),
            ShareError::BadCode => write!(f, "A share code has 12 letters and digits, for example K7Q2-9MXR-4TBW."),
            ShareError::WrongCodeOrDamaged => write!(f, "Wrong code, or the file is damaged."),
        }
    }
}

/// What the person typed → the 12-character password: no spaces or dashes, upper case, O→0, I/L→1.
pub fn normalise_code(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            u => u,
        })
        .collect()
}

pub fn valid_code(input: &str) -> bool {
    let c = normalise_code(input);
    c.len() == 12 && c.bytes().all(|b| ALPHABET.contains(&b))
}

/// "K7Q29MXR4TBW" → "K7Q2-9MXR-4TBW"
pub fn format_code(code: &str) -> String {
    let c = normalise_code(code);
    c.as_bytes().chunks(4).map(|ch| String::from_utf8_lossy(ch).into_owned()).collect::<Vec<_>>().join("-")
}

pub fn new_code() -> String {
    let mut rng = rand::thread_rng();
    (0..12).map(|_| ALPHABET[rng.gen_range(0..32)] as char).collect()
}

fn derive_key(code: &str, salt: &[u8], log_n: u8, r: u32, p: u32) -> Result<[u8; 32], ShareError> {
    let params = scrypt::Params::new(log_n, r, p, 32).map_err(|_| ShareError::Damaged("key settings"))?;
    let mut key = [0u8; 32];
    scrypt::scrypt(normalise_code(code).as_bytes(), salt, &params, &mut key).map_err(|_| ShareError::Damaged("key settings"))?;
    Ok(key)
}

fn b64(v: &Value, what: &'static str) -> Result<Vec<u8>, ShareError> {
    STANDARD.decode(v.as_str().ok_or(ShareError::Damaged(what))?).map_err(|_| ShareError::Damaged(what))
}

/// Check that a parsed file is a share envelope this version reads.
pub fn check_envelope(env: &Value) -> Result<(), ShareError> {
    if env["format"] != FORMAT {
        return Err(ShareError::NotAShareFile);
    }
    let v = env["version"].as_i64().unwrap_or(-1);
    if v != VERSION {
        return Err(ShareError::UnsupportedVersion(v));
    }
    if env["cipher"]["name"] != "AES-256-GCM" || !env["ciphertext"].is_string() || !env["kdf"]["salt"].is_string() || !env["cipher"]["iv"].is_string() {
        return Err(ShareError::Damaged("encryption fields"));
    }
    Ok(())
}

/// Decrypt an envelope with the share code → the payload.
pub fn decrypt(env: &Value, code: &str) -> Result<Value, ShareError> {
    check_envelope(env)?;
    if !valid_code(code) {
        return Err(ShareError::BadCode);
    }
    let kdf = &env["kdf"];
    if kdf["name"] != "scrypt" {
        return Err(ShareError::Damaged("key derivation"));
    }
    let n = kdf["N"].as_u64().unwrap_or(0);
    if !n.is_power_of_two() || !(1024..=(1 << 20)).contains(&n) {
        return Err(ShareError::Damaged("key settings"));
    }
    let r = kdf["r"].as_u64().filter(|r| (1..=16).contains(r)).ok_or(ShareError::Damaged("key settings"))? as u32;
    let p = kdf["p"].as_u64().filter(|p| (1..=4).contains(p)).ok_or(ShareError::Damaged("key settings"))? as u32;
    let key = derive_key(code, &b64(&kdf["salt"], "salt")?, n.trailing_zeros() as u8, r, p)?;
    let iv = b64(&env["cipher"]["iv"], "iv")?;
    if iv.len() != 12 {
        return Err(ShareError::Damaged("iv"));
    }
    let data = b64(&env["ciphertext"], "ciphertext")?;
    let aad = env["cipher"]["aad"].as_str().map(str::as_bytes).unwrap_or(AAD);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| ShareError::Damaged("key"))?;
    let plain = cipher.decrypt(Nonce::from_slice(&iv), Payload { msg: &data, aad }).map_err(|_| ShareError::WrongCodeOrDamaged)?;
    let json_bytes = if env["compression"] == "gzip" {
        let mut out = Vec::new();
        GzDecoder::new(&plain[..]).take(MAX_PLAIN).read_to_end(&mut out).map_err(|_| ShareError::Damaged("compression"))?;
        out
    } else {
        plain
    };
    let payload: Value = serde_json::from_slice(&json_bytes).map_err(|_| ShareError::Damaged("contents"))?;
    if payload["format"] != PAYLOAD_FORMAT {
        return Err(ShareError::Damaged("contents"));
    }
    Ok(payload)
}

/// Encrypt a payload into a new envelope with a fresh code. Returns (envelope, code).
pub fn encrypt(payload: &Value, created_by: Value, share_id: &str) -> (Value, String) {
    let code = new_code();
    let mut rng = rand::thread_rng();
    let (mut salt, mut iv) = ([0u8; 16], [0u8; 12]);
    rng.fill_bytes(&mut salt);
    rng.fill_bytes(&mut iv);
    let key = derive_key(&code, &salt, LOG_N, R, P).expect("fixed scrypt settings are valid");
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&serde_json::to_vec(payload).expect("payload serialises")).expect("gzip to memory");
    let plain = gz.finish().expect("gzip to memory");
    let cipher = Aes256Gcm::new_from_slice(&key).expect("32-byte key");
    let data = cipher.encrypt(Nonce::from_slice(&iv), Payload { msg: &plain, aad: AAD }).expect("aes-gcm encrypt");
    let reports = payload["reports"].as_array().map(Vec::len).unwrap_or(0);
    let documents = payload["documents"].as_array().map(Vec::len).unwrap_or(0);
    let env = json!({
        "format": FORMAT,
        "version": VERSION,
        "shareId": share_id,
        "createdAt": crate::platform::audit::iso_ms(chrono::Utc::now()),
        "createdBy": created_by,
        "contents": { "reports": reports, "documents": documents },
        "kdf": { "name": "scrypt", "N": 1u64 << LOG_N, "r": R, "p": P, "dkLen": 32, "salt": STANDARD.encode(salt) },
        "cipher": { "name": "AES-256-GCM", "iv": STANDARD.encode(iv), "tagLength": 16, "aad": "radha-share/1" },
        "compression": "gzip",
        "ciphertext": STANDARD.encode(data),
    });
    (env, format_code(&code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        assert_eq!(normalise_code(" k7q2-9mxr 4tbo "), "K7Q29MXR4TB0");
        assert!(valid_code("K7Q2-9MXR-4TBW"));
        assert!(!valid_code("K7Q2-9MXR"));
        assert!(!valid_code("K7Q2-9MXR-4TBU")); // U is not in the alphabet
        assert_eq!(format_code("k7q29mxr4tbw"), "K7Q2-9MXR-4TBW");
        assert!(valid_code(&new_code()));
    }

    /// A file made by the RADHA app itself (synthetic demo patient) opens here.
    #[test]
    fn reads_a_file_made_by_radha() {
        let env: Value = serde_json::from_str(include_str!("../tests/fixtures/radha-demo.radha")).unwrap();
        let p = decrypt(&env, include_str!("../tests/fixtures/radha-demo.code")).unwrap();
        assert_eq!(p["patient"]["name"], "Ramesh Kumar Patel");
        assert_eq!(p["reports"].as_array().unwrap().len(), 2);
        assert!(p["patient"]["record"]["waistCm"].is_number());
        assert!(p["dictionary"]["biomarkers"]["hba1c"].is_object());
    }

    #[test]
    fn round_trip_and_wrong_code() {
        let payload = json!({ "format": PAYLOAD_FORMAT, "version": 1, "patient": { "name": "Synthetic" }, "reports": [], "documents": [] });
        let (env, code) = encrypt(&payload, json!({ "app": "MOHAN", "role": "doctor" }), "s1");
        assert!(!env.to_string().contains("Synthetic"));
        assert_eq!(decrypt(&env, &code.to_lowercase()).unwrap(), payload);
        let other = if code.starts_with('A') { format!("B{}", &code[1..]) } else { format!("A{}", &code[1..]) };
        assert_eq!(decrypt(&env, &other), Err(ShareError::WrongCodeOrDamaged));
        assert_eq!(check_envelope(&json!({ "format": "radha-share", "version": 2 })), Err(ShareError::UnsupportedVersion(2)));
        assert_eq!(check_envelope(&json!({ "hello": 1 })), Err(ShareError::NotAShareFile));
    }
}
