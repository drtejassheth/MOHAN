//! Prescription writer: the rules that need no screen and no database.
//!
//! Brought over from RADHA's prescription writer (the same author's app). Medicines are written by composition
//! (generic names and strengths); a brand is optional and typed by the doctor. Generic names print in capitals,
//! as the medical council asks. MOHAN never suggests a dose: dose, timing and duration are the doctor's.
//!
//! The hints (an allergy on the patient's record, the same medicine twice, two medicines of one group) are for
//! the doctor to check on screen. They are never printed and never change what is written.
//!
//! The lists are data files of the server (`crates/mohan-api/data`): medicine compositions, WHO ICD-11 codes
//! (CC BY-ND 3.0 IGO, shown exactly as WHO publishes them) and RxNorm ingredient names (U.S. National Library
//! of Medicine). This file only parses and searches them.
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        fn $name() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| Regex::new($pat).expect("pattern"))
        }
    };
}

// ---------------- choices ----------------

pub const PAPERS: &[&str] = &["A4", "A5"];

pub const FORMS: &[&str] = &[
    "Tablet", "Capsule", "Syrup", "Suspension", "Drops", "Injection", "Infusion", "Cream", "Ointment", "Gel", "Lotion", "Inhaler", "Rotacap",
    "Respules", "Spray", "Sachet", "Suppository", "Lozenge", "Mouthwash", "Patch", "Shampoo", "Soap", "Other",
];

/// "Tablet" → "Tab." as written before the medicine's name.
pub fn form_short(form: &str) -> &'static str {
    match form {
        "Tablet" => "Tab.",
        "Capsule" => "Cap.",
        "Syrup" => "Syp.",
        "Suspension" => "Susp.",
        "Drops" => "Drops",
        "Injection" => "Inj.",
        "Infusion" => "Inf.",
        "Cream" => "Cream",
        "Ointment" => "Oint.",
        "Gel" => "Gel",
        "Lotion" => "Lotion",
        "Inhaler" => "Inhaler",
        "Rotacap" => "Rotacap",
        "Respules" => "Respules",
        "Spray" => "Spray",
        "Sachet" => "Sachet",
        "Suppository" => "Supp.",
        "Lozenge" => "Lozenge",
        "Mouthwash" => "Mouthwash",
        "Patch" => "Patch",
        "Shampoo" => "Shampoo",
        "Soap" => "Soap",
        _ => "",
    }
}

/// Timing choices: (code, plain words printed next to it). The doctor can also type their own.
pub const TIMINGS: &[(&str, &str)] = &[
    ("1-0-0", "morning"),
    ("0-1-0", "afternoon"),
    ("0-0-1", "night"),
    ("1-0-1", "morning and night"),
    ("1-1-0", "morning and afternoon"),
    ("0-1-1", "afternoon and night"),
    ("1-1-1", "morning, afternoon and night"),
    ("1-1-1-1", "four times a day"),
    ("SOS", "only when needed"),
    ("STAT", "once, straight away"),
    ("Once a week", ""),
    ("Alternate days", ""),
];
pub const FOOD: &[&str] = &["After food", "Before food", "With food", "Empty stomach", "At bedtime"];
/// Duration units: (as chosen, as printed for one).
pub const UNITS: &[(&str, &str)] = &[("days", "day"), ("weeks", "week"), ("months", "month"), ("continue", "Continue")];

/// Doses a day that a timing means, where it says so ("1-0-1" → 2). Used only to suggest a quantity to the pharmacy.
pub fn doses_per_day(timing: &str) -> Option<f64> {
    let t = timing.trim();
    if !t.is_empty() && t.split('-').count() >= 2 && t.split('-').all(|p| p.trim().parse::<f64>().is_ok()) {
        return Some(t.split('-').map(|p| p.trim().parse::<f64>().unwrap_or(0.0)).sum());
    }
    None
}

// ---------------- text helpers ----------------

/// Trimmed, control characters made spaces, at most `max` characters.
pub fn clean_text(v: &str, max: usize) -> String {
    let s: String = v.chars().map(|c| if (c as u32) < 0x20 && c != '\n' && c != '\t' { ' ' } else { c }).collect();
    s.trim().chars().take(max).collect::<String>().trim_end().to_string()
}

fn one_line(v: &str, max: usize) -> String {
    clean_text(&v.replace(['\n', '\t'], " "), max)
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Accents taken off, so "sjogren" finds "Sjögren". Compared text only; what is shown is never changed.
fn unaccent(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'À'..='Å' | 'Ā' | 'Ă' | 'Ą' => out.push('A'),
            'à'..='å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'Ç' | 'Ć' | 'Č' => out.push('C'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'È'..='Ë' | 'Ē' | 'Ę' | 'Ě' => out.push('E'),
            'è'..='ë' | 'ē' | 'ę' | 'ě' => out.push('e'),
            'Ì'..='Ï' | 'Ī' => out.push('I'),
            'ì'..='ï' | 'ī' | 'ı' => out.push('i'),
            'Ñ' | 'Ń' | 'Ň' => out.push('N'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'Ò'..='Ö' | 'Ø' | 'Ő' => out.push('O'),
            'ò'..='ö' | 'ø' | 'ő' => out.push('o'),
            'Ù'..='Ü' | 'Ū' | 'Ů' | 'Ű' => out.push('U'),
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => out.push('u'),
            'Ý' => out.push('Y'),
            'ý' | 'ÿ' => out.push('y'),
            'Ł' => out.push('L'),
            'ł' => out.push('l'),
            'Ś' | 'Š' | 'Ş' => out.push('S'),
            'ś' | 'š' | 'ş' => out.push('s'),
            'Ž' | 'Ź' | 'Ż' => out.push('Z'),
            'ž' | 'ź' | 'ż' => out.push('z'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            _ => out.push(c),
        }
    }
    out
}

// ---------------- the composition list ----------------

#[derive(Debug, Clone)]
pub struct Composition {
    pub comp: String,
    /// One of `FORMS`, or empty.
    pub form: &'static str,
    words: Vec<String>,
}

fn comp_words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| c.is_whitespace() || "()+,/".contains(c)).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Parses the composition list: "composition<TAB>form" a line, most common first; lines starting with # are notes.
pub fn parse_composition_list(tsv: &str) -> Vec<Composition> {
    let mut out = Vec::new();
    for line in tsv.split('\n') {
        if line.starts_with('#') {
            continue;
        }
        let mut cols = line.split('\t');
        let comp = cols.next().unwrap_or("").trim();
        if comp.is_empty() {
            continue;
        }
        let form = cols.next().unwrap_or("").trim();
        out.push(Composition { comp: comp.to_string(), form: FORMS.iter().find(|f| **f == form).copied().unwrap_or(""), words: comp_words(comp) });
    }
    out
}

