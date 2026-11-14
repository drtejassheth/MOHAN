//! Med1a triage — content 'triage.ed-instability' v1.0.0 (STG Trauma India pp. 6–7, 56).
//! Missing observations are never treated as normal.
use super::ProtocolRef;
use serde::{Deserialize, Serialize};

pub const TRIAGE_PROTOCOL: ProtocolRef = ProtocolRef { code: "triage.ed-instability", version: "1.0.0" };

pub const TRIAGE_CATEGORIES: &[&str] = &["RED", "YELLOW", "GREEN"];

pub fn triage_target_minutes(cat: &str) -> Option<i64> {
    match cat {
        "RED" => Some(0),
        "YELLOW" => Some(30),
        "GREEN" => Some(60),
        _ => None,
    }
}

pub fn triage_area(cat: &str) -> Option<&'static str> {
    match cat {
        "RED" => Some("red"),
        "YELLOW" => Some("yellow"),
        "GREEN" => Some("green"),
        _ => None,
    }
}

/// Trauma red-category criteria 2–12 (criterion 1 is the vital-sign instability check).
pub const TRAUMA_RED_FLAGS: &[(&str, &str)] = &[
    ("compromised_airway", "Compromised airway / gurgling sounds"),
    ("laboured_breathing", "Laboured breathing"),
    ("gunshot", "Gunshot injury"),
    ("penetrating_torso_neck", "Penetrating injury to thorax, abdomen or neck"),
    ("major_crush", "Major crush injury"),
    ("vascular", "Vascular injury"),
    ("pregnancy", "Pregnancy"),
    ("open_long_bone", "Open long-bone fracture"),
    ("pelvic_fracture", "Pelvic fracture"),
    ("chest_threat", "Flail chest, sucking chest wound, subcutaneous emphysema or pneumothorax"),
    ("dangerous_mechanism", "Dangerous mechanism of injury"),
    ("proximal_amputation", "Traumatic amputation above knee or elbow"),
    ("deteriorating_in_yellow", "Deteriorating while monitored in yellow area"),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TriageVitals {
    #[serde(default)]
    pub spo2: Option<f64>,
    #[serde(default)]
    pub sbp: Option<f64>,
    #[serde(default)]
    pub hr: Option<f64>,
    #[serde(default)]
    pub rr: Option<f64>,
    #[serde(default)]
    pub gcs: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageInput {
    /// 'trauma' | 'medical'
    pub presentation: String,
    #[serde(default)]
    pub age_years: Option<f64>,
    pub vitals: TriageVitals,
    #[serde(default)]
    pub red_flags: Vec<String>,
    /// Assessor's judgement for stable patients; None = not yet stated.
    #[serde(default)]
    pub needs_observation: Option<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TriageSuggestion {
    /// None = assessor must decide
    pub suggested: Option<String>,
    /// 'computed' | 'incomplete' | 'clinical_assessment_required'
    pub status: String,
    pub reasons: Vec<String>,
    pub missing: Vec<String>,
    pub protocol: ProtocolRef,
}

const VITALS: [(&str, &str); 5] = [("spo2", "SpO₂"), ("sbp", "Systolic BP"), ("hr", "Pulse"), ("rr", "Respiratory rate"), ("gcs", "GCS")];

fn get(v: &TriageVitals, k: &str) -> Option<f64> {
    let x = match k {
        "spo2" => v.spo2,
        "sbp" => v.sbp,
        "hr" => v.hr,
        "rr" => v.rr,
        _ => v.gcs,
    };
    x.filter(|x| x.is_finite())
}

/// Formats a number like JavaScript (no trailing ".0").
pub fn num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }
}

pub fn validate_vitals(v: &TriageVitals) -> Vec<String> {
    let mut errs = Vec::new();
    let ranges = [("spo2", 0.0, 100.0), ("sbp", 0.0, 350.0), ("hr", 0.0, 350.0), ("rr", 0.0, 120.0), ("gcs", 3.0, 15.0)];
    for (k, lo, hi) in ranges {
        let raw = match k {
            "spo2" => v.spo2,
            "sbp" => v.sbp,
            "hr" => v.hr,
            "rr" => v.rr,
            _ => v.gcs,
        };
        if let Some(x) = raw {
            if !x.is_finite() || x < lo || x > hi {
                let label = VITALS.iter().find(|(id, _)| *id == k).unwrap().1;
                errs.push(format!("{label} must be between {} and {}", num(lo), num(hi)));
            }
        }
    }
    errs
}

pub fn suggest_triage(input: &TriageInput) -> TriageSuggestion {
    let v = &input.vitals;
    let mut reasons = Vec::new();
    if let Some(x) = get(v, "spo2").filter(|x| *x < 90.0) {
        reasons.push(format!("SpO₂ {}% (<90)", num(x)));
    }
    if let Some(x) = get(v, "sbp").filter(|x| *x < 90.0) {
        reasons.push(format!("SBP {} mmHg (<90)", num(x)));
    }
    if let Some(x) = get(v, "hr").filter(|x| *x > 100.0) {
        reasons.push(format!("Pulse {}/min (>100)", num(x)));
    }
    if let Some(x) = get(v, "rr").filter(|x| *x > 24.0) {
        reasons.push(format!("RR {}/min (>24)", num(x)));
    }
    if let Some(x) = get(v, "gcs").filter(|x| *x <= 12.0) {
        reasons.push(format!("GCS {} (≤12)", num(x)));
    }
    if let (Some(age), Some(sbp)) = (input.age_years.filter(|a| a.is_finite()), get(v, "sbp")) {
        if age > 65.0 && (90.0..110.0).contains(&sbp) {
            reasons.push(format!("Age >65 with SBP {} mmHg (<110 — geriatric shock)", num(sbp)));
        }
    }
    for f in &input.red_flags {
        // Airway/breathing flags are ABCD instability and apply to all presentations; the rest are trauma-specific.
        let general = matches!(f.as_str(), "compromised_airway" | "laboured_breathing" | "deteriorating_in_yellow");
        if let Some((_, label)) = TRAUMA_RED_FLAGS.iter().find(|(id, _)| id == f) {
            if general || input.presentation == "trauma" {
                reasons.push((*label).to_string());
            }
        }
    }
    let mk = |suggested: Option<&str>, status: &str, reasons: Vec<String>, missing: Vec<String>| TriageSuggestion {
        suggested: suggested.map(String::from),
        status: status.into(),
        reasons,
        missing,
        protocol: TRIAGE_PROTOCOL,
    };
    if !reasons.is_empty() {
        return mk(Some("RED"), "computed", reasons, vec![]);
    }
    let missing: Vec<String> = VITALS.iter().filter(|(k, _)| get(v, k).is_none()).map(|(_, l)| l.to_string()).collect();
    if !missing.is_empty() {
        return mk(None, "incomplete", vec!["No red criterion among the observations recorded".into()], missing);
    }
    if input.presentation == "medical" {
        return mk(
            None,
            "clinical_assessment_required",
            vec!["ABCD stable by STG criteria. The source triage scale is trauma-specific — assign YELLOW/GREEN (or RED) by clinical assessment.".into()],
            vec![],
        );
    }
    match input.needs_observation {
        None => mk(None, "incomplete", vec!["ABCD stable — state whether investigation/observation is needed".into()], vec!["Observation need".into()]),
        Some(true) => mk(Some("YELLOW"), "computed", vec!["Stable ABCD; requires investigation and/or observation".into()], vec![]),
        Some(false) => mk(Some("GREEN"), "computed", vec!["Stable ABCD with minor injuries only".into()], vec![]),
    }
}
