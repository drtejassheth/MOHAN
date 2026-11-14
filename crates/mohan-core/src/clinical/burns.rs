//! Med1c burn calculations. Content: calc.burn-tbsa, rule.burn-care-level, calc.burn-fluid.*, screen.burn-sepsis.
//! Pure functions — the API recomputes and stores results with inputs and protocol version.
use super::js_round;
use super::triage::num;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

// ---------------- TBSA ----------------
pub const DEPTHS: &[(&str, &str)] = &[
    ("superficial", "Superficial / erythema only (1st degree — not counted in TBSA)"),
    ("superficial_partial", "Superficial partial thickness (2nd degree superficial)"),
    ("deep_partial", "Deep partial thickness (2nd degree deep)"),
    ("full_thickness", "Full thickness (3rd/4th degree)"),
];

pub const LB_AGE_BANDS: &[&str] = &["<1", "1-4", "5-9", "10-14", "15", "adult"];

// Standard Lund–Browder age-dependent values (see registry review note).
fn lb(band: &str) -> Option<(f64, f64, f64)> {
    Some(match band {
        "<1" => (9.5, 2.75, 2.5),
        "1-4" => (8.5, 3.25, 2.5),
        "5-9" => (6.5, 4.0, 2.75),
        "10-14" => (5.5, 4.25, 3.0),
        "15" => (4.5, 4.5, 3.25),
        "adult" => (3.5, 4.75, 3.5),
        _ => return None,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Region {
    pub id: String,
    pub label: String,
    pub pct: f64,
    /// 'hands' | 'feet' | 'face' | 'genitalia' | 'perineum'
    #[serde(skip_serializing_if = "Option::is_none")]
    pub special: Option<String>,
}

fn reg(id: &str, label: &str, pct: f64, special: Option<&str>) -> Region {
    Region { id: id.into(), label: label.into(), pct, special: special.map(String::from) }
}

pub fn rule_of_nines() -> Vec<Region> {
    vec![
        reg("head_neck", "Head & neck", 9.0, Some("face")),
        reg("trunk_ant", "Anterior trunk", 18.0, None),
        reg("trunk_post", "Posterior trunk", 18.0, None),
        reg("r_arm_ant", "Right arm — anterior", 4.5, None),
        reg("r_arm_post", "Right arm — posterior", 4.5, None),
        reg("l_arm_ant", "Left arm — anterior", 4.5, None),
        reg("l_arm_post", "Left arm — posterior", 4.5, None),
        reg("r_leg_ant", "Right leg — anterior", 9.0, None),
        reg("r_leg_post", "Right leg — posterior", 9.0, None),
        reg("l_leg_ant", "Left leg — anterior", 9.0, None),
        reg("l_leg_post", "Left leg — posterior", 9.0, None),
        reg("perineum", "Perineum / genitalia", 1.0, Some("perineum")),
    ]
}

pub fn lund_browder_regions(band: &str) -> Vec<Region> {
    let (a, b, c) = lb(band).unwrap_or((0.0, 0.0, 0.0));
    let mut out = vec![
        reg("head_ant", "Head — front (A)", a, Some("face")),
        reg("head_post", "Head — back (A)", a, None),
        reg("neck_ant", "Neck — front", 1.0, None),
        reg("neck_post", "Neck — back", 1.0, None),
        reg("trunk_ant", "Anterior trunk", 13.0, None),
        reg("trunk_post", "Posterior trunk", 13.0, None),
        reg("buttock_r", "Right buttock", 2.5, None),
        reg("buttock_l", "Left buttock", 2.5, None),
        reg("genitalia", "Genitalia", 1.0, Some("genitalia")),
    ];
    for s in ["r", "l"] {
        let side = if s == "r" { "Right" } else { "Left" };
        for surf in ["ant", "post"] {
            let sl = if surf == "ant" { "front" } else { "back" };
            out.push(reg(&format!("{s}_upper_arm_{surf}"), &format!("{side} upper arm — {sl}"), 2.0, None));
            out.push(reg(&format!("{s}_forearm_{surf}"), &format!("{side} forearm — {sl}"), 1.5, None));
            out.push(reg(&format!("{s}_hand_{surf}"), &format!("{side} hand — {sl}"), 1.25, Some("hands")));
            out.push(reg(&format!("{s}_thigh_{surf}"), &format!("{side} thigh — {sl} (B)"), b, None));
            out.push(reg(&format!("{s}_leg_{surf}"), &format!("{side} lower leg — {sl} (C)"), c, None));
            out.push(reg(&format!("{s}_foot_{surf}"), &format!("{side} foot — {sl}"), 1.75, Some("feet")));
        }
    }
    out
}

pub fn lb_age_band(age_years: f64) -> &'static str {
    if age_years < 1.0 {
        "<1"
    } else if age_years < 5.0 {
        "1-4"
    } else if age_years < 10.0 {
        "5-9"
    } else if age_years < 15.0 {
        "10-14"
    } else if age_years < 16.0 {
        "15"
    } else {
        "adult"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegionEntry {
    pub region_id: String,
    pub fraction: f64,
    pub depth: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Palms {
    pub count: f64,
    pub depth: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TbsaInput {
    /// 'rule_of_nines' | 'lund_browder'
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_band: Option<String>,
    pub regions: Vec<RegionEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palms: Option<Palms>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ByDepth {
    pub superficial: f64,
    pub superficial_partial: f64,
    pub deep_partial: f64,
    pub full_thickness: f64,
}

impl ByDepth {
    fn slot(&mut self, depth: &str) -> Option<&mut f64> {
        match depth {
            "superficial" => Some(&mut self.superficial),
            "superficial_partial" => Some(&mut self.superficial_partial),
            "deep_partial" => Some(&mut self.deep_partial),
            "full_thickness" => Some(&mut self.full_thickness),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TbsaResult {
    /// partial + full thickness, % (erythema excluded)
    pub tbsa: f64,
    pub by_depth: ByDepth,
    pub special_areas: Vec<String>,
    pub errors: Vec<String>,
}

pub fn r2(x: f64) -> f64 {
    js_round(x * 100.0) / 100.0
}

pub fn compute_tbsa(input: &TbsaInput) -> TbsaResult {
    let mut errors = Vec::new();
    let table = if input.method == "rule_of_nines" {
        Some(rule_of_nines())
    } else if let Some(b) = input.age_band.as_deref().filter(|b| lb(b).is_some()) {
        Some(lund_browder_regions(b))
    } else {
        None
    };
    if table.is_none() {
        errors.push("Age band is required for Lund–Browder".to_string());
    }
    let table = table.unwrap_or_default();
    let mut by = ByDepth::default();
    let mut special = BTreeSet::new();
    let mut seen = HashSet::new();
    for e in &input.regions {
        let Some(r) = table.iter().find(|r| r.id == e.region_id) else {
            errors.push(format!("Unknown region {} for {}", e.region_id, input.method));
            continue;
        };
        if !seen.insert(e.region_id.clone()) {
            errors.push(format!("{} entered more than once — each region may be counted once", r.label));
            continue;
        }
        if !(e.fraction > 0.0 && e.fraction <= 1.0) {
            errors.push(format!("{}: involved fraction must be >0 and ≤1", r.label));
            continue;
        }
        let Some(slot) = by.slot(&e.depth) else {
            errors.push(format!("{}: unknown depth", r.label));
            continue;
        };
        *slot += r.pct * e.fraction;
        if let Some(sp) = &r.special {
            if e.depth != "superficial" {
                special.insert(sp.clone());
            }
        }
    }
    if let Some(p) = &input.palms {
        if p.count > 0.0 {
            if !p.count.is_finite() || p.count > 100.0 {
                errors.push("Palm count must be 0–100".into());
            } else if let Some(slot) = by.slot(&p.depth) {
                *slot += p.count;
            }
        }
    }
    by.superficial = r2(by.superficial);
    by.superficial_partial = r2(by.superficial_partial);
    by.deep_partial = r2(by.deep_partial);
    by.full_thickness = r2(by.full_thickness);
    let tbsa = r2(by.superficial_partial + by.deep_partial + by.full_thickness);
    if tbsa + by.superficial > 100.0001 {
        errors.push("Total burned area exceeds 100% — check for overlapping entries".into());
    }
    TbsaResult { tbsa, by_depth: by, special_areas: special.into_iter().collect(), errors }
}

// ---------------- Care level / referral (STG pp. 19–21, 36) ----------------
pub const BURN_FLAGS: &[(&str, &str)] = &[
    ("airway_unprotected", "Unprotected airway / airway obstruction"),
    ("unconscious", "Unconscious / decreased consciousness"),
    ("circumferential_chest_deep", "Deep circumferential chest burn (may need escharotomy)"),
    ("circumferential_limb", "Circumferential limb burn"),
    ("inhalation", "Suspected inhalation injury"),
    ("chemical", "Chemical burn"),
    ("chemical_ocular", "Chemical burn with ocular damage"),
    ("electrical", "Electrical burn (incl. lightning)"),
    ("electrical_vascular", "Extensive electrical burn with vascular compromise"),
    ("polytrauma", "Concomitant trauma / polytrauma"),
    ("comorbidity", "Pre-existing condition that may affect recovery"),
    ("joint", "Burn over a major joint"),
    ("iv_not_possible", "IV resuscitation not possible here"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CareLevelInput {
    pub age_years: Option<f64>,
    pub tbsa: TbsaResult,
    pub flags: Vec<String>,
    pub regular_dressing_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CareLevelResult {
    /// 'tertiary_immediate' | 'tertiary' | 'secondary' | 'primary' | 'clinical_judgement'
    pub level: String,
    pub headline: String,
    pub reasons: Vec<String>,
}

fn care(level: &str, headline: &str, reasons: Vec<String>) -> CareLevelResult {
    CareLevelResult { level: level.into(), headline: headline.into(), reasons }
}

pub fn burn_care_level(input: &CareLevelInput) -> CareLevelResult {
    let f: HashSet<&str> = input.flags.iter().map(String::as_str).collect();
    let by = &input.tbsa.by_depth;
    let partial = by.superficial_partial + by.deep_partial;
    let full = by.full_thickness;
    let mut special = input.tbsa.special_areas.clone();
    if f.contains("joint") {
        special.push("joint".into());
    }
    let extreme_age = input.age_years.is_some_and(|a| !(10.0..=50.0).contains(&a));

    let mut immediate = Vec::new();
    if f.contains("airway_unprotected") {
        immediate.push("Unprotected airway / obstruction".to_string());
    }
    if f.contains("unconscious") {
        immediate.push("Unconscious".into());
    }
    if f.contains("circumferential_chest_deep") {
        immediate.push("Deep circumferential chest burn — may need escharotomy".into());
    }
    if !immediate.is_empty() {
        return care("tertiary_immediate", "Stabilise and transfer to tertiary burn care without delay", immediate);
    }

    let mut tertiary = Vec::new();
    if by.deep_partial > 40.0 {
        tertiary.push(format!("Deep partial thickness {}% (>40%)", num(by.deep_partial)));
    }
    if full > 10.0 {
        tertiary.push(format!("Full thickness {}% (>10%)", num(full)));
    }
    if f.contains("electrical_vascular") {
        tertiary.push("Extensive electrical burn with vascular compromise".into());
    }
    if !special.is_empty() {
        tertiary.push(format!("Special areas: {}", special.join(", ")));
    }
    if f.contains("inhalation") {
        tertiary.push("Suspected inhalation injury".into());
    }
    if f.contains("chemical_ocular") {
        tertiary.push("Chemical burn with ocular damage".into());
    }
    if f.contains("polytrauma") {
        tertiary.push("Burn with polytrauma".into());
    }
    if !tertiary.is_empty() {
        return care("tertiary", "Tertiary burn care after initial stabilisation", tertiary);
    }

    let mut secondary = Vec::new();
    if extreme_age && partial > 5.0 {
        secondary.push(format!("Partial thickness {}% (>5%) at age <10 or >50", num(r2(partial))));
    }
    if !extreme_age && partial > 10.0 {
        secondary.push(format!("Partial thickness {}% (>10%)", num(r2(partial))));
    }
    if full > 0.0 {
        secondary.push("Any full-thickness burn".into());
    }
    for (flag, text) in [
        ("chemical", "Chemical burn"),
        ("electrical", "Electrical burn"),
        ("circumferential_limb", "Circumferential burn of an extremity"),
        ("comorbidity", "Pre-existing medical condition"),
        ("iv_not_possible", "IV resuscitation not possible at this level"),
    ] {
        if f.contains(flag) {
            secondary.push(text.into());
        }
    }
    if input.age_years.is_none() {
        secondary.push("Age not recorded — primary-care thresholds cannot be applied".into());
    }
    if !secondary.is_empty() {
        return care("secondary", "Secondary-level care (surgeon, anaesthetist, OT, dressing room required)", secondary);
    }

    if input.tbsa.tbsa == 0.0 {
        return care("clinical_judgement", "No partial/full-thickness area recorded", vec!["Complete TBSA assessment".into()]);
    }
    if !input.regular_dressing_available {
        return care("secondary", "Secondary-level care", vec!["Regular dressing facility not available".into()]);
    }
    care(
        "primary",
        "Primary-level care: TT 0.5 mL IM, dressing, oral analgesia, OPD follow-up",
        vec![format!("Partial thickness {}% below threshold", num(r2(partial)))],
    )
}

// ---------------- Fluids ----------------
pub const MODIFIED_BROOKE: &str = "calc.burn-fluid.stg-in.modified-brooke";
pub const MODIFIED_PARKLAND: &str = "calc.burn-fluid.stg-in.modified-parkland";
pub const STG_PAEDIATRIC: &str = "calc.burn-fluid.stg-in.paediatric";
pub const NP_STP_ATLS10: &str = "calc.burn-fluid.np-stp.atls10";

pub struct FluidProtocol {
    pub code: &'static str,
    pub version: &'static str,
    /// 'adult' | 'paediatric' | 'both'
    pub population: &'static str,
    pub label: &'static str,
}

pub const FLUID_PROTOCOLS: &[FluidProtocol] = &[
    FluidProtocol { code: MODIFIED_BROOKE, version: "1.0.0", population: "adult", label: "STG India — Safdarjung / Modified Brooke (adult)" },
    FluidProtocol { code: MODIFIED_PARKLAND, version: "1.0.0", population: "adult", label: "STG India — Modified Parkland (adult)" },
    FluidProtocol { code: STG_PAEDIATRIC, version: "1.0.0", population: "paediatric", label: "STG India — paediatric" },
    FluidProtocol { code: NP_STP_ATLS10, version: "1.0.0", population: "both", label: "Nepal STP / ATLS 10 (adult, child, electrical)" },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FluidInput {
    pub protocol: String,
    /// 'adult' | 'paediatric'
    pub population: String,
    pub weight_kg: f64,
    pub tbsa: TbsaResult,
    /// ISO time of burn
    pub injury_at: Option<String>,
    /// ISO
    pub calculated_at: String,
    /// RL already given since burn
    pub prior_resuscitation_ml: f64,
    pub electrical: bool,
    /// 'dns_2500_per_day' | 'dns_50_per_kg_day'
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adult_maintenance: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Second24 {
    pub rl: Option<f64>,
    pub maintenance: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FluidResult {
    pub protocol: String,
    pub indicated: bool,
    pub indication_text: String,
    pub ml_per_kg_per_pct: f64,
    pub tbsa_used: f64,
    pub rl24: f64,
    pub first_half: f64,
    pub second_half: f64,
    pub hours_since_burn: Option<f64>,
    pub remaining_first_half: Option<f64>,
    /// mL/h until hour 8
    pub rate_first_window: Option<f64>,
    /// mL/h hours 8–24
    pub rate_second_window: Option<f64>,
    pub maintenance24: Option<f64>,
    pub maintenance_label: Option<String>,
    pub second24: Second24,
    pub urine_target_ml_per_hour: [f64; 2],
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

pub fn holliday_segar_ml_per_hour(w: f64) -> f64 {
    w.min(10.0) * 4.0 + (w - 10.0).clamp(0.0, 10.0) * 2.0 + (w - 20.0).max(0.0)
}

fn parse_ms(iso: &str) -> Option<f64> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.timestamp_millis() as f64)
}

pub fn burn_fluids(input: &FluidInput) -> FluidResult {
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let w = input.weight_kg;
    if !(w > 0.5 && w <= 350.0) {
        errors.push("Weight must be measured/estimated in kg (0.5–350)".into());
    }
    errors.extend(input.tbsa.errors.iter().map(|e| format!("TBSA: {e}")));
    match FLUID_PROTOCOLS.iter().find(|p| p.code == input.protocol) {
        None => errors.push("Unknown fluid protocol".into()),
        Some(def) if def.population != "both" && def.population != input.population => {
            errors.push(format!("{} is not applicable to {} patients", def.label, input.population))
        }
        _ => {}
    }
    if input.population == "adult" && input.adult_maintenance.is_none() && input.protocol == MODIFIED_BROOKE {
        errors.push("Choose the DNS maintenance option (source lists 2500 mL/day and 50 mL/kg/day)".into());
    }

    // Coefficient, TBSA basis and indication threshold per protocol.
    let mut k = 2.0;
    let mut tbsa_used = input.tbsa.tbsa;
    let mut indicated = false;
    let mut indication_text = String::new();
    let deep_or_full = r2(input.tbsa.by_depth.deep_partial + input.tbsa.by_depth.full_thickness);
    match input.protocol.as_str() {
        MODIFIED_BROOKE => {
            k = 2.0;
            indicated = tbsa_used > 15.0;
            indication_text = "IV resuscitation indicated for TBSA >15% in adults (STG p. 30)".into();
        }
        MODIFIED_PARKLAND => {
            k = 3.0;
            indicated = tbsa_used > 15.0;
            indication_text = "IV resuscitation indicated for TBSA >15% in adults (STG p. 30)".into();
        }
        STG_PAEDIATRIC => {
            k = 2.0;
            indicated = tbsa_used >= 10.0;
            indication_text = "IV resuscitation indicated for TBSA ≥10% in children (STG p. 30)".into();
        }
        NP_STP_ATLS10 => {
            if input.electrical {
                k = 4.0;
                indicated = tbsa_used > 0.0;
                indication_text = "Electrical burn: 4 mL/kg/%TBSA (STP p. 187)".into();
            } else if input.population == "paediatric" {
                k = 3.0;
                indicated = tbsa_used > 0.0;
                indication_text = "Paediatric: 3 mL/kg/%TBSA (STP p. 187)".into();
            } else {
                k = 2.0;
                tbsa_used = deep_or_full;
                indicated = deep_or_full > 20.0;
                indication_text = "Adults with deep-partial/full-thickness burns >20% TBSA (STP p. 187)".into();
            }
        }
        _ => {}
    }
    if !indicated {
        warnings.push(if input.population == "adult" {
            "Formal IV formula not triggered. STG: for burns <15% advise at least 2 L oral fluids/day with adequate clear urine.".into()
        } else {
            "Formal IV formula threshold not met — titrate to clinical status.".into()
        });
    }
    if input.electrical && input.protocol != NP_STP_ATLS10 {
        warnings.push("Electrical injury: standard formulas may underestimate — STG notes requirements may reach 5–7 mL/kg/h; with myoglobinuria keep adult urine 2–5 mL/kg/h.".into());
    }

    let rl24 = js_round(k * w * tbsa_used);
    let first_half = js_round(rl24 / 2.0);
    let second_half = rl24 - first_half;

    let mut hours_since_burn = None;
    let mut remaining_first_half = None;
    let mut rate_first_window = None;
    let mut rate_second_window = None;
    match &input.injury_at {
        None => warnings.push(
            "Time of burn not recorded — hourly rates are not calculated (the 8 h window runs from the time of burn, not arrival).".into(),
        ),
        Some(inj) => {
            let h = match (parse_ms(&input.calculated_at), parse_ms(inj)) {
                (Some(c), Some(i)) => (c - i) / 3_600_000.0,
                _ => f64::NAN,
            };
            if !h.is_finite() || h < 0.0 {
                errors.push("Time of burn is after the calculation time".into());
            } else {
                let hsb = js_round(h * 10.0) / 10.0;
                hours_since_burn = Some(hsb);
                let remaining = (first_half - input.prior_resuscitation_ml).max(0.0);
                remaining_first_half = Some(remaining);
                if h < 8.0 {
                    rate_first_window = Some(js_round(remaining / (8.0 - h)));
                    rate_second_window = Some(js_round(second_half / 16.0));
                } else if h < 24.0 {
                    let behind = (first_half - input.prior_resuscitation_ml).max(0.0);
                    rate_second_window = Some(js_round((second_half + behind) / (24.0 - h)));
                    warnings.push(format!(
                        "Presented {} h after burn — first-8-h window has passed. Delayed presentation usually needs more fluid; rate shown includes any first-half shortfall ({} mL). Titrate to urine output.",
                        num(hsb),
                        num(behind)
                    ));
                } else {
                    warnings.push("More than 24 h since burn — first-24-h formula not applicable; use second-24-h/maintenance guidance.".into());
                }
                if input.prior_resuscitation_ml > first_half {
                    warnings.push(format!(
                        "Fluid already given ({} mL) exceeds the first-8-h estimate — reassess clinically before further boluses.",
                        num(input.prior_resuscitation_ml)
                    ));
                }
            }
        }
    }

    let mut maintenance24 = None;
    let mut maintenance_label = None;
    let mut second24 = Second24::default();
    if input.protocol == MODIFIED_BROOKE {
        let per_kg = input.adult_maintenance.as_deref() == Some("dns_50_per_kg_day");
        maintenance24 = Some(if per_kg { js_round(50.0 * w) } else { 2500.0 });
        maintenance_label = Some(if per_kg { "DNS 50 mL/kg/day" } else { "DNS 2500 mL/day" }.to_string());
        second24 = Second24 { rl: Some(js_round(w * tbsa_used)), maintenance: Some(format!("DNS 50 mL/kg/day ({} mL)", num(js_round(50.0 * w)))) };
    } else if input.protocol == STG_PAEDIATRIC {
        let hs = holliday_segar_ml_per_hour(w);
        maintenance24 = Some(js_round(hs * 24.0));
        maintenance_label = Some(format!("N/2 DNS or Isolyte-P {} mL/h (Holliday–Segar)", num(js_round(hs))));
        second24 = Second24 { rl: Some(js_round(w * tbsa_used)), maintenance: Some("Same Holliday–Segar maintenance".into()) };
    } else if input.protocol == MODIFIED_PARKLAND {
        second24 = Second24 { rl: None, maintenance: Some("Plasma-volume deficit replaced with colloid (volume not specified in source)".into()) };
    }
    if input.population == "paediatric" {
        warnings.push("Children need a glucose source; use dextrose-containing maintenance fluid (STG p. 31).".into());
    }

    let urine = if input.population == "paediatric" {
        [js_round(w), js_round(w)]
    } else if input.protocol == NP_STP_ATLS10 {
        [js_round(w * 0.5), js_round(w * 0.5)]
    } else {
        [js_round(w * 0.5), js_round(w)]
    };
    warnings.push("Formulas are a starting guide only — titrate hourly to urine output and clinical response.".into());

    FluidResult {
        protocol: input.protocol.clone(),
        indicated,
        indication_text,
        ml_per_kg_per_pct: k,
        tbsa_used,
        rl24,
        first_half,
        second_half,
        hours_since_burn,
        remaining_first_half,
        rate_first_window,
        rate_second_window,
        maintenance24,
        maintenance_label,
        second24,
        urine_target_ml_per_hour: urine,
        warnings,
        errors,
    }
}

// ---------------- Sepsis screen (STG pp. 45–46) ----------------
pub const BURN_SEPSIS_CRITERIA: &[(&str, &str)] = &[
    ("temp", "Temperature >39 °C or <36.5 °C"),
    ("hr", "Progressive tachycardia >110/min"),
    ("rr", "Progressive tachypnoea >25/min or minute ventilation >12 L/min"),
    ("platelets", "Thrombocytopenia <100,000/µL (only applies from day 3 after burn)"),
    ("glucose", "Hyperglycaemia without pre-existing diabetes (glucose >200 mg/dL, IV insulin >7 U/h, or >25% rise in insulin need over 24 h)"),
    ("feeds", "Unable to continue enteral feeds >24 h"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SepsisScreen {
    pub count: i64,
    pub suspected: bool,
    pub notes: Vec<String>,
}

pub fn burn_sepsis_screen(selected: &[String], days_since_burn: Option<f64>) -> SepsisScreen {
    let mut notes = Vec::new();
    let mut count = 0;
    let mut seen = HashSet::new();
    for id in selected {
        if !seen.insert(id.as_str()) || !BURN_SEPSIS_CRITERIA.iter().any(|c| c.0 == id) {
            continue;
        }
        if id == "platelets" && days_since_burn.is_none_or(|d| d < 3.0) {
            notes.push("Platelet criterion excluded: applies only from day 3 after burn".into());
            continue;
        }
        count += 1;
    }
    SepsisScreen { count, suspected: count >= 3, notes }
}