/// Compositions whose words start with every word typed ("pan 40", "amox clav"); those starting with it come first.
pub fn search_compositions<'a>(list: &'a [Composition], query: &str, limit: usize) -> Vec<&'a Composition> {
    let qw: Vec<String> = comp_words(query).into_iter().take(6).collect();
    if qw.is_empty() {
        return vec![];
    }
    let mut hits: Vec<(u8, usize)> = Vec::new();
    for (i, e) in list.iter().enumerate() {
        if hits.len() >= 600 {
            break;
        }
        if qw.iter().all(|w| e.words.iter().any(|x| x.starts_with(w.as_str()))) {
            let rank = if e.words.first().is_some_and(|x| x.starts_with(qw[0].as_str())) { 0 } else { 1 };
            hits.push((rank, i));
        }
    }
    hits.sort();
    hits.into_iter().take(limit).map(|(_, i)| &list[i]).collect()
}

/// Does a saved medicine (composition and brand) match what is typed? For the doctor's own list.
pub fn matches_typed(composition: &str, brand: &str, query: &str) -> bool {
    let qw: Vec<String> = comp_words(query).into_iter().take(6).collect();
    if qw.is_empty() {
        return false;
    }
    let words = comp_words(&format!("{composition} {brand}"));
    qw.iter().all(|w| words.iter().any(|x| x.starts_with(w.as_str())))
}

// ---------------- ingredients ----------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ingredient {
    pub name: String,
    pub strength: String,
}

/// Splits at a plus sign that has a space on both sides, or that is followed by a letter ("B1+B6"), not "50mg+5ml".
fn split_plus(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '+' {
            let spaced = i > 0 && chars[i - 1].is_whitespace() && i + 1 < chars.len() && chars[i + 1].is_whitespace();
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if spaced || (j < chars.len() && chars[j].is_ascii_alphabetic()) {
                parts.push(std::mem::take(&mut cur));
                i += 1;
                continue;
            }
        }
        cur.push(chars[i]);
        i += 1;
    }
    parts.push(cur);
    parts
}

re!(re_bracket_strength, r"^(.*?)\s*\(([^()]*)\)\s*$");
re!(re_typed_strength, r"(?s)^(.*?[A-Za-z)])\s+(\d.*)$");

/// "Domperidone (30mg) + Rabeprazole (20mg)" → Domperidone 30mg, Rabeprazole 20mg. Typed text works too.
pub fn parse_composition(text: &str) -> Vec<Ingredient> {
    let mut out = Vec::new();
    for part in split_plus(text) {
        let s = part.trim();
        if s.is_empty() {
            continue;
        }
        if let Some(m) = re_bracket_strength().captures(s) {
            if !m[1].is_empty() {
                out.push(Ingredient { name: m[1].trim().to_string(), strength: m[2].trim().to_string() });
                continue;
            }
        }
        if let Some(m) = re_typed_strength().captures(s) {
            out.push(Ingredient { name: m[1].trim().to_string(), strength: m[2].trim().to_string() });
            continue;
        }
        out.push(Ingredient { name: s.to_string(), strength: String::new() });
    }
    out
}

