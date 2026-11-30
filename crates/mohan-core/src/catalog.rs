//! The fixed MOHAN ring taxonomy: 4 rings x 4 divisions x 4 subdivisions (a-d).
//! Source of truth: taxonomy/catalog.json (validated by `validate-taxonomy` and by database
//! constraints in the API migrations).
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

pub const CATALOG_JSON: &str = include_str!("../../../taxonomy/catalog.json");

/// name = plain-language display name; formal_name = specification title (requirements tracing).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subdivision {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub formal_name: String,
    pub phase: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Division {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub formal_name: String,
    pub subdivisions: Vec<Subdivision>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ring {
    pub code: String,
    pub name: String,
    pub divisions: Vec<Division>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub catalog_version: String,
    pub rings: Vec<Ring>,
}

pub static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(CATALOG_JSON).expect("taxonomy/catalog.json is valid"));

pub fn ring_catalog_version() -> &'static str {
    &CATALOG.catalog_version
}

pub fn rings() -> &'static [Ring] {
    &CATALOG.rings
}

#[derive(Debug, Clone)]
pub struct SubdivisionRef {
    pub ring: &'static str,
    pub division: &'static str,
    pub sub: &'static Subdivision,
}

pub fn subdivisions() -> impl Iterator<Item = SubdivisionRef> {
    CATALOG.rings.iter().flat_map(|r| {
        r.divisions.iter().flat_map(move |d| {
            d.subdivisions.iter().map(move |s| SubdivisionRef { ring: &r.code, division: &d.code, sub: s })
        })
    })
}

/// Display name of a subdivision ("Med2a" → "OPD"); the code itself if unknown.
pub fn subdivision_name(code: &str) -> String {
    subdivisions().find(|s| s.sub.code == code).map(|s| s.sub.name.clone()).unwrap_or_else(|| code.to_string())
}

/// `Med1a`-style code syntax (ring + division 1-4 + subdivision a-d).
pub fn is_subdivision_code_syntax(code: &str) -> bool {
    let b = code.as_bytes();
    b.len() == 5
        && matches!(&code[..3], "Med" | "Mnt" | "Adm" | "Edu")
        && (b'1'..=b'4').contains(&b[3])
        && (b'a'..=b'd').contains(&b[4])
}

pub fn is_subdivision_code(code: &str) -> bool {
    is_subdivision_code_syntax(code) && subdivisions().any(|s| s.sub.code == code)
}

pub fn find_subdivision(code: &str) -> Option<SubdivisionRef> {
    subdivisions().find(|s| s.sub.code == code)
}

/// Structural validation of a catalog (acceptance scenario #19).
pub struct TaxonomyRow {
    pub ring: String,
    pub division: String,
    pub subdivision: String,
    pub title: String,
    pub phase: i64,
}

pub fn validate_catalog(value: &serde_json::Value) -> (Vec<String>, Vec<TaxonomyRow>) {
    const RINGS: [&str; 4] = ["Med", "Mnt", "Adm", "Edu"];
    const SUBS: [char; 4] = ['a', 'b', 'c', 'd'];
    let mut errs = Vec::new();
    let mut rows = Vec::new();
    let mut codes = std::collections::HashSet::new();
    let empty = Vec::new();
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let rings = value.get("rings").and_then(|r| r.as_array()).unwrap_or(&empty);
    if rings.len() != 4 {
        errs.push(format!("expected 4 rings, found {}", rings.len()));
    }
    for (ri, ring) in rings.iter().enumerate() {
        let rc = s(ring, "code");
        if RINGS.get(ri).map(|x| *x != rc).unwrap_or(true) {
            errs.push(format!("ring #{} must be {}, found {}", ri + 1, RINGS.get(ri).unwrap_or(&"(none)"), rc));
        }
        let divs = ring.get("divisions").and_then(|d| d.as_array()).unwrap_or(&empty);
        if divs.len() != 4 {
            errs.push(format!("{rc}: expected 4 divisions, found {}", divs.len()));
        }
        for (di, div) in divs.iter().enumerate() {
            let exp_div = format!("{rc}{}", di + 1);
            let dc = s(div, "code");
            if dc != exp_div {
                errs.push(format!("{rc}: division #{} must be {exp_div}, found {dc}", di + 1));
            }
            if !codes.insert(dc.clone()) {
                errs.push(format!("duplicate code {dc}"));
            }
            let subs = div.get("subdivisions").and_then(|d| d.as_array()).unwrap_or(&empty);
            if subs.len() != 4 {
                errs.push(format!("{dc}: expected 4 subdivisions, found {}", subs.len()));
            }
            for (si, sub) in subs.iter().enumerate() {
                let sc = s(sub, "code");
                if si >= 4 {
                    errs.push(format!("{dc}: fifth branch {sc} is not permitted"));
                } else {
                    let exp = format!("{exp_div}{}", SUBS[si]);
                    if sc != exp {
                        errs.push(format!("{dc}: subdivision #{} must be {exp}, found {sc}", si + 1));
                    }
                }
                if !codes.insert(sc.clone()) {
                    errs.push(format!("duplicate code {sc}"));
                }
                if s(sub, "name").trim().is_empty() {
                    errs.push(format!("{sc}: missing name"));
                }
                let formal = sub.get("formalName");
                if let Some(f) = formal {
                    if f.as_str().map(|x| x.trim().is_empty()).unwrap_or(true) {
                        errs.push(format!("{sc}: empty formalName"));
                    }
                }
                let phase = sub.get("phase").and_then(|p| p.as_i64());
                if !matches!(phase, Some(0..=7)) || !sub.get("phase").map(|p| p.is_i64() || p.is_u64()).unwrap_or(false) {
                    errs.push(format!("{sc}: phase must be 0-7"));
                }
                rows.push(TaxonomyRow {
                    ring: rc.clone(),
                    division: dc.clone(),
                    subdivision: sc.clone(),
                    title: formal.and_then(|f| f.as_str()).map(String::from).unwrap_or_else(|| s(sub, "name")),
                    phase: phase.unwrap_or(-1),
                });
            }
        }
    }
    (errs, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_4x4x4_and_valid() {
        let v: serde_json::Value = serde_json::from_str(CATALOG_JSON).unwrap();
        let (errs, rows) = validate_catalog(&v);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(rows.len(), 64);
        assert_eq!(subdivisions().count(), 64);
        assert!(is_subdivision_code("Med1a"));
        assert!(!is_subdivision_code("Med5a"));
        assert!(!is_subdivision_code("Med1e"));
    }

    #[test]
    fn rejects_a_fifth_branch() {
        let mut v: serde_json::Value = serde_json::from_str(CATALOG_JSON).unwrap();
        let subs = v["rings"][0]["divisions"][0]["subdivisions"].as_array_mut().unwrap();
        subs.push(serde_json::json!({"code": "Med1e", "name": "x", "phase": 1}));
        let (errs, _) = validate_catalog(&v);
        assert!(errs.iter().any(|e| e.contains("fifth branch")), "{errs:?}");
    }
}
