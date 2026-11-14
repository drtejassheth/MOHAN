//! Edu3d clinical-content registry: every calculator, score, checklist and algorithm used by the
//! Medical ring is declared here with its source and version. The database records review/approval
//! state per version; the server refuses consequential actions (e.g. authorizing a fluid order) when
//! the protocol version used is not approved. Logic lives in the sibling modules, keyed by code+version.
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct SourceRef { pub doc: &'static str, pub pages: &'static str }

#[derive(Debug, Clone, Serialize)]
pub struct SourceDoc { pub id: &'static str, pub title: &'static str, pub publisher: &'static str, pub jurisdiction: &'static str, pub licence: &'static str }

/// kind: triage | score | calculator | checklist | algorithm | reference
/// output: reference | recommendation_requires_confirmation | authorized_action
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentDef {
    pub code: &'static str,
    pub version: &'static str,
    pub title: &'static str,
    /// ring subdivision
    pub owner_code: &'static str,
    pub kind: &'static str,
    pub output: &'static str,
    pub population: &'static str,
    pub sources: &'static [SourceRef],
    pub summary: &'static str,
    /// Known issues a reviewer must resolve before approval.
    pub review_notes: &'static [&'static str],
}

pub const SOURCE_DOCS: &[SourceDoc] = &[
    SourceDoc { id: "STG_BURNS_IN_2025", title: "Standard Treatment Guidelines — Management of Burns (2025)", publisher: "Dte.GHS, Ministry of Health & Family Welfare, Government of India", jurisdiction: "India", licence: "Government publication — confirm reuse terms with the publisher." },
    SourceDoc { id: "STG_TRAUMA_IN", title: "Standard Treatment Guidelines — Trauma Management (incl. ATLS 11th ed. update table)", publisher: "Dte.GHS, Ministry of Health & Family Welfare, Government of India", jurisdiction: "India", licence: "Government publication — confirm reuse terms with the publisher." },
    SourceDoc { id: "STP_EHS_NP", title: "Standard Treatment Protocol of Emergency Health Service Package", publisher: "Ministry of Health and Population, Government of Nepal (with WHO Nepal)", jurisdiction: "Nepal — requires local adoption review before use in India", licence: "Government publication — confirm reuse terms with the publisher." },
    SourceDoc { id: "ACLS_HANDBOOK_2020", title: "ACLS Provider Handbook, 2020–2025 Guidelines (K. Disque) — summarising AHA/ILCOR 2020 algorithms", publisher: "Satori Continuum Publishing", jurisdiction: "International", licence: "Copyrighted handbook. MOHAN stores structured algorithm parameters only (no text reproduction). Hospital must hold its own licence/approval for the algorithm set it adopts." },
];