/// How the composition is printed: generic names in capitals, strengths as written.
pub fn printed_composition(text: &str) -> String {
    parse_composition(text)
        .iter()
        .map(|p| if p.strength.is_empty() { p.name.to_uppercase() } else { format!("{} {}", p.name.to_uppercase(), p.strength) })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Salt words dropped from the end of a name, so "Atorvastatin Calcium" and "Atorvastatin" are one medicine.
pub const SALTS: &[&str] = &[
    "hydrochloride", "hcl", "sodium", "disodium", "potassium", "calcium", "magnesium", "maleate", "sulfate", "phosphate", "succinate", "tartrate",
    "bitartrate", "citrate", "besylate", "besilate", "mesylate", "dimesylate", "fumarate", "acetate", "bromide", "hydrobromide", "dihydrate",
    "monohydrate", "trihydrate", "hemihydrate", "propionate", "dipropionate", "valerate", "furoate", "proxetil", "axetil", "pivoxil", "gluconate",
    "lactate", "nitrate", "hyclate", "oxalate", "pamoate", "embonate", "decanoate", "palmitate", "estolate", "stearate", "ethylsuccinate",
    "trometamol", "tromethamine", "medoxomil", "cilexetil", "arginine", "erbumine", "tert-butylamine",
];

/// Two spellings of one medicine → one name.
const SAME: &[(&str, &str)] = &[
    ("amoxycillin", "amoxicillin"),
    ("acetaminophen", "paracetamol"),
    ("frusemide", "furosemide"),
    ("cephalexin", "cefalexin"),
    ("albuterol", "salbutamol"),
    ("lignocaine", "lidocaine"),
    ("glyburide", "glibenclamide"),
    ("epinephrine", "adrenaline"),
    ("clavulanate", "clavulanic acid"),
    ("clavulanic", "clavulanic acid"),
    ("levothyroxine", "thyroxine"),
    ("l-thyroxine", "thyroxine"),
    ("cholecalciferol", "vitamin d3"),
    ("vitamin d", "vitamin d3"),
    ("co-trimoxazole", "sulfamethoxazole"),
    ("cotrimoxazole", "sulfamethoxazole"),
    ("acetylsalicylic acid", "aspirin"),
    ("metformine", "metformin"),
    ("omeprazol", "omeprazole"),
];

re!(re_in_brackets, r"\(.*?\)");
re!(re_not_name, r"[^a-z0-9 \-]+");

/// One name for one medicine: lower case, sulph/sulf joined, salt words dropped, known spellings joined.
pub fn ingredient_key(name: &str) -> String {
    let s = name.to_lowercase();
    let s = re_in_brackets().replace_all(&s, " ").replace("sulph", "sulf");
    let s = squeeze(&re_not_name().replace_all(&s, " "));
    let mut words: Vec<&str> = s.split(' ').collect();
    while words.len() > 1 && SALTS.contains(words.last().unwrap()) {
        words.pop();
    }
    let s = words.join(" ");
    SAME.iter().find(|(a, _)| *a == s).map(|(_, b)| b.to_string()).unwrap_or(s)
}

fn keys_of(composition: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in parse_composition(composition) {
        let k = ingredient_key(&p.name);
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// The medicine names of a composition, one for each, as used to match stock and allergies.
pub fn ingredient_keys(composition: &str) -> Vec<String> {
    keys_of(composition)
}

/// Medicines given together only on purpose: two of one group is worth a second look. For the doctor to review.
pub const GROUPS: &[(&str, &[&str])] = &[
    ("acid reducers (PPI)", &["omeprazole", "esomeprazole", "pantoprazole", "rabeprazole", "lansoprazole", "dexlansoprazole", "ilaprazole", "dexrabeprazole", "vonoprazan", "tegoprazan"]),
    (
        "NSAID pain medicines",
        &[
            "aceclofenac", "diclofenac", "ibuprofen", "naproxen", "etoricoxib", "celecoxib", "etodolac", "ketorolac", "mefenamic acid", "piroxicam", "lornoxicam",
            "meloxicam", "nimesulide", "indomethacin", "ketoprofen", "dexketoprofen", "flurbiprofen", "tenoxicam", "nabumetone", "aspirin",
        ],
    ),
    ("statins", &["atorvastatin", "rosuvastatin", "simvastatin", "pravastatin", "pitavastatin", "lovastatin", "fluvastatin"]),
    (
        "ACE inhibitors and ARBs",
        &[
            "enalapril", "ramipril", "lisinopril", "perindopril", "captopril", "trandolapril", "fosinopril", "benazepril", "quinapril", "losartan", "telmisartan",
            "olmesartan", "valsartan", "irbesartan", "candesartan", "azilsartan", "eprosartan",
        ],
    ),
    ("sulfonylureas", &["glimepiride", "gliclazide", "glipizide", "glibenclamide", "tolbutamide", "chlorpropamide"]),
    ("DPP-4 inhibitors", &["sitagliptin", "vildagliptin", "linagliptin", "saxagliptin", "teneligliptin", "alogliptin", "evogliptin"]),
    ("SGLT2 inhibitors", &["dapagliflozin", "empagliflozin", "canagliflozin", "remogliflozin", "ertugliflozin", "sotagliflozin"]),
    ("benzodiazepines", &["alprazolam", "clonazepam", "diazepam", "lorazepam", "etizolam", "chlordiazepoxide", "nitrazepam", "clobazam", "midazolam"]),
];
const NSAIDS: usize = 1;

const PENICILLINS: &[&str] = &[
    "amoxicillin", "ampicillin", "cloxacillin", "flucloxacillin", "dicloxacillin", "piperacillin", "penicillin", "benzathine penicillin", "benzylpenicillin",
    "phenoxymethylpenicillin", "procaine penicillin", "ticarcillin", "oxacillin", "bacampicillin",
];
const MACROLIDES: &[&str] = &["azithromycin", "clarithromycin", "erythromycin", "roxithromycin"];

/// Allergy words that mean a whole group: (the words, the group's name, does this medicine belong).
fn allergy_group(term: &str, key: &str) -> Option<&'static str> {
    let nsaid = GROUPS[NSAIDS].1.contains(&key);
    match term {
        "penicillin" | "penicillins" if PENICILLINS.contains(&key) => Some("penicillins"),
        "sulfa" | "sulfa drugs" | "sulfonamide" | "sulfonamides" if (key.starts_with("sulfa") || key.starts_with("silver sulfadiazine")) && key != "sulfate" => Some("sulfa medicines"),
        "cephalosporin" | "cephalosporins" if key.starts_with("cef") || key.starts_with("ceph") => Some("cephalosporins"),
        "nsaid" | "nsaids" if nsaid => Some("NSAID pain medicines"),
        "aspirin" if nsaid && key != "aspirin" => Some("NSAIDs (they can react like aspirin)"),
        "quinolone" | "quinolones" | "fluoroquinolone" | "fluoroquinolones" if key.ends_with("floxacin") => Some("quinolones"),
        "macrolide" | "macrolides" if MACROLIDES.contains(&key) => Some("macrolides"),
        _ => None,
    }
}

re!(re_allergy_split, r"[,;\n]|\band\b");
re!(re_allergy_filler, r"\b(allergy|allergic|to|drugs?|tablets?|medicines?)\b");
re!(re_no_allergy, r"^(nil|none|no|nkda|nka|nkfa|na|n/a|not known|unknown|no known( drug)? allerg(y|ies)|no allerg(y|ies)|-+)$");

/// The allergy words written on the record ("Penicillin, sulfa drugs"), without "nil" or "none".
pub fn allergy_terms(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    // A slash separates too, except in "n/a".
    let chars: Vec<char> = lower.chars().collect();
    let mut s = String::with_capacity(lower.len());
    for (i, c) in chars.iter().enumerate() {
        let is_na = *c == '/' && chars.get(i + 1) == Some(&'a') && !chars.get(i + 2).is_some_and(|n| n.is_alphanumeric() || *n == '_');
        s.push(if *c == '/' && !is_na { ',' } else { *c });
    }
    re_allergy_split()
        .split(&s)
        .map(|t| squeeze(&re_allergy_filler().replace_all(t, " ").replace("sulph", "sulf")))
        .filter(|t| t.chars().count() >= 3 && !re_no_allergy().is_match(t))
        .collect()
}

/// Is `needle` (four letters or more) a whole word of `hay`?
fn has_word(hay: &str, needle: &str) -> bool {
    if needle.chars().count() < 4 {
        return false;
    }
    let mut from = 0;
    while let Some(at) = hay[from..].find(needle) {
        let start = from + at;
        let end = start + needle.len();
        let before = hay[..start].chars().next_back().is_none_or(|c| !c.is_ascii_lowercase());
        let after = hay[end..].chars().next().is_none_or(|c| !c.is_ascii_lowercase());
        if before && after {
            return true;
        }
        from = start + hay[start..].chars().next().map_or(1, |c| c.len_utf8());
    }
    false
}

// ---------------- one medicine ----------------

fn lenient_n<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Number(n) => n.as_f64().map(|f| f.round() as i64),
        serde_json::Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f.round() as i64),
        _ => None,
    })
}

/// One medicine as the doctor writes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Med {
    /// Generic names and strengths, e.g. "Paracetamol (650mg)".
    pub composition: String,
    pub brand: String,
    /// One of `FORMS`, or empty.
    pub form: String,
    pub dose: String,
    pub timing: String,
    pub food: String,
    /// Duration: a whole number of `unit`.
    #[serde(deserialize_with = "lenient_n")]
    pub n: Option<i64>,
    /// "days", "weeks", "months", "continue" or empty.
    pub unit: String,
    pub note: String,
}

