//! Med1d code runner — prompt engine for content 'algo.acls.adult-arrest' v1.0.0.
//! Inputs are DOCUMENTED events only (with time offsets from code start, from a monotonic clock) and the
//! current elapsed time. Prompts are reminders; they never record that anything happened.
use super::ProtocolRef;
use serde::{Deserialize, Serialize};

pub const ARREST_PROTOCOL: ProtocolRef = ProtocolRef { code: "algo.acls.adult-arrest", version: "1.0.0" };

/// (id, label, shockable)
pub const RHYTHMS: &[(&str, &str, bool)] = &[
    ("vf", "VF", true),
    ("pvt", "Pulseless VT", true),
    ("pea", "PEA", false),
    ("asystole", "Asystole", false),
    ("pulse", "Organised rhythm WITH pulse", false),
];

pub const CODE_EVENT_KINDS: &[&str] = &[
    "cpr_start", "cpr_pause", "rhythm_check", "shock", "drug", "airway", "access", "etco2", "rosc", "reversible_cause", "note", "termination",
];

pub const ARREST_DRUGS: &[(&str, &str)] = &[
    ("epinephrine", "Epinephrine 1 mg IV/IO"),
    ("amiodarone", "Amiodarone (300 mg first / 150 mg second)"),
    ("lidocaine", "Lidocaine (1–1.5 mg/kg first / 0.5–0.75 mg/kg second)"),
    ("magnesium", "Magnesium sulfate (torsades)"),
    ("other", "Other (document name & dose)"),
];

