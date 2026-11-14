//! Documented checklists (each item is recorded with time + author) and reference cards.
//! Wording is paraphrased from the cited sources; page references in registry.rs.
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistItem { pub id: &'static str, pub text: &'static str }
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistSection { pub id: &'static str, pub title: &'static str, pub items: &'static [ChecklistItem] }
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistDef { pub code: &'static str, pub version: &'static str, pub title: &'static str, pub owner_code: &'static str, pub sections: &'static [ChecklistSection] }

pub const CHECKLISTS: &[ChecklistDef] = &[
    ChecklistDef { code: "checklist.abcde-ed", version: "1.0.0", title: "ABCDE approach (Emergency STP)", owner_code: "Med1a", sections: &[
        ChecklistSection { id: "a", title: "A — Airway", items: &[
            ChecklistItem { id: "a_talk", text: "Can the patient talk? Look/listen/feel for obstruction, noisy breathing, hoarseness" },
            ChecklistItem { id: "a_cspine", text: "C-spine protected if trauma not excluded" },
            ChecklistItem { id: "a_manage", text: "Airway cleared; basic/advanced airway as needed" },
        ] },
        ChecklistSection { id: "b", title: "B — Breathing", items: &[
            ChecklistItem { id: "b_assess", text: "RR, chest movement, tracheal position, air entry, percussion, SpO₂" },
            ChecklistItem { id: "b_o2", text: "Oxygen started per oxygen guide (RR >20 or SpO₂ <94%)" },
            ChecklistItem { id: "b_ptx", text: "Tension/open pneumothorax excluded or decompressed" },
        ] },
        ChecklistSection { id: "c", title: "C — Circulation", items: &[
            ChecklistItem { id: "c_shock", text: "Signs of shock assessed (pulse, BP, capillary refill, peripheries)" },
            ChecklistItem { id: "c_bleed", text: "Bleeding controlled" },
            ChecklistItem { id: "c_iv", text: "Two large-bore IV cannulas; bloods incl. crossmatch sent" },
            ChecklistItem { id: "c_uo", text: "IV fluids started as indicated; urine output monitored" },
        ] },
        ChecklistSection { id: "d", title: "D — Disability", items: &[
            ChecklistItem { id: "d_avpu", text: "AVPU / GCS and pupils recorded" },
            ChecklistItem { id: "d_glucose", text: "Blood glucose checked" },
        ] },
        ChecklistSection { id: "e", title: "E — Exposure", items: &[
            ChecklistItem { id: "e_expose", text: "Fully exposed with privacy; temperature controlled" },
        ] },
    ] },
    ChecklistDef { code: "checklist.xabcde-trauma", version: "1.0.0", title: "Trauma primary survey — xABCDE (STG / ATLS 11)", owner_code: "Med1b", sections: &[
        ChecklistSection { id: "x", title: "x — Exsanguinating haemorrhage", items: &[
            ChecklistItem { id: "x_pressure", text: "Direct pressure / pressure dressing applied" },
            ChecklistItem { id: "x_tourniquet", text: "Tourniquet or haemostatic dressing for rapid extremity bleeding (time recorded)" },
            ChecklistItem { id: "x_mhp", text: "Massive haemorrhage protocol considered for class III/IV shock" },
        ] },
        ChecklistSection { id: "a", title: "A — Airway with C-spine motion restriction", items: &[
            ChecklistItem { id: "a_verbal", text: "Verbal response checked; suction; jaw thrust with inline stabilisation" },
            ChecklistItem { id: "a_collar", text: "Semirigid collar / spinal motion restriction" },
            ChecklistItem { id: "a_definitive", text: "Definitive airway if airway integrity doubtful or GCS ≤8–10 (LEMON assessed)" },
        ] },
        ChecklistSection { id: "b", title: "B — Breathing", items: &[
            ChecklistItem { id: "b_expose", text: "Neck and chest exposed; JVD, trachea, chest excursion, air entry, SpO₂" },
            ChecklistItem { id: "b_tension", text: "Tension pneumothorax decompressed then chest tube" },
            ChecklistItem { id: "b_o2", text: "Oxygen; EtCO₂ monitored when ventilated" },
        ] },
        ChecklistSection { id: "c", title: "C — Circulation & haemorrhage control", items: &[
            ChecklistItem { id: "c_iv", text: "Two 16G IV cannulas; type & crossmatch, ABG, UPT (females 15–49)" },
            ChecklistItem { id: "c_fluid", text: "Warmed RL 1 L adult (20 mL/kg if <40 kg) then blood for class III/IV" },
            ChecklistItem { id: "c_txa", text: "Tranexamic acid 1 g within 3 h of injury + 1 g over 8 h (severely injured)" },
            ChecklistItem { id: "c_source", text: "Source search: chest, abdomen, pelvis, long bones, external (E-FAST, CXR, pelvic XR)" },
            ChecklistItem { id: "c_binder", text: "Pelvic binder if pelvic fracture suspected (before intubation)" },
        ] },
        ChecklistSection { id: "d", title: "D — Disability", items: &[
            ChecklistItem { id: "d_gcs", text: "GCS, pupils, lateralising signs, cord level" },
            ChecklistItem { id: "d_glucose", text: "Glucose checked; repeat neuro exam after perfusion restored" },
        ] },
        ChecklistSection { id: "e", title: "E — Exposure", items: &[
            ChecklistItem { id: "e_expose", text: "Fully exposed; log roll with spinal precautions" },
            ChecklistItem { id: "e_warm", text: "Hypothermia prevented (warmer, blankets, warmed fluids)" },
        ] },
    ] },
    ChecklistDef { code: "checklist.trauma-transfer", version: "1.0.0", title: "Transfer readiness (Trauma STG ch. 15)", owner_code: "Med1b", sections: &[
        ChecklistSection { id: "t", title: "Before transfer", items: &[
            ChecklistItem { id: "t_airway", text: "Airway secured if required; suction; gastric tube if distension" },
            ChecklistItem { id: "t_breathing", text: "Oxygen / ventilation; chest tube if needed" },
            ChecklistItem { id: "t_bleeding", text: "External bleeding controlled; tourniquet time recorded" },
            ChecklistItem { id: "t_access", text: "Two large-bore IV lines; fluids/blood continuing" },
            ChecklistItem { id: "t_urine", text: "Urinary catheter (unless contraindicated); output monitored" },
            ChecklistItem { id: "t_spine", text: "Spinal motion restriction maintained" },
            ChecklistItem { id: "t_pregnancy", text: "Pregnancy >20 weeks: left tilt; receiving unit can manage mother and baby" },
            ChecklistItem { id: "t_handover", text: "Receiving facility contacted; documents, imaging, labs, MLC details handed over" },
        ] },
    ] },
    ChecklistDef { code: "checklist.burn-primary", version: "1.0.0", title: "Burn primary survey & first aid (Burns STG)", owner_code: "Med1c", sections: &[
        ChecklistSection { id: "p", title: "Primary survey", items: &[
            ChecklistItem { id: "p_airway", text: "Airway assessed for inhalation injury (soot, hoarseness, stridor, facial burns); C-spine considered" },
            ChecklistItem { id: "p_o2", text: "Humidified high-flow oxygen; SpO₂ monitored" },
            ChecklistItem { id: "p_iv", text: "Two wide-bore IV cannulas through unburnt skin" },
            ChecklistItem { id: "p_neuro", text: "Consciousness, pupils, glucose" },
            ChecklistItem { id: "p_expose", text: "Clothing and jewellery removed; hypothermia prevented" },
            ChecklistItem { id: "p_weight", text: "Weight measured/estimated before dressing" },
            ChecklistItem { id: "p_tt", text: "Tetanus toxoid 0.5 mL IM if not already given" },
            ChecklistItem { id: "p_analgesia", text: "Analgesia before wound cleaning" },
        ] },
    ] },
];

pub fn find_checklist(code: &str) -> Option<&'static ChecklistDef> {
    CHECKLISTS.iter().find(|c| c.code == code)
}

pub fn checklist_item_ids(code: &str) -> Vec<&'static str> {
    find_checklist(code).map(|c| c.sections.iter().flat_map(|s| s.items.iter().map(|i| i.id)).collect()).unwrap_or_default()
}