impl Med {
    pub fn is_blank(&self) -> bool {
        self.composition.trim().is_empty() && self.brand.trim().is_empty()
    }
}

/// A medicine row as saved: trimmed, lengths capped, duration as a whole number and a unit.
pub fn clean_med(m: &Med) -> Med {
    let unit = if UNITS.iter().any(|(u, _)| *u == m.unit) { m.unit.clone() } else { String::new() };
    let n = match m.n {
        Some(n) if !unit.is_empty() && unit != "continue" && (1..=999).contains(&n) => Some(n),
        _ => None,
    };
    Med {
        composition: squeeze(&one_line(&m.composition, 300)),
        brand: one_line(&m.brand, 80),
        form: if FORMS.contains(&m.form.as_str()) { m.form.clone() } else { String::new() },
        dose: one_line(&m.dose, 40),
        timing: one_line(&m.timing, 40),
        food: one_line(&m.food, 30),
        n,
        unit,
        note: one_line(&m.note, 200),
    }
}

/// "Tab. PANTOPRAZOLE 40mg", with the brand in brackets when given.
pub fn med_label(m: &Med) -> String {
    let comp = printed_composition(&m.composition);
    let name = if comp.is_empty() { m.brand.to_uppercase() } else { comp.clone() };
    let lead = [form_short(&m.form), name.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    if !comp.is_empty() && !m.brand.is_empty() { format!("{lead} ({})", m.brand) } else { lead }
}

pub fn duration_text(m: &Med) -> String {
    if m.unit == "continue" {
        return "Continue".into();
    }
    match (UNITS.iter().find(|(u, _)| *u == m.unit), m.n) {
        (Some((many, one)), Some(n)) if n > 0 => format!("{n} {}", if n == 1 { one } else { many }),
        _ => String::new(),
    }
}

/// Days a duration covers, where it says so (5 days → 5, 2 weeks → 14, 1 month → 30).
pub fn duration_days(m: &Med) -> Option<i64> {
    let n = m.n.filter(|n| *n > 0)?;
    match m.unit.as_str() {
        "days" => Some(n),
        "weeks" => Some(n * 7),
        "months" => Some(n * 30),
        _ => None,
    }
}

/// "1 tab · 1-0-1 (morning and night) · After food · for 5 days"
pub fn dose_line(m: &Med) -> String {
    let words = TIMINGS.iter().find(|(c, _)| *c == m.timing).map(|(_, w)| *w).unwrap_or("");
    let timing = if m.timing.is_empty() { String::new() } else if words.is_empty() { m.timing.clone() } else { format!("{} ({words})", m.timing) };
    let d = duration_text(m);
    let dur = if d.is_empty() || d == "Continue" { d } else { format!("for {d}") };
    [m.dose.as_str(), timing.as_str(), m.food.as_str(), dur.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ")
}

// ---------------- hints for the doctor ----------------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Warning {
    /// "allergy", "duplicate" or "group".
    pub kind: &'static str,
    pub text: String,
    /// The medicines it is about, counted from 1.
    pub meds: Vec<usize>,
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Hints for the doctor. `allergies`: the allergy words on the patient's record, as one text.
pub fn warnings(meds: &[Med], allergies: &str) -> Vec<Warning> {
    struct Row<'a> {
        i: usize,
        m: &'a Med,
        keys: Vec<String>,
    }
    let rows: Vec<Row> = meds.iter().enumerate().map(|(i, m)| Row { i: i + 1, m, keys: keys_of(&m.composition) }).filter(|r| !r.keys.is_empty() || !r.m.brand.is_empty()).collect();
    let terms = allergy_terms(allergies);
    let mut out = Vec::new();
    for r in &rows {
        let label = med_label(r.m);
        for t in &terms {
            let tk = ingredient_key(t);
            let direct = r.keys.iter().any(|k| *k == tk || has_word(k, t) || has_word(t, k)) || (!r.m.brand.is_empty() && has_word(&r.m.brand.to_lowercase(), t));
            if direct {
                out.push(Warning { kind: "allergy", text: format!("Allergy: the record says “{t}”, and medicine {} ({label}) contains it.", r.i), meds: vec![r.i] });
            } else if let Some(group) = r.keys.iter().find_map(|k| allergy_group(t, k)) {
                out.push(Warning { kind: "allergy", text: format!("Allergy: the record says “{t}”, and medicine {} ({label}) is one of the {group}.", r.i), meds: vec![r.i] });
            }
        }
    }
    for a in 0..rows.len() {
        for b in a + 1..rows.len() {
            let (ra, rb) = (&rows[a], &rows[b]);
            let same: Vec<&String> = ra.keys.iter().filter(|k| rb.keys.contains(k)).collect();
            for k in &same {
                out.push(Warning { kind: "duplicate", text: format!("{} is in medicine {} and medicine {}.", capital(k), ra.i, rb.i), meds: vec![ra.i, rb.i] });
            }
            for (group, members) in GROUPS {
                let ga: Vec<&String> = ra.keys.iter().filter(|k| members.contains(&k.as_str())).collect();
                let gb: Vec<&String> = rb.keys.iter().filter(|k| members.contains(&k.as_str())).collect();
                if !ga.is_empty() && !gb.is_empty() && ga.iter().chain(gb.iter()).any(|k| !same.contains(k)) {
                    let mut names: Vec<&str> = Vec::new();
                    for k in ga.iter().chain(gb.iter()) {
                        if !names.contains(&k.as_str()) {
                            names.push(k.as_str());
                        }
                    }
                    out.push(Warning { kind: "group", text: format!("Medicines {} and {} are both {group} ({}).", ra.i, rb.i, names.join(", ")), meds: vec![ra.i, rb.i] });
                }
            }
        }
    }
    out
}

/// What a prescription still needs before it can be issued (empty when ready).
pub fn issue_problems(meds: &[Med], advice: &str, tests: &str) -> Vec<String> {
    let rows: Vec<Med> = meds.iter().map(clean_med).filter(|m| !m.is_blank()).collect();
    let mut out = Vec::new();
    if rows.is_empty() && advice.trim().is_empty() && tests.trim().is_empty() {
        out.push("Add at least one medicine, advice or test.".to_string());
    }
    for (i, m) in rows.iter().enumerate() {
        if m.composition.is_empty() {
            out.push(format!("Medicine {}: write the composition (generic name), not only the brand.", i + 1));
        }
    }
    out
}

/// "Viral fever · 2 medicines · tests"
pub fn summary_of(diagnosis: &str, meds: &[Med], tests: &str) -> String {
    let n = meds.iter().filter(|m| !m.is_blank()).count();
    let count = match n {
        0 => String::new(),
        1 => "1 medicine".to_string(),
        n => format!("{n} medicines"),
    };
    let parts: Vec<&str> = [diagnosis.trim(), count.as_str(), if tests.trim().is_empty() { "" } else { "tests" }].into_iter().filter(|s| !s.is_empty()).collect();
    if parts.is_empty() { "No medicines".into() } else { parts.join(" · ") }
}

// ---------------- templates ----------------

/// What a template or a repeated prescription carries: never one visit's complaints, findings or vitals.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RxBody {
    pub diagnosis: String,
    pub dx: Vec<Dx>,
    pub meds: Vec<Med>,
    pub advice: String,
    pub tests: String,
}

