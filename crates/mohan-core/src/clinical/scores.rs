//! GCS (score.gcs v1.0.0, STG Trauma pp. 34, 54), haemorrhagic shock class (calc.hemorrhagic-shock-class
//! v1.0.0, STG Trauma pp. 22–24; STP EHS Nepal p. 20) and initial oxygen (calc.oxygen-initial v1.0.0, STP p. 18).
use super::triage::num;
use serde::{Deserialize, Serialize};

/// A GCS component: a score, or `None` for "NT" (non-testable).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GcsComponent {
    Score(i64),
    Nt,
}

impl Serialize for GcsComponent {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            GcsComponent::Score(x) => s.serialize_i64(*x),
            GcsComponent::Nt => s.serialize_str("NT"),
        }
    }
}

impl<'de> Deserialize<'de> for GcsComponent {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::String(s) if s == "NT" => Ok(GcsComponent::Nt),
            serde_json::Value::Number(n) if n.as_i64().is_some() => Ok(GcsComponent::Score(n.as_i64().unwrap())),
            _ => Err(D::Error::custom("GCS component must be an integer or \"NT\"")),
        }
    }
}

impl std::fmt::Display for GcsComponent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GcsComponent::Score(x) => write!(f, "{x}"),
            GcsComponent::Nt => write!(f, "NT"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GcsInput {
    pub e: GcsComponent,
    pub v: GcsComponent,
    pub m: GcsComponent,
    #[serde(default)]
    pub child_under4: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GcsResult {
    pub total: Option<i64>,
    pub text: String,
    /// 'mild' | 'moderate' | 'severe'
    pub severity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub const GCS_EYE: &[(i64, &str)] = &[(4, "Spontaneous"), (3, "To sound"), (2, "To pressure"), (1, "None")];
pub const GCS_VERBAL: &[(i64, &str)] = &[(5, "Oriented"), (4, "Confused"), (3, "Words"), (2, "Sounds"), (1, "None")];
pub const GCS_VERBAL_UNDER4: &[(i64, &str)] = &[
    (5, "Appropriate words / social smile, fixes and follows"),
    (4, "Cries but consolable"),
    (3, "Persistently irritable"),
    (2, "Restless, agitated"),
    (1, "None"),
];
pub const GCS_MOTOR: &[(i64, &str)] =
    &[(6, "Obeys commands"), (5, "Localizing"), (4, "Normal flexion"), (3, "Abnormal flexion"), (2, "Extension"), (1, "None")];

pub fn gcs(input: &GcsInput) -> Result<GcsResult, String> {
    let ok = |x: GcsComponent, max: i64| match x {
        GcsComponent::Nt => true,
        GcsComponent::Score(s) => (1..=max).contains(&s),
    };
    if !ok(input.e, 4) || !ok(input.v, 5) || !ok(input.m, 6) {
        return Err("GCS component out of range".into());
    }
    let text = format!("E{} V{} M{}", input.e, input.v, input.m);
    match (input.e, input.v, input.m) {
        (GcsComponent::Score(e), GcsComponent::Score(v), GcsComponent::Score(m)) => {
            let total = e + v + m;
            let severity = if total <= 8 { "severe" } else if total <= 12 { "moderate" } else { "mild" };
            Ok(GcsResult { total: Some(total), text: format!("{text} = {total}"), severity: Some(severity.into()), note: None })
        }
        _ => Ok(GcsResult {
            total: None,
            text,
            severity: None,
            note: Some("Non-testable component — total not calculated; report components.".into()),
        }),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShockInput {
    #[serde(default)]
    pub estimated_loss_pct: Option<f64>,
    /// mEq/L, expressed as the (negative) base excess value, e.g. -8
    #[serde(default)]
    pub base_deficit: Option<f64>,
    #[serde(default)]
    pub hr: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ShockResult {
    pub shock_class: Option<i64>,
    pub criteria: Vec<String>,
    pub blood_products: String,
    pub mtp_indicated: bool,
}

pub fn shock_class(input: &ShockInput) -> ShockResult {
    const ROMAN: [&str; 5] = ["", "I", "II", "III", "IV"];
    let mut criteria = Vec::new();
    let mut cls = 0;
    let mut bump = |c: usize, why: String| {
        criteria.push(format!("Class {}: {why}", ROMAN[c]));
        cls = cls.max(c);
    };
    if let Some(l) = input.estimated_loss_pct.filter(|x| x.is_finite()) {
        let c = if l > 40.0 { 4 } else if l > 30.0 { 3 } else if l >= 15.0 { 2 } else { 1 };
        bump(c, format!("estimated blood loss {}%", num(l)));
    }
    if let Some(bd) = input.base_deficit.filter(|x| x.is_finite()) {
        let c = if bd <= -10.0 { 4 } else if bd < -6.0 { 3 } else if bd < -2.0 { 2 } else { 1 };
        bump(c, format!("base deficit {} mEq/L", num(bd)));
    }
    if let Some(hr) = input.hr.filter(|x| x.is_finite()) {
        let c = if hr > 140.0 { 4 } else if hr > 120.0 { 3 } else if hr >= 100.0 { 2 } else { 1 };
        bump(c, format!("heart rate {}/min (STP band)", num(hr)));
    }
    if cls == 0 {
        return ShockResult {
            shock_class: None,
            criteria: vec!["Insufficient data — record blood-loss estimate, base deficit or heart rate".into()],
            blood_products: "Assess".into(),
            mtp_indicated: false,
        };
    }
    ShockResult {
        shock_class: Some(cls as i64),
        criteria,
        blood_products: ["", "Monitor", "Possible", "Yes", "Massive transfusion protocol"][cls].into(),
        mtp_indicated: cls >= 3,
    }
}

/// (id, label, blood loss, blood need, surgery)
pub const RESUSCITATION_RESPONSE: &[(&str, &str, &str, &str, &str)] = &[
    ("rapid", "Rapid response", "Minimal (<15%)", "Low need — type & crossmatch", "Possibly"),
    ("transient", "Transient response", "Moderate and ongoing (15–40%)", "Moderate to high — type-specific", "Likely; shift to OT / radiology suite"),
    ("none", "Minimal or no response", "Severe (>40%)", "Immediate — emergency blood release", "Highly likely; shift to OT / radiology suite"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OxygenResult {
    pub required: bool,
    pub reasons: Vec<String>,
    pub flow: Option<String>,
    pub device: Option<String>,
    pub note: String,
}

pub fn initial_oxygen(rr: Option<f64>, spo2_room_air: Option<f64>) -> OxygenResult {
    let mut reasons = Vec::new();
    if let Some(r) = rr.filter(|r| *r > 20.0) {
        reasons.push(format!("RR {}/min (>20)", num(r)));
    }
    if let Some(s) = spo2_room_air.filter(|s| *s < 94.0) {
        reasons.push(format!("SpO₂ {}% on room air (<94)", num(s)));
    }
    let note = "Target SpO₂ 94%; reassess within 5 minutes. Chronic CO₂ retainers may need a lower target per local protocol.";
    if reasons.is_empty() {
        let missing = rr.is_none() || spo2_room_air.is_none();
        return OxygenResult {
            required: false,
            reasons: vec![if missing { "RR and room-air SpO₂ are both needed" } else { "No oxygen criterion met" }.into()],
            flow: None,
            device: None,
            note: note.into(),
        };
    }
    let Some(rr) = rr else {
        return OxygenResult { required: true, reasons, flow: None, device: None, note: format!("Record RR to choose flow/device. {note}") };
    };
    let (flow, device) = if rr > 40.0 {
        ("10–15 L/min", "Non-rebreathing mask")
    } else if rr > 30.0 {
        ("6–10 L/min", "Face mask")
    } else {
        ("1–5 L/min", "Nasal prongs")
    };
    OxygenResult { required: true, reasons, flow: Some(flow.into()), device: Some(device.into()), note: note.into() }
}
