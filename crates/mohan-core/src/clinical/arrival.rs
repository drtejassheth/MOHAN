//! Med1a one-step arrival — rules shared by the arrival form (live preview) and the server (authoritative).
//! Nothing here decides care: it only pre-selects what the registering clinician then confirms on screen.

/// Suggest marking an arrival as a medico-legal case, from the fixed trigger list (`MLC_TRIGGERS`).
/// Returns the trigger that matched. A suggestion only — the registering user can clear it.
pub fn mlc_suggestion(presentation: &str, complaint: &str, known: bool) -> Option<&'static str> {
    let text = complaint.to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let word = |w: &str| words.iter().any(|x| *x == w);
    let has = |p: &str| text.contains(p);
    if has("sexual assault") || word("rape") {
        return Some("Sexual assault");
    }
    if has("brought dead") || has("found dead") {
        return Some("Unknown / brought dead");
    }
    if word("gunshot") || word("firearm") || word("bullet") || has("explos") || word("blast") {
        return Some("Firearm / explosive");
    }
    if word("assault") || word("assaulted") || word("stab") || word("stabbed") || word("stabbing") || word("beaten") || has("violence") {
        return Some("Assault / violence");
    }
    if word("rta") || has("road traffic") || has("road accident") || has("hit by") || word("collision") || has("two-wheeler") || has("two wheeler") || has("vehicle")
        || ["scooter", "motorcycle", "motorbike", "bike", "car", "bus", "truck", "auto", "rickshaw"].iter().any(|w| word(w))
    {
        return Some("Road traffic injury");
    }
    if has("fall from height") || has("fell from") || has("fall from") {
        return Some("Fall from height");
    }
    if has("poison") || word("overdose") || has("organophosph") {
        return Some("Poisoning");
    }
    if word("industrial") || word("factory") || word("workplace") || word("occupational") || has("machine injury") {
        return Some("Industrial / occupational injury");
    }
    if presentation == "burn" {
        return Some("Burns (any)");
    }
    if !known {
        return Some("Unknown / brought dead");
    }
    None
}

/// Resuscitation population used when a code is started straight from arrival (same cut-off as the code panel).
pub fn arrival_code_population(age_years: Option<f64>) -> &'static str {
    if age_years.is_some_and(|a| a < 12.0) { "paediatric" } else { "adult" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_from_the_fixed_trigger_list_only() {
        assert_eq!(mlc_suggestion("trauma", "RTA — two-wheeler vs truck", true), Some("Road traffic injury"));
        assert_eq!(mlc_suggestion("trauma", "Stab wound left flank", true), Some("Assault / violence"));
        assert_eq!(mlc_suggestion("medical", "Suspected organophosphate poisoning", true), Some("Poisoning"));
        assert_eq!(mlc_suggestion("burn", "Kitchen flame burn", true), Some("Burns (any)"));
        assert_eq!(mlc_suggestion("trauma", "Fell from roof, back pain", true), Some("Fall from height"));
        assert_eq!(mlc_suggestion("trauma", "Fall from scooter, wrist pain", true), Some("Road traffic injury"));
        assert_eq!(mlc_suggestion("medical", "Chest pain", false), Some("Unknown / brought dead"));
    }

    #[test]
    fn ordinary_complaints_and_look_alike_words_are_not_flagged() {
        assert_eq!(mlc_suggestion("medical", "Chest pain radiating to left arm", true), None);
        // "rta" inside another word must not match.
        assert_eq!(mlc_suggestion("medical", "Aortic dissection suspected, mortality risk", true), None);
        assert_eq!(mlc_suggestion("trauma", "Twisted ankle while walking", true), None);
    }

    #[test]
    fn code_population_follows_age() {
        assert_eq!(arrival_code_population(Some(6.0)), "paediatric");
        assert_eq!(arrival_code_population(Some(40.0)), "adult");
        assert_eq!(arrival_code_population(None), "adult");
    }
}