/// Adds a template's medicines, advice, tests and codes to what is already written, without repeating a medicine or a line.
pub fn apply_template(now: &RxBody, tpl: &RxBody) -> RxBody {
    let mut meds: Vec<Med> = now.meds.iter().filter(|m| !m.is_blank()).cloned().collect();
    for m in tpl.meds.iter().map(clean_med).filter(|m| !m.is_blank()) {
        if !meds.iter().any(|x| !x.composition.is_empty() && x.composition.eq_ignore_ascii_case(&m.composition)) {
            meds.push(m);
        }
    }
    // Lines of the template that are not already written are added below what is there.
    let join = |a: &str, b: &str| {
        let mut out: Vec<&str> = a.trim().lines().collect();
        for line in b.trim().lines() {
            if !line.trim().is_empty() && !out.iter().any(|x| x.trim().eq_ignore_ascii_case(line.trim())) {
                out.push(line);
            }
        }
        out.join("\n")
    };
    RxBody {
        diagnosis: if now.diagnosis.trim().is_empty() { tpl.diagnosis.trim().to_string() } else { now.diagnosis.clone() },
        dx: if now.dx.is_empty() { clean_dx(&tpl.dx) } else { now.dx.clone() },
        meds,
        advice: join(&now.advice, &tpl.advice),
        tests: join(&now.tests, &tpl.tests),
    }
}

// ---------------- WHO ICD-11 ----------------

#[derive(Debug, Clone)]
pub struct IcdEntry {
    pub code: String,
    pub title: String,
    words: Vec<String>,
    same: Vec<String>,
}

/// One diagnosis code picked by the doctor, exactly as WHO gives it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dx {
    pub code: String,
    pub title: String,
}

fn icd_words(s: &str) -> Vec<String> {
    unaccent(s).to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

re!(re_ae_oe, r"ae|oe");
re!(re_tre, r"([tb])re$");
re!(re_ise, r"([iy])s(e|a)");

/// One spelling for words that British and American English write differently (anaemia/anemia, tumour/tumor,
/// generalised/generalized). Used only to compare, on both sides; WHO's titles themselves are never changed.
fn same_spelling(w: &str) -> String {
    let w = re_ae_oe().replace_all(w, "e").replace("our", "or");
    let w = re_tre().replace(&w, "${1}er");
    re_ise().replace_all(&w, "${1}z${2}").replace("sulph", "sulf")
}

/// Parses the ICD-11 list: "code<TAB>title" a line; lines starting with # are notes.
pub fn parse_icd_list(tsv: &str) -> Vec<IcdEntry> {
    let mut out = Vec::new();
    for line in tsv.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((code, title)) = line.split_once('\t') {
            if !code.is_empty() && !title.is_empty() {
                let words = icd_words(title);
                let same = words.iter().map(|w| same_spelling(w)).collect();
                out.push(IcdEntry { code: code.to_string(), title: title.to_string(), words, same });
            }
        }
    }
    out
}

/// Diagnoses matching what is typed: a code ("5A11", "ba00") or words of the title in any order ("type 2 diab").
/// Codes first, then titles that start with the first word typed, shorter titles before longer.
pub fn search_icd<'a>(list: &'a [IcdEntry], query: &str, limit: usize) -> Vec<&'a IcdEntry> {
    let qw: Vec<String> = icd_words(query).into_iter().take(6).collect();
    if qw.is_empty() {
        return vec![];
    }
    let qs: Vec<String> = qw.iter().map(|w| same_spelling(w)).collect();
    let q = query.trim();
    let as_code = if q.chars().any(char::is_whitespace) { None } else { Some(q.to_uppercase()) };
    let mut hits: Vec<(u8, usize, usize)> = Vec::new();
    for (i, e) in list.iter().enumerate() {
        if as_code.as_ref().is_some_and(|c| e.code.starts_with(c.as_str())) {
            hits.push((0, e.code.len(), i));
        } else if (0..qw.len()).all(|k| e.words.iter().any(|x| x.starts_with(qw[k].as_str())) || e.same.iter().any(|x| x.starts_with(qs[k].as_str()))) {
            let first = e.words.first().is_some_and(|x| x.starts_with(qw[0].as_str())) || e.same.first().is_some_and(|x| x.starts_with(qs[0].as_str()));
            hits.push((if first { 1 } else { 2 }, e.title.chars().count(), i));
        }
    }
    hits.sort();
    hits.into_iter().take(limit).map(|(_, _, i)| &list[i]).collect()
}

re!(re_icd_code, r"^[0-9A-Z][0-9A-Z.]{2,15}$");

/// The codes kept with a prescription: code and title, no repeats, at most 12.
pub fn clean_dx(list: &[Dx]) -> Vec<Dx> {
    let mut out: Vec<Dx> = Vec::new();
    for d in list {
        let code = one_line(&d.code, 20);
        let title = one_line(&d.title, 250);
        if re_icd_code().is_match(&code) && !title.is_empty() && !out.iter().any(|x| x.code == code) {
            out.push(Dx { code, title });
        }
        if out.len() == 12 {
            break;
        }
    }
    out
}

// ---------------- RxNorm ingredient names ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RxNorm {
    pub rxcui: String,
    pub name: String,
    /// RxNorm lists the medicine under another (United States) name than the one written.
    pub us: bool,
}

/// Parses the RxNorm ingredient list ("rxcui<TAB>name" a line; # notes) → name in lower case → (rxcui, name).
pub fn parse_rx_ingredients(tsv: &str) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    for line in tsv.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((rxcui, name)) = line.split_once('\t') {
            if !rxcui.is_empty() && !name.is_empty() {
                out.entry(name.to_lowercase()).or_insert_with(|| (rxcui.to_string(), name.to_string()));
            }
        }
    }
    out
}