pub const H_AND_T: &[&str] = &[
    "Hypovolaemia", "Hypoxia", "Hydrogen ion (acidosis)", "Hypo-/hyperkalaemia", "Hypoglycaemia", "Hypothermia",
    "Tension pneumothorax", "Tamponade (cardiac)", "Toxins", "Thrombosis (coronary)", "Thrombosis (pulmonary)", "Trauma",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEvent {
    pub kind: String,
    pub t_ms: i64,
    #[serde(default)]
    pub data: serde_json::Value,
}

impl TimelineEvent {
    pub fn new(kind: &str, t_ms: i64) -> Self {
        Self { kind: kind.into(), t_ms, data: serde_json::Value::Null }
    }
    pub fn with(kind: &str, t_ms: i64, data: serde_json::Value) -> Self {
        Self { kind: kind.into(), t_ms, data }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum PromptLevel {
    Overdue,
    Due,
    Upcoming,
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub id: String,
    pub level: PromptLevel,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds_until_due: Option<i64>,
}

fn prompt(id: &str, level: PromptLevel, text: impl Into<String>) -> Prompt {
    Prompt { id: id.into(), level, text: text.into(), seconds_until_due: None }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArrestState {
    /// 'arrest' | 'rosc' | 'ended'
    pub phase: String,
    pub last_rhythm: Option<String>,
    pub shockable: Option<bool>,
    pub shocks: i64,
    pub epinephrine_doses: i64,
    pub last_epinephrine_ms: Option<i64>,
    pub amiodarone_doses: i64,
    pub lidocaine_doses: i64,
    pub advanced_airway: bool,
    pub last_etco2: Option<f64>,
    pub prompts: Vec<Prompt>,
}

const MIN: i64 = 60_000;

/// m:ss from milliseconds (rounded to the nearest second, never negative).
pub fn fmt_ms(ms: i64) -> String {
    let s = super::js_round(ms as f64 / 1000.0).max(0.0) as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn round_div_1000(x: i64) -> i64 {
    super::js_round(x as f64 / 1000.0) as i64
}

pub fn rhythm_label(id: &str) -> Option<&'static str> {
    RHYTHMS.iter().find(|r| r.0 == id).map(|r| r.1)
}

/// `population` is "adult" or "paediatric".
pub fn arrest_state(events: &[TimelineEvent], now_ms: i64, population: &str) -> ArrestState {
    let mut ev: Vec<&TimelineEvent> = events.iter().collect();
    ev.sort_by_key(|e| e.t_ms);
    let mut phase = "arrest";
    let mut last_rhythm: Option<String> = None;
    let mut last_rhythm_ms: Option<i64> = None;
    let mut last_cycle_anchor = 0i64; // CPR start or rhythm check
    let (mut shocks, mut last_shock_ms) = (0i64, None::<i64>);
    let (mut epi, mut last_epi) = (0i64, None::<i64>);
    let (mut amio, mut last_amio) = (0i64, None::<i64>);
    let (mut lido, mut last_lido) = (0i64, None::<i64>);
    let mut advanced_airway = false;
    let (mut last_etco2, mut last_etco2_ms) = (None::<f64>, None::<i64>);

    for e in ev {
        match e.kind.as_str() {
            "cpr_start" => {
                last_cycle_anchor = e.t_ms;
                if phase == "rosc" {
                    phase = "arrest";
                }
            }
            "rhythm_check" => {
                last_rhythm = e.data.get("rhythm").and_then(|r| r.as_str()).map(String::from);
                last_rhythm_ms = Some(e.t_ms);
                last_cycle_anchor = e.t_ms;
                if last_rhythm.as_deref().is_some_and(|r| r != "pulse") && phase == "rosc" {
                    phase = "arrest";
                }
            }
            "shock" => {
                shocks += 1;
                last_shock_ms = Some(e.t_ms);
            }
            "drug" => match e.data.get("drug").and_then(|d| d.as_str()) {
                Some("epinephrine") => {
                    epi += 1;
                    last_epi = Some(e.t_ms);
                }
                Some("amiodarone") => {
                    amio += 1;
                    last_amio = Some(e.t_ms);
                }
                Some("lidocaine") => {
                    lido += 1;
                    last_lido = Some(e.t_ms);
                }
                _ => {}
            },
            "airway" => {
                if e.data.get("advanced") == Some(&serde_json::Value::Bool(true)) {
                    advanced_airway = true;
                }
            }
            "etco2" => {
                if let Some(x) = e.data.get("mmHg").and_then(|x| x.as_f64()) {
                    last_etco2 = Some(x);
                    last_etco2_ms = Some(e.t_ms);
                }
            }
            "rosc" => phase = "rosc",
            "termination" => phase = "ended",
            _ => {}
        }
    }
    let shockable = last_rhythm.as_deref().and_then(|r| RHYTHMS.iter().find(|x| x.0 == r).map(|x| x.2));
    let mut prompts: Vec<Prompt> = Vec::new();
    let mut state = ArrestState {
        phase: phase.into(),
        last_rhythm: last_rhythm.clone(),
        shockable,
        shocks,
        epinephrine_doses: epi,
        last_epinephrine_ms: last_epi,
        amiodarone_doses: amio,
        lidocaine_doses: lido,
        advanced_airway,
        last_etco2,
        prompts: vec![],
    };

    if phase == "ended" {
        return state;
    }
    if phase == "rosc" {
        state.prompts.push(prompt(
            "post_rosc",
            PromptLevel::Info,
            "ROSC documented — post-cardiac arrest care: ventilate 10–12/min to PETCO₂ 35–40, SpO₂ 92–98%, SBP >90 / MAP >65, 12-lead ECG, consider TTM if comatose.",
        ));
        return state;
    }

    // 1. Two-minute rhythm/pulse check cycle.
    let since_cycle = now_ms - last_cycle_anchor;
    let to_check = 2 * MIN - since_cycle;
    prompts.push(if to_check > 0 {
        Prompt {
            id: "rhythm_check".into(),
            level: if to_check <= 15_000 { PromptLevel::Upcoming } else { PromptLevel::Info },
            text: format!("Rhythm / pulse check in {} — prepare, minimise pause (<10 s)", fmt_ms(to_check)),
            seconds_until_due: Some(round_div_1000(to_check)),
        }
    } else {
        Prompt {
            id: "rhythm_check".into(),
            level: if to_check < -30_000 { PromptLevel::Overdue } else { PromptLevel::Due },
            text: format!("Rhythm / pulse check due ({} past 2-min cycle)", fmt_ms(-to_check)),
            seconds_until_due: Some(round_div_1000(to_check)),
        }
    });

    if last_rhythm.is_none() {
        prompts.insert(0, prompt("first_rhythm", PromptLevel::Due, "Attach monitor/defibrillator — document first rhythm (shockable?)"));
    }

    if population == "paediatric" {
        prompts.push(prompt(
            "paeds_unconfigured",
            PromptLevel::Info,
            "No approved paediatric arrest algorithm configured — drug and energy prompts are disabled. Follow the hospital paediatric protocol.",
        ));
        state.prompts = prompts;
        return state;
    }

    // 2. Shock prompt: shockable rhythm documented after the last shock.
    if shockable == Some(true) && (last_shock_ms.is_none() || matches!((last_rhythm_ms, last_shock_ms), (Some(r), Some(s)) if r > s)) {
        prompts.insert(
            0,
            prompt(
                "shock",
                PromptLevel::Due,
                format!(
                    "Shockable rhythm ({}) — shock: monophasic 360 J; biphasic per manufacturer (120–200 J). Resume CPR immediately.",
                    rhythm_label(last_rhythm.as_deref().unwrap_or("")).unwrap_or("")
                ),
            ),
        );
    }

    // 3. Epinephrine.
    if last_rhythm.as_deref().is_some_and(|r| r != "pulse") {
        let indicated_now = shockable == Some(false) || shocks >= 2;
        if epi == 0 {
            if indicated_now {
                prompts.push(prompt(
                    "epi",
                    PromptLevel::Due,
                    if shockable == Some(false) {
                        "Non-shockable: epinephrine 1 mg IV/IO as soon as possible"
                    } else {
                        "Epinephrine 1 mg IV/IO (after 2nd shock), then every 3–5 min"
                    },
                ));
            }
        } else if let Some(le) = last_epi {
            let since = now_ms - le;
            let level = if since < 3 * MIN {
                PromptLevel::Upcoming
            } else if since <= 5 * MIN {
                PromptLevel::Due
            } else {
                PromptLevel::Overdue
            };
            let text = if level == PromptLevel::Upcoming {
                format!("Next epinephrine window opens in {} (last dose {} ago; {epi} given)", fmt_ms(3 * MIN - since), fmt_ms(since))
            } else {
                format!("Epinephrine 1 mg due — last dose {} ago (interval 3–5 min; {epi} given)", fmt_ms(since))
            };
            prompts.push(Prompt { id: "epi".into(), level, text, seconds_until_due: Some(round_div_1000(3 * MIN - since)) });
        }
    }

    // 4. Antiarrhythmic for shock-refractory VF/pVT.
    if shockable == Some(true) {
        let shock_after = |t: Option<i64>| matches!((t, last_shock_ms), (Some(t), Some(s)) if s > t);
        if amio == 0 && lido == 0 && shocks >= 3 {
            prompts.push(prompt("antiarrhythmic", PromptLevel::Due, "Refractory VF/pVT: amiodarone 300 mg IV/IO (or lidocaine 1–1.5 mg/kg)"));
        } else if amio == 1 && shock_after(last_amio) {
            prompts.push(prompt("antiarrhythmic", PromptLevel::Due, "Amiodarone second dose 150 mg IV/IO (max 450 mg total)"));
        } else if lido == 1 && amio == 0 && shock_after(last_lido) {
            prompts.push(prompt("antiarrhythmic", PromptLevel::Due, "Lidocaine second dose 0.5–0.75 mg/kg IV/IO"));
        }
    }

    // 5. Capnography.
    if let (Some(et), Some(_)) = (last_etco2, last_etco2_ms) {
        let ets = super::triage::num(et);
        if et >= 40.0 {
            prompts.push(prompt("etco2", PromptLevel::Due, format!("PETCO₂ {ets} mmHg (≥40) — possible ROSC: check pulse and arterial waveform")));
        } else if et < 10.0 {
            prompts.push(prompt("etco2", PromptLevel::Due, format!("ETCO₂ {ets} mmHg (<10) — improve CPR quality; check advanced airway placement")));
            if advanced_airway && now_ms >= 20 * MIN {
                prompts.push(prompt(
                    "termination_criterion",
                    PromptLevel::Info,
                    "Intubated with ETCO₂ <10 mmHg after 20 min of CPR — handbook lists this as a factor in considering termination (team-leader decision).",
                ));
            }
        }
    }

    if shockable == Some(false) || shocks >= 3 {
        prompts.push(prompt("hs_ts", PromptLevel::Info, format!("Review reversible causes (H's & T's): {}", H_AND_T.join(", "))));
    }

    // Stable sort by urgency.
    prompts.sort_by_key(|p| p.level);
    state.prompts = prompts;
    state
}
