//! Development-local identity only. Production uses an OIDC provider (Adm3a); MOHAN never stores biometrics.
//! Hash format is compatible with the earlier TypeScript server: `scrypt$N$r$p$<salt b64>$<hash b64>`.
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rand::RngCore;
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const LOG_N: u8 = 14; // N = 16384
const R: u32 = 8;
const P: u32 = 1;
const LEN: usize = 64;

pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    let params = scrypt::Params::new(LOG_N, R, P, LEN).expect("valid scrypt params");
    let mut dk = vec![0u8; LEN];
    scrypt::scrypt(password.as_bytes(), &salt, &params, &mut dk).expect("scrypt");
    format!("scrypt${}${R}${P}${}${}", 1u32 << LOG_N, STANDARD.encode(salt), STANDARD.encode(dk))
}

pub fn verify_password(password: &str, stored: Option<&str>) -> bool {
    let Some(stored) = stored else { return false };
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 6 || parts[0] != "scrypt" {
        return false;
    }
    let (Ok(n), Ok(r), Ok(p)) = (parts[1].parse::<u64>(), parts[2].parse::<u32>(), parts[3].parse::<u32>()) else { return false };
    if !n.is_power_of_two() || n < 2 || n > (1 << 20) {
        return false;
    }
    let (Ok(salt), Ok(expected)) = (STANDARD.decode(parts[4]), STANDARD.decode(parts[5])) else { return false };
    let Ok(params) = scrypt::Params::new(n.trailing_zeros() as u8, r, p, expected.len()) else { return false };
    let mut dk = vec![0u8; expected.len()];
    if scrypt::scrypt(password.as_bytes(), &salt, &params, &mut dk).is_err() {
        return false;
    }
    dk.ct_eq(&expected).into()
}

pub fn sha256(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// 256-bit random bearer token (base64url).
pub fn new_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

/// Deterministic JSON (sorted keys, nulls in objects kept) so hashes survive jsonb key reordering.
/// Matches JavaScript `JSON.stringify` for the strings and numbers MOHAN stores.
pub fn stable_stringify(v: &Value) -> String {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            let parts: Vec<String> =
                keys.iter().map(|k| format!("{}:{}", serde_json::to_string(k).unwrap(), stable_stringify(&o[k.as_str()]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(stable_stringify).collect::<Vec<_>>().join(",")),
        Value::Number(n) => {
            // JS prints integral floats without ".0".
            match n.as_f64() {
                Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
                _ => n.to_string(),
            }
        }
        other => serde_json::to_string(other).unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_round_trip() {
        let h = hash_password("correct horse");
        assert!(verify_password("correct horse", Some(&h)));
        assert!(!verify_password("wrong", Some(&h)));
        assert!(!verify_password("x", None));
    }

    #[test]
    fn stable_stringify_sorts_keys() {
        let v: Value = serde_json::from_str(r#"{"b":1,"a":[2.0,{"d":null,"c":"x"}]}"#).unwrap();
        assert_eq!(stable_stringify(&v), r#"{"a":[2,{"c":"x","d":null}],"b":1}"#);
    }
}