/// Names used in India (and other spellings in the composition list) → the name RxNorm lists the medicine under.
/// This matching is MOHAN's and RADHA's own, not RxNorm's; a test checks that every name on the right is in RxNorm.
pub const US_NAMES: &[(&str, &str)] = &[
    ("paracetamol", "acetaminophen"),
    ("salbutamol", "albuterol"),
    ("levosalbutamol", "levalbuterol"),
    ("adrenaline", "epinephrine"),
    ("noradrenaline", "norepinephrine"),
    ("frusemide", "furosemide"),
    ("torasemide", "torsemide"),
    ("lignocaine", "lidocaine"),
    ("glibenclamide", "glyburide"),
    ("thyroxine", "levothyroxine"),
    ("amoxycillin", "amoxicillin"),
    ("cefalexin", "cephalexin"),
    ("rifampicin", "rifampin"),
    ("aciclovir", "acyclovir"),
    ("benzylpenicillin", "penicillin g"),
    ("phenoxymethylpenicillin", "penicillin v"),
    ("clavulanic acid", "clavulanate"),
    ("potassium clavulanate", "clavulanate"),
    ("tazobactum", "tazobactam"),
    ("beclometasone", "beclomethasone"),
    ("pethidine", "meperidine"),
    ("ciclosporin", "cyclosporine"),
    ("chlorphenamine", "chlorpheniramine"),
    ("dicycloverine", "dicyclomine"),
    ("glyceryl trinitrate", "nitroglycerin"),
    ("isoprenaline", "isoproterenol"),
    ("clomifene", "clomiphene"),
    ("phenobarbitone", "phenobarbital"),
    ("hydroxycarbamide", "hydroxyurea"),
    ("mesalazine", "mesalamine"),
    ("ethinylestradiol", "ethinyl estradiol"),
    ("oestradiol", "estradiol"),
    ("sodium valproate", "valproate"),
    ("divalproex", "valproate"),
    ("hyoscine", "scopolamine"),
    ("hyoscine butylbromide", "butylscopolamine"),
    ("suxamethonium", "succinylcholine"),
    ("metamizole", "dipyrone"),
    ("simeticone", "simethicone"),
    ("activated dimethicone", "simethicone"),
    ("dimeticone", "dimethicone"),
    ("methylcobalamin", "mecobalamin"),
    ("cyanocobalamin", "vitamin b12"),
    ("nicotinamide", "niacinamide"),
    ("vitamin c", "ascorbic acid"),
    ("vitamin b1", "thiamine"),
    ("vitamin b2", "riboflavin"),
    ("colecalciferol", "cholecalciferol"),
    ("l-methyl folate", "levomefolate"),
    ("coenzyme q10", "ubidecarenone"),
    ("levo-carnitine", "levocarnitine"),
    ("l-arginine", "arginine"),
    ("myo-inositol", "inositol"),
    ("d-panthenol", "dexpanthenol"),
    ("rutoside", "rutin"),
    ("bromelain", "bromelains"),
    ("aluminium hydroxide", "aluminum hydroxide"),
    ("milk of magnesia", "magnesium hydroxide"),
    ("liquid paraffin", "mineral oil"),
    ("dextrose", "glucose"),
    ("povidone iodine", "povidone-iodine"),
    ("hydroxypropylmethylcellulose", "hypromellose"),
    ("chlorbutol", "chlorobutanol"),
];

/// A metal or ion on its own. A name is never shortened to these: sodium lactate is not sodium.
const IONS: &[&str] = &[
    "sodium", "potassium", "calcium", "magnesium", "zinc", "ammonium", "aluminium", "aluminum", "iron", "ferrous", "ferric", "lithium", "bismuth", "copper",
    "manganese", "selenium", "chromium", "strontium", "barium", "silver",
];

re!(re_water, r" (anhydrous|(hemi|mono|di|tri|tetra|penta|hexa|hepta|octa|nona|deca|dodeca)?hydrate)$");

/// The names to look a generic up under: as written, without its water of crystallisation, then without its salt
/// words, one at a time from the end ("metoprolol succinate" → "metoprolol"). It stops before a name made only of
/// salt and metal words, and never turns a nitrate of isosorbide into isosorbide: those are other substances.
fn lookup_names(full: &str) -> Vec<String> {
    let dry = re_water().replace(full, "").to_string();
    let mut out = vec![full.to_string()];
    if dry != full {
        out.push(dry.clone());
    }
    let mut w: Vec<&str> = dry.split(' ').collect();
    while w.len() > 1 && SALTS.contains(w.last().unwrap()) {
        let cut = w.pop().unwrap();
        let rest = w.join(" ");
        if rest.split(' ').all(|x| SALTS.contains(&x) || IONS.contains(&x)) || (rest == "isosorbide" && cut.ends_with("nitrate")) {
            break;
        }
        out.push(rest);
    }
    out
}

/// The RxNorm ingredient for a generic name, or none.
pub fn rxnorm_for(name: &str, index: &HashMap<String, (String, String)>) -> Option<RxNorm> {
    let lower = name.to_lowercase();
    let full = squeeze(&re_in_brackets().replace_all(&lower, " ").replace("sulph", "sulf"));
    if full.is_empty() || index.is_empty() {
        return None;
    }
    for c in lookup_names(&full) {
        if let Some((rxcui, n)) = index.get(&c) {
            return Some(RxNorm { rxcui: rxcui.clone(), name: n.clone(), us: false });
        }
        if let Some((_, us)) = US_NAMES.iter().find(|(a, _)| *a == c) {
            if let Some((rxcui, n)) = index.get(*us) {
                return Some(RxNorm { rxcui: rxcui.clone(), name: n.clone(), us: true });
            }
        }
    }
    None
}