/// Trauma injury pathways — reference cards (STG Trauma chapters 5–10).
#[derive(Debug, Clone, Serialize)]
pub struct InjuryPathway { pub id: &'static str, pub title: &'static str, pub chapter: &'static str, pub points: &'static [&'static str] }
pub const INJURY_PATHWAYS: &[InjuryPathway] = &[
    InjuryPathway { id: "thoracic", title: "Thoracic trauma", chapter: "Ch. 5", points: &[
        "Tension pneumothorax: needle decompression then chest tube.",
        "Open pneumothorax: occlusive dressing taped on three sides, then chest tube.",
        "Massive haemothorax: chest tube; operative decision on physiology (ATLS 11 removed strict volume criteria).",
        "Use POCUS/E-FAST and bedside CXR; involve anaesthesia early for difficult airway.",
    ] },
    InjuryPathway { id: "abdomen_pelvis", title: "Abdominal & pelvic trauma", chapter: "Ch. 6", points: &[
        "Identify and stop bleeding during C; pelvic compression test once, carefully.",
        "Pelvic binder centred over greater trochanters, limbs internally rotated — before intubation.",
        "Activate massive transfusion early in haemorrhagic shock; non/transient responders to OT or IR.",
        "Look for seat-belt sign, Cullen/Grey-Turner, blood at meatus (no catheter — urethrogram).",
    ] },
    InjuryPathway { id: "head", title: "Head trauma", chapter: "Ch. 7", points: &[
        "GCS: mild 13–15, moderate 9–12, severe 3–8. Isolated TBI rarely causes hypotension — search for bleeding.",
        "Severe TBI: intubate; SpO₂ >98%, PaO₂ >100, PaCO₂ ~35 (avoid hyperventilation), SBP >100–110.",
        "Mild TBI CT indications include age >65, vomiting >2, LOC >5 min, amnesia >30 min, dangerous mechanism, anticoagulants.",
        "No steroids for raised ICP; hypertonic saline or mannitol per neurosurgery.",
    ] },
    InjuryPathway { id: "maxfac", title: "Oral & maxillofacial trauma", chapter: "Ch. 8", points: &[
        "Airway first: displaced maxilla, clots, teeth, dentures, tongue fall-back.",
        "Control bleeding: pressure, anterior/posterior nasal packing, reposition bone segments.",
        "Assume cervical spine injury with head/face trauma until cleared.",
    ] },
    InjuryPathway { id: "spine", title: "Spine trauma", chapter: "Ch. 9", points: &[
        "Collar and spinal motion restriction; avoid spine board >2 h; log roll for secondary survey.",
        "NEXUS / Canadian C-spine rule when appropriate; CT preferred imaging.",
        "Document level and ASIA impairment scale (ATLS 11).",
    ] },
    InjuryPathway { id: "msk", title: "Musculoskeletal trauma", chapter: "Ch. 10", points: &[
        "Stepwise bleeding control: pressure → dressing → proximal pressure → tourniquet → realign/splint.",
        "Bilateral femur fractures can cause major blood loss; splint long bones.",
        "Crush syndrome: aggressive normal saline, urine output target 200–300 mL/h per STG.",
    ] },
];

pub const MLC_TRIGGERS: &[&str] = &["Road traffic injury", "Assault / violence", "Burns (any)", "Poisoning", "Fall from height", "Industrial / occupational injury", "Firearm / explosive", "Unknown / brought dead", "Sexual assault"];