pub const CONTENT: &[ContentDef] = &[
    ContentDef {
        code: "triage.ed-instability",
        version: "1.0.0",
        title: "ED triage — ABCD instability & trauma red criteria (RED / YELLOW / GREEN)",
        owner_code: "Med1a",
        kind: "triage",
        output: "recommendation_requires_confirmation",
        population: "All ED arrivals; trauma-specific red flags apply to injury presentations",
        sources: &[SourceRef { doc: "STG_TRAUMA_IN", pages: "6–7 (triage criteria, target times)" }, SourceRef { doc: "STG_TRAUMA_IN", pages: "56 (geriatric shock SBP <110)" }],
        summary: "RED if any unstable-ABCD criterion (SpO₂ <90%, SBP <90, pulse >100, RR >24, GCS ≤12; age >65 with SBP <110) or any listed trauma red flag. YELLOW: stable ABCD needing investigation/observation (within 30 min). GREEN: stable ABCD, minor injury (within 60 min). Missing vitals never default to normal: result is INCOMPLETE and the assessor assigns the category.",
        review_notes: &["Source criteria are written for trauma. For medical presentations MOHAN applies only the ABCD instability criteria and never auto-assigns YELLOW/GREEN; the hospital should adopt a licensed general triage system (ESI/MTS) for medical patients."],
    },
    ContentDef {
        code: "score.gcs",
        version: "1.0.0",
        title: "Glasgow Coma Scale (revised; NT supported) + modified verbal score <4 years",
        owner_code: "Med1b",
        kind: "score",
        output: "reference",
        population: "All ages; modified verbal descriptors for children <4 years",
        sources: &[SourceRef { doc: "STG_TRAUMA_IN", pages: "34 (Table 4), 54 (Table 6)" }],
        summary: "E1–4, V1–5, M1–6; any non-testable component suppresses the total. Severity: mild 13–15, moderate 9–12, severe 3–8.",
        review_notes: &[],
    },
    ContentDef {
        code: "calc.hemorrhagic-shock-class",
        version: "1.0.0",
        title: "Haemorrhagic shock class & response to resuscitation",
        owner_code: "Med1b",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "Adult trauma",
        sources: &[SourceRef { doc: "STG_TRAUMA_IN", pages: "22–24 (Tables 2–3)" }, SourceRef { doc: "STP_EHS_NP", pages: "20 (heart-rate bands)" }],
        summary: "Class I–IV from estimated blood loss, base deficit and heart-rate band; highest contributing class is reported with its criteria. Class III/IV → massive haemorrhage protocol per STG.",
        review_notes: &[],
    },
    ContentDef {
        code: "checklist.xabcde-trauma",
        version: "1.0.0",
        title: "Trauma primary survey (xABCDE)",
        owner_code: "Med1b",
        kind: "checklist",
        output: "reference",
        population: "Trauma",
        sources: &[SourceRef { doc: "STG_TRAUMA_IN", pages: "13–16, 69 (ATLS 11 update)" }],
        summary: "Exsanguinating haemorrhage control precedes airway; items are documented with time and author.",
        review_notes: &[],
    },
    ContentDef {
        code: "checklist.abcde-ed",
        version: "1.0.0",
        title: "ABCDE approach in the emergency room",
        owner_code: "Med1a",
        kind: "checklist",
        output: "reference",
        population: "All ED patients",
        sources: &[SourceRef { doc: "STP_EHS_NP", pages: "7–20" }],
        summary: "Airway, Breathing, Circulation, Disability (AVPU), Exposure with the STP assessment prompts.",
        review_notes: &[],
    },
    ContentDef {
        code: "calc.oxygen-initial",
        version: "1.0.0",
        title: "Initial oxygen requirement, flow and device",
        owner_code: "Med1a",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "Adults without chronic CO₂ retention",
        sources: &[SourceRef { doc: "STP_EHS_NP", pages: "18" }],
        summary: "Oxygen if RR >20 or SpO₂ <94% on room air. RR 20–30 → 1–5 L/min nasal prongs; 30–40 → 6–10 L/min face mask; >40 → 10–15 L/min non-rebreather. Target SpO₂ 94%; reassess within 5 minutes.",
        review_notes: &[],
    },
    ContentDef {
        code: "calc.burn-tbsa",
        version: "1.0.0",
        title: "Burn TBSA — Wallace Rule of Nines (adult) / Lund–Browder (children) / palm method",
        owner_code: "Med1c",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "All ages",
        sources: &[SourceRef { doc: "STG_BURNS_IN_2025", pages: "23–24 (Figures 4–6)" }],
        summary: "Each body region may be counted once (no double counting); palm = 1% for patchy burns outside selected regions; erythema-only (superficial) areas are excluded from TBSA.",
        review_notes: &["The Lund–Browder age table in the supplied text conversion does not sum to 100% (e.g. adult column gives 38%). MOHAN uses the standard published Lund–Browder values (A 9½/8½/6½/5½/4½/3½; B 2¾/3¼/4/4¼/4½/4¾; C 2½/2½/2¾/3/3¼/3½), verified by test to total 100% per age band. Reviewer must confirm against the printed STG.", "Exclusion of erythema-only burns from TBSA follows ATLS practice (cited by the Nepal STP); confirm local policy."],
    },
    ContentDef {
        code: "rule.burn-care-level",
        version: "1.0.0",
        title: "Burn care level / referral criteria (primary → secondary → tertiary)",
        owner_code: "Med1c",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "All ages",
        sources: &[SourceRef { doc: "STG_BURNS_IN_2025", pages: "19–21, 36" }],
        summary: "Immediate tertiary: unprotected airway, unconsciousness, deep circumferential chest burn. Tertiary after stabilisation: deep partial >40%, full thickness >10%, inhalation, ocular chemical, polytrauma, electrical with vascular compromise, special areas. Secondary and primary thresholds by age (<10 or >50: 5%; others: 10%).",
        review_notes: &[],
    },
    ContentDef {
        code: "calc.burn-fluid.stg-in.modified-brooke",
        version: "1.0.0",
        title: "Burn fluids — Safdarjung / Modified Brooke (adult): RL 2 mL/kg/%TBSA + DNS maintenance",
        owner_code: "Med1c",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "Adults; indicated when TBSA >15%",
        sources: &[SourceRef { doc: "STG_BURNS_IN_2025", pages: "30–32" }],
        summary: "First 24 h: RL 2 mL/kg/%TBSA (half in first 8 h from time of burn, half over next 16 h) + DNS 2500 mL/day (text) or 50 mL/kg/day (table). Second 24 h: RL 1 mL/kg/%TBSA + DNS 50 mL/kg/day. Urine target 0.5–1 mL/kg/h. Formula is a starting guide; titrate to urine output.",
        review_notes: &["Source gives two maintenance values (2500 mL/day in text; 50 mL/kg/day in table). Both are offered; the clinician must choose explicitly."],
    },
    ContentDef {
        code: "calc.burn-fluid.stg-in.modified-parkland",
        version: "1.0.0",
        title: "Burn fluids — Modified Parkland (adult): RL 3 mL/kg/%TBSA",
        owner_code: "Med1c",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "Adults; indicated when TBSA >15%",
        sources: &[SourceRef { doc: "STG_BURNS_IN_2025", pages: "31" }],
        summary: "First 24 h: RL 3 mL/kg/%TBSA, half in first 8 h, half over next 16 h. Second 24 h plasma deficit replaced with colloid (volume not specified in source — not calculated).",
        review_notes: &[],
    },
    ContentDef {
        code: "calc.burn-fluid.stg-in.paediatric",
        version: "1.0.0",
        title: "Burn fluids — paediatric STG: RL 2 mL/kg/%TBSA + Holliday–Segar maintenance",
        owner_code: "Med1c",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "Children; indicated when TBSA ≥10%",
        sources: &[SourceRef { doc: "STG_BURNS_IN_2025", pages: "31–32" }],
        summary: "First 24 h: RL 2 mL/kg/%TBSA + N/2 DNS or Isolyte-P at 4 mL/kg/h (first 10 kg) + 2 mL/kg/h (next 10 kg) + 1 mL/kg/h thereafter. Second 24 h: RL 1 mL/kg/%TBSA + same maintenance. Urine target 1 mL/kg/h.",
        review_notes: &[],
    },
    ContentDef {
        code: "calc.burn-fluid.np-stp.atls10",
        version: "1.0.0",
        title: "Burn fluids — Nepal STP (ATLS 10th ed.): adult 2, child 3, electrical 4 mL/kg/%TBSA",
        owner_code: "Med1c",
        kind: "calculator",
        output: "recommendation_requires_confirmation",
        population: "Adults with deep-partial/full-thickness >20%; children; electrical burns",
        sources: &[SourceRef { doc: "STP_EHS_NP", pages: "185–187" }],
        summary: "RL 2 mL/kg/%TBSA adults, 3 mL/kg/%TBSA children, 4 mL/kg/%TBSA electrical; half over 8 h, half over 16 h; urine 0.5 mL/kg/h adults, 1 mL/kg/h children.",
        review_notes: &["Conflicts with the Indian Burns STG (paediatric 2 vs 3 mL/kg/%TBSA; adult threshold >15% any partial vs >20% deep). Approve only one burn-fluid protocol per population."],
    },
    ContentDef {
        code: "screen.burn-sepsis",
        version: "1.0.0",
        title: "Burn sepsis screen (≥3 of 6 criteria)",
        owner_code: "Med1c",
        kind: "score",
        output: "recommendation_requires_confirmation",
        population: "Burn patients",
        sources: &[SourceRef { doc: "STG_BURNS_IN_2025", pages: "45–46" }],
        summary: "Temperature >39 °C or <36.5 °C; progressive HR >110; RR >25 or MV >12 L/min; platelets <100,000 (only after day 3); unexplained hyperglycaemia; inability to continue enteral feeds >24 h.",
        review_notes: &[],
    },
    ContentDef {
        code: "algo.acls.adult-arrest",
        version: "1.0.0",
        title: "Adult cardiac arrest (VF/pVT and PEA/asystole) — code runner prompts",
        owner_code: "Med1d",
        kind: "algorithm",
        output: "recommendation_requires_confirmation",
        population: "Adults",
        sources: &[SourceRef { doc: "ACLS_HANDBOOK_2020", pages: "Adult cardiac arrest algorithm; pharmacological tools; defibrillation" }],
        summary: "Rhythm/pulse check every 2 min. Shockable: shock → CPR; epinephrine 1 mg IV/IO every 3–5 min after the 2nd shock; amiodarone 300 mg after the 3rd shock then 150 mg (or lidocaine 1–1.5 then 0.5–0.75 mg/kg). Non-shockable: epinephrine 1 mg ASAP then every 3–5 min. Monophasic 360 J; biphasic per manufacturer (120–200 J). ETCO₂ <10 mmHg → improve CPR; ROSC signs include sustained PETCO₂ ≥40 mmHg.",
        review_notes: &["Prompts are reminders only; nothing is recorded as given until a team member documents it."],
    },
    ContentDef {
        code: "algo.acls.bradycardia",
        version: "1.0.0",
        title: "Adult bradycardia with pulse",
        owner_code: "Med1d",
        kind: "algorithm",
        output: "reference",
        population: "Adults",
        sources: &[SourceRef { doc: "ACLS_HANDBOOK_2020", pages: "Bradycardia algorithm" }],
        summary: "If persistent bradyarrhythmia causes hypotension, altered mental status, shock, chest pain or acute HF: atropine (0.5–1 mg, max 3 mg per handbook) → transcutaneous pacing or dopamine 2–20 mcg/kg/min or epinephrine 2–10 mcg/min; expert consultation / transvenous pacing.",
        review_notes: &[],
    },
    ContentDef {
        code: "algo.acls.tachycardia",
        version: "1.0.0",
        title: "Adult tachycardia with pulse",
        owner_code: "Med1d",
        kind: "algorithm",
        output: "reference",
        population: "Adults",
        sources: &[SourceRef { doc: "ACLS_HANDBOOK_2020", pages: "Tachycardia algorithm" }],
        summary: "Unstable → synchronized cardioversion (narrow regular 50–100 J; narrow irregular 120–200 J biphasic; wide regular 100 J; wide irregular: defibrillation dose). Stable narrow regular → vagal, adenosine 6 then 12 mg; wide regular → amiodarone 150 mg over 10 min or procainamide; torsades → magnesium 1–2 g.",
        review_notes: &[],
    },
    ContentDef {
        code: "algo.acls.post-rosc",
        version: "1.0.0",
        title: "Post-cardiac arrest care",
        owner_code: "Med1d",
        kind: "algorithm",
        output: "reference",
        population: "Adults",
        sources: &[SourceRef { doc: "ACLS_HANDBOOK_2020", pages: "Post-cardiac arrest care" }],
        summary: "Ventilate 10–12/min to PETCO₂ 35–40 mmHg, SpO₂ 92–98%; SBP >90 / MAP >65; 12-lead ECG for STEMI → PCI; targeted temperature management for comatose patients.",
        review_notes: &[],
    },
    ContentDef {
        code: "algo.pls.paediatric-arrest",
        version: "0.0.0",
        title: "Paediatric life support (PLS/PALS) arrest algorithm",
        owner_code: "Med1d",
        kind: "algorithm",
        output: "reference",
        population: "Children",
        sources: &[],
        summary: "NOT CONFIGURED — the supplied ACLS handbook covers child/infant BLS only. No paediatric drug or energy prompts are shown until an approved paediatric protocol is supplied.",
        review_notes: &["Clarify the intended meaning of \"PLS\" (spec §Med1d) and supply the approved paediatric algorithm."],
    },
];

pub fn content_key(code: &str, version: &str) -> String {
    format!("{code}@{version}")
}

pub fn find_content(code: &str, version: Option<&str>) -> Option<&'static ContentDef> {
    CONTENT.iter().find(|c| c.code == code && version.is_none_or(|v| c.version == v))
}

pub fn source_doc(id: &str) -> Option<&'static SourceDoc> {
    SOURCE_DOCS.iter().find(|d| d.id == id)
}