/// One entry for each ingredient of a composition that RxNorm lists.
pub fn rxnorm_of_composition(composition: &str, index: &HashMap<String, (String, String)>) -> Vec<RxNorm> {
    let mut out: Vec<RxNorm> = Vec::new();
    for part in parse_composition(composition) {
        if let Some(hit) = rxnorm_for(&part.name, index) {
            if !out.iter().any(|x| x.rxcui == hit.rxcui) {
                out.push(hit);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn med(composition: &str) -> Med {
        Med { composition: composition.into(), ..Default::default() }
    }

    fn list() -> Vec<Composition> {
        parse_composition_list(
            "# a note\nPantoprazole (40mg)\tTablet\nDomperidone (30mg) + Pantoprazole (40mg)\tCapsule\nAceclofenac (100mg) + Paracetamol (325mg)\tTablet\nParacetamol (650mg)\tTablet\nAmoxycillin (500mg) + Clavulanic Acid (125mg)\tTablet\nParacetamol (125mg/5ml)\tSyrup\nVitamin D3 (Cholecalciferol) (60000IU)\tCapsule\n\n",
        )
    }

    #[test]
    fn composition_search_matches_the_start_of_each_word_typed() {
        let l = list();
        assert_eq!(l.len(), 7);
        assert_eq!(l[1].form, "Capsule");
        let found = |q: &str| search_compositions(&l, q, 12).iter().map(|e| e.comp.as_str()).collect::<Vec<_>>();
        assert_eq!(found("pan 40"), ["Pantoprazole (40mg)", "Domperidone (30mg) + Pantoprazole (40mg)"]);
        assert_eq!(found("parac"), ["Paracetamol (650mg)", "Paracetamol (125mg/5ml)", "Aceclofenac (100mg) + Paracetamol (325mg)"]);
        assert_eq!(found("amox clav"), ["Amoxycillin (500mg) + Clavulanic Acid (125mg)"]);
        assert!(found("cetamol").is_empty());
        assert!(found("  ").is_empty());
        assert_eq!(search_compositions(&l, "p", 2).len(), 2);
        assert!(matches_typed("Paracetamol (650mg)", "Dolo 650", "dolo"));
        assert!(!matches_typed("Pantoprazole (40mg)", "", "dolo"));
    }

    #[test]
    fn compositions_split_into_names_and_strengths_and_print_in_capitals() {
        let p = |t: &str| parse_composition(t).into_iter().map(|i| (i.name, i.strength)).collect::<Vec<_>>();
        assert_eq!(p("Domperidone (30mg) + Rabeprazole (20mg)"), [("Domperidone".into(), "30mg".into()), ("Rabeprazole".into(), "20mg".into())]);
        assert_eq!(p("Vitamin D3 (Cholecalciferol) (60000IU)"), [("Vitamin D3 (Cholecalciferol)".to_string(), "60000IU".to_string())]);
        assert_eq!(p("Paracetamol 650mg"), [("Paracetamol".to_string(), "650mg".to_string())]);
        assert_eq!(p("Calamine lotion"), [("Calamine lotion".to_string(), String::new())]);
        assert_eq!(p("Vitamin B1+B6"), [("Vitamin B1".to_string(), String::new()), ("B6".to_string(), String::new())]);
        assert_eq!(printed_composition("Amoxycillin (500mg) + Clavulanic Acid (125mg)"), "AMOXYCILLIN 500mg + CLAVULANIC ACID 125mg");
        assert_eq!(printed_composition("Paracetamol (125mg/5ml)"), "PARACETAMOL 125mg/5ml");
        assert_eq!(printed_composition(""), "");
    }

    #[test]
    fn one_medicine_has_one_key() {
        assert_eq!(ingredient_key("Atorvastatin Calcium"), "atorvastatin");
        assert_eq!(ingredient_key("Diclofenac Sodium"), "diclofenac");
        assert_eq!(ingredient_key("Amoxycillin"), "amoxicillin");
        assert_eq!(ingredient_key("Frusemide"), "furosemide");
        assert_eq!(ingredient_key("Calcium Carbonate"), "calcium carbonate");
        assert_eq!(ingredient_key("Calcium"), "calcium");
        assert_eq!(ingredient_key("Sulphamethoxazole"), "sulfamethoxazole");
        assert_eq!(ingredient_key("Telmisartan (40mg)"), "telmisartan");
    }

    #[test]
    fn allergy_text_drops_nil_and_filler_words() {
        for none in ["Nil", "none", "NKDA", "No known allergies", "N/A", "-", ""] {
            assert!(allergy_terms(none).is_empty(), "{none}");
        }
        assert_eq!(allergy_terms("Penicillin, sulpha drugs; allergic to aspirin"), ["penicillin", "sulfa", "aspirin"]);
        assert_eq!(allergy_terms("Ibuprofen and dust"), ["ibuprofen", "dust"]);
        assert_eq!(allergy_terms("penicillin/sulfa"), ["penicillin", "sulfa"]);
    }

    #[test]
    fn hints_for_allergy_the_same_medicine_twice_and_two_of_one_group() {
        let meds = vec![
            med("Amoxycillin (500mg) + Clavulanic Acid (125mg)"),
            med("Aceclofenac (100mg) + Paracetamol (325mg)"),
            med("Paracetamol (650mg)"),
            med("Pantoprazole (40mg)"),
            med("Rabeprazole (20mg)"),
            med(""),
            med("Sulfamethoxazole (800mg) + Trimethoprim (160mg)"),
        ];
        let w = warnings(&meds, "Penicillin, sulpha drugs");
        let of = |kind: &str| w.iter().filter(|x| x.kind == kind).map(|x| x.meds.clone()).collect::<Vec<_>>();
        assert_eq!(of("allergy"), [vec![1], vec![7]]);
        assert!(w[0].text.contains("“penicillin”") && w[0].text.contains("medicine 1") && w[0].text.contains("penicillins"), "{}", w[0].text);
        assert_eq!(of("duplicate"), [vec![2, 3]]);
        assert!(w.iter().any(|x| x.text.starts_with("Paracetamol is in medicine 2 and medicine 3")));
        assert_eq!(of("group"), [vec![4, 5]]);
        assert!(w.iter().any(|x| x.kind == "group" && x.text.contains("acid reducers")));
        // The same medicine twice is one hint, not also a "group" hint.
        let twice = warnings(&[med("Pantoprazole (40mg)"), med("Domperidone (30mg) + Pantoprazole (40mg)")], "");
        assert_eq!(twice.iter().map(|x| x.kind).collect::<Vec<_>>(), ["duplicate"]);
        assert_eq!(warnings(&[med("Ibuprofen (400mg)")], "ibuprofen")[0].kind, "allergy");
        let calpol = Med { composition: "Paracetamol (650mg)".into(), brand: "Calpol".into(), ..Default::default() };
        assert_eq!(warnings(&[calpol], "Calpol").len(), 1);
        assert_eq!(warnings(&[med("Diclofenac (50mg)")], "NSAIDs").len(), 1);
        assert!(warnings(&[med("Ibuprofen (400mg)")], "Aspirin")[0].text.contains("react like aspirin"));
        assert!(warnings(&[med("Cefixime (200mg)")], "nil").is_empty());
        assert_eq!(warnings(&[med("Cefixime (200mg)")], "cephalosporins").len(), 1);
        assert_eq!(warnings(&[med("Ramipril (5mg)"), med("Telmisartan (40mg)")], "")[0].kind, "group");
        // A sulfate salt is not a sulfa medicine.
        assert!(warnings(&[med("Salbutamol Sulphate (2mg)")], "sulfa drugs").is_empty());
    }

    #[test]
    fn a_medicine_row_is_cleaned_and_printed() {
        let raw: Med = serde_json::from_value(serde_json::json!({
            "composition": "  Paracetamol   (650mg) ", "brand": "Dolo 650", "form": "Tablet", "dose": "1 tab", "timing": "1-0-1",
            "food": "After food", "n": "5", "unit": "days", "note": "", "extra": "x"
        }))
        .unwrap();
        let m = clean_med(&raw);
        assert_eq!(m.composition, "Paracetamol (650mg)");
        assert_eq!(m.n, Some(5));
        assert_eq!(med_label(&m), "Tab. PARACETAMOL 650mg (Dolo 650)");
        assert_eq!(dose_line(&m), "1 tab · 1-0-1 (morning and night) · After food · for 5 days");
        assert_eq!(duration_text(&Med { n: Some(1), unit: "months".into(), ..Default::default() }), "1 month");
        assert_eq!(dose_line(&Med { timing: "Every 6 hours".into(), unit: "continue".into(), ..Default::default() }), "Every 6 hours · Continue");
        assert_eq!(clean_med(&Med { form: "Pill".into(), unit: "years".into(), n: Some(3), ..Default::default() }).form, "");
        assert_eq!(clean_med(&Med { unit: "days".into(), n: Some(0), ..Default::default() }).n, None);
        assert_eq!(clean_med(&Med { unit: "continue".into(), n: Some(5), ..Default::default() }).n, None);
        assert_eq!(med_label(&Med { brand: "Dolo 650".into(), ..Default::default() }), "DOLO 650");
        assert_eq!(doses_per_day("1-0-1"), Some(2.0));
        assert_eq!(doses_per_day("SOS"), None);
        assert_eq!(duration_days(&Med { n: Some(2), unit: "weeks".into(), ..Default::default() }), Some(14));
    }

    #[test]
    fn issuing_needs_something_written_and_a_composition() {
        assert_eq!(issue_problems(&[], "", ""), ["Add at least one medicine, advice or test."]);
        assert!(issue_problems(&[], "Rest", "").is_empty());
        let brand_only = Med { brand: "Dolo 650".into(), ..Default::default() };
        assert!(issue_problems(&[brand_only], "", "")[0].starts_with("Medicine 1: write the composition"));
        assert!(issue_problems(&[med("Paracetamol (650mg)"), med("")], "", "").is_empty());
        assert_eq!(summary_of("Viral fever", &[med("Paracetamol (650mg)"), med("")], "CBC"), "Viral fever · 1 medicine · tests");
        assert_eq!(summary_of("", &[], ""), "No medicines");
    }

    #[test]
    fn a_template_adds_without_repeating() {
        let now = RxBody { diagnosis: String::new(), dx: vec![], meds: vec![med("Paracetamol (650mg)"), med("")], advice: "Rest".into(), tests: String::new() };
        let tpl = RxBody {
            diagnosis: "Viral fever".into(),
            dx: vec![Dx { code: "1D9Z".into(), title: "Unspecified viral infection".into() }],
            meds: vec![med("paracetamol (650mg)"), med("Cetirizine (10mg)")],
            advice: "Plenty of fluids".into(),
            tests: "CBC".into(),
        };
        let out = apply_template(&now, &tpl);
        assert_eq!(out.meds.iter().map(|m| m.composition.as_str()).collect::<Vec<_>>(), ["Paracetamol (650mg)", "Cetirizine (10mg)"]);
        assert_eq!(out.diagnosis, "Viral fever");
        assert_eq!(out.dx.len(), 1);
        assert_eq!(out.advice, "Rest\nPlenty of fluids");
        assert_eq!(out.tests, "CBC");
        assert_eq!(apply_template(&out, &tpl), out, "using the same template twice changes nothing");
    }

    #[test]
    fn icd_search_by_code_or_words_in_either_spelling() {
        let l = parse_icd_list(
            "# note\n5A11\tType 2 diabetes mellitus\n5A10\tType 1 diabetes mellitus\n3A00\tIron deficiency anaemia\n4A43.2\tSjögren syndrome\n1A00\tCholera\nBA00\tEssential hypertension\n",
        );
        let found = |q: &str| search_icd(&l, q, 12).iter().map(|e| e.code.as_str()).collect::<Vec<_>>();
        assert_eq!(found("5a11"), ["5A11"]);
        assert_eq!(found("type 2 diab"), ["5A11"]);
        assert_eq!(found("anemia"), ["3A00"]);
        assert_eq!(found("anaemia iron"), ["3A00"]);
        assert_eq!(found("sjogren"), ["4A43.2"]);
        assert_eq!(found("diab"), ["5A11", "5A10"]);
        assert!(found("   ").is_empty());
        let dx = clean_dx(&[
            Dx { code: "5A11".into(), title: "Type 2 diabetes mellitus".into() },
            Dx { code: "5A11".into(), title: "again".into() },
            Dx { code: "bad code".into(), title: "x".into() },
        ]);
        assert_eq!(dx.len(), 1);
    }

    #[test]
    fn rxnorm_names_for_indian_spellings_and_salts() {
        let index = parse_rx_ingredients("# note\n161\tacetaminophen\n6918\tmetoprolol\n6058\tisosorbide\n6057\tisosorbide dinitrate\n9853\tsodium lactate\n");
        assert_eq!(rxnorm_for("Paracetamol", &index), Some(RxNorm { rxcui: "161".into(), name: "acetaminophen".into(), us: true }));
        assert_eq!(rxnorm_for("Metoprolol Succinate", &index).unwrap().rxcui, "6918");
        assert_eq!(rxnorm_for("Isosorbide Dinitrate", &index).unwrap().rxcui, "6057");
        assert_eq!(rxnorm_for("Isosorbide Mononitrate", &index), None);
        assert_eq!(rxnorm_for("Sodium Lactate", &index).unwrap().rxcui, "9853");
        assert_eq!(rxnorm_for("Unknownium", &index), None);
        assert_eq!(rxnorm_of_composition("Paracetamol (500mg) + Metoprolol Succinate (25mg)", &index).len(), 2);
    }
}
