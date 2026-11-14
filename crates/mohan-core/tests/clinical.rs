// Validation cases for clinical content (spec §13 / acceptance #12): worked examples, boundaries,
// missing inputs and population applicability. Expected values are computed by hand from the sources.
use mohan_core::clinical::*;
use serde_json::json;
use std::collections::HashSet;

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn registry_has_unique_versions_owners_and_sources() {
    let keys: HashSet<String> = CONTENT.iter().map(|c| content_key(c.code, c.version)).collect();
    assert_eq!(keys.len(), CONTENT.len());
    for c in CONTENT {
        assert!(mohan_core::is_subdivision_code_syntax(c.owner_code), "{}", c.code);
        if c.version != "0.0.0" {
            assert!(!c.sources.is_empty(), "{} has no source", c.code);
        }
        for s in c.sources {
            assert!(source_doc(s.doc).is_some(), "{} cites unknown {}", c.code, s.doc);
        }
    }
}

// ---------------- triage ----------------
fn stable() -> TriageVitals {
    TriageVitals { spo2: Some(98.0), sbp: Some(124.0), hr: Some(88.0), rr: Some(18.0), gcs: Some(15.0) }
}
fn tri(presentation: &str, age: Option<f64>, vitals: TriageVitals, flags: &[&str], obs: Option<bool>) -> TriageSuggestion {
    suggest_triage(&TriageInput {
        presentation: presentation.into(),
        age_years: age,
        vitals,
        red_flags: flags.iter().map(|s| s.to_string()).collect(),
        needs_observation: obs,
    })
}
fn cat(s: &TriageSuggestion) -> Option<&str> {
    s.suggested.as_deref()
}

#[test]
fn triage_flags_each_vital_red_criterion_at_its_boundary() {
    let t = |f: fn(&mut TriageVitals)| {
        let mut v = stable();
        f(&mut v);
        tri("trauma", None, v, &[], Some(false))
    };
    assert_eq!(cat(&t(|v| v.spo2 = Some(89.0))), Some("RED"));
    assert_eq!(cat(&t(|v| v.spo2 = Some(90.0))), Some("GREEN"));
    assert_eq!(cat(&t(|v| v.hr = Some(101.0))), Some("RED"));
    assert_eq!(cat(&t(|v| v.hr = Some(100.0))), Some("GREEN"));
    assert_eq!(cat(&t(|v| v.rr = Some(25.0))), Some("RED"));
    assert_eq!(cat(&t(|v| v.gcs = Some(12.0))), Some("RED"));
    assert_eq!(cat(&t(|v| v.sbp = Some(89.0))), Some("RED"));
}

#[test]
fn triage_geriatric_threshold_only_above_65() {
    let v = TriageVitals { sbp: Some(105.0), ..stable() };
    assert_eq!(cat(&tri("trauma", Some(70.0), v.clone(), &[], Some(false))), Some("RED"));
    assert_eq!(cat(&tri("trauma", Some(60.0), v, &[], Some(false))), Some("GREEN"));
}

#[test]
fn triage_never_treats_missing_vitals_as_normal() {
    let r = tri("trauma", None, TriageVitals { spo2: None, ..stable() }, &[], Some(false));
    assert_eq!(r.suggested, None);
    assert_eq!(r.status, "incomplete");
    assert_eq!(r.missing, vec!["SpO₂"]);
    // ...but a present red criterion still makes it RED
    let r = tri("trauma", None, TriageVitals { sbp: Some(70.0), ..Default::default() }, &[], None);
    assert_eq!(cat(&r), Some("RED"));
}

#[test]
fn triage_trauma_flags_only_for_trauma_and_no_auto_yellow_green_for_medical() {
    assert_eq!(cat(&tri("trauma", None, stable(), &["pelvic_fracture"], Some(false))), Some("RED"));
    assert_eq!(cat(&tri("medical", None, stable(), &["pelvic_fracture"], Some(false))), None);
    assert_eq!(cat(&tri("medical", None, stable(), &["compromised_airway"], Some(false))), Some("RED"));
    assert_eq!(tri("medical", None, stable(), &[], Some(false)).status, "clinical_assessment_required");
}

#[test]
fn triage_needs_explicit_observation_decision() {
    assert_eq!(tri("trauma", None, stable(), &[], None).status, "incomplete");
    assert_eq!(cat(&tri("trauma", None, stable(), &[], Some(true))), Some("YELLOW"));
}

// ---------------- GCS, shock, oxygen ----------------
#[test]
fn gcs_totals_and_severity_nt_suppresses_total() {
    use GcsComponent::*;
    let g = |e, v, m| gcs(&GcsInput { e, v, m, child_under4: false });
    let r = g(Score(2), Score(2), Score(4)).unwrap();
    assert_eq!((r.total, r.severity.as_deref()), (Some(8), Some("severe")));
    let r = g(Score(3), Score(4), Score(5)).unwrap();
    assert_eq!((r.total, r.severity.as_deref()), (Some(12), Some("moderate")));
    let r = g(Score(4), Score(4), Score(5)).unwrap();
    assert_eq!((r.total, r.severity.as_deref()), (Some(13), Some("mild")));
    let r = g(Score(3), Nt, Score(5)).unwrap();
    assert_eq!((r.total, r.severity), (None, None));
    assert!(g(Score(5), Score(5), Score(6)).is_err());
}

#[test]
fn shock_reports_highest_class_and_mtp_from_class_iii() {
    let r = shock_class(&ShockInput { base_deficit: Some(-8.0), hr: Some(110.0), ..Default::default() });
    assert_eq!((r.shock_class, r.mtp_indicated), (Some(3), true));
    let r = shock_class(&ShockInput { estimated_loss_pct: Some(10.0), hr: Some(95.0), ..Default::default() });
    assert_eq!((r.shock_class, r.mtp_indicated), (Some(1), false));
    assert_eq!(shock_class(&ShockInput { hr: Some(145.0), ..Default::default() }).shock_class, Some(4));
    assert_eq!(shock_class(&ShockInput::default()).shock_class, None);
}

#[test]
fn oxygen_flow_and_device_by_rr_band() {
    assert!(!initial_oxygen(Some(18.0), Some(97.0)).required);
    let r = initial_oxygen(Some(25.0), Some(97.0));
    assert!(r.required);
    assert_eq!(r.device.as_deref(), Some("Nasal prongs"));
    let r = initial_oxygen(Some(35.0), Some(90.0));
    assert_eq!((r.device.as_deref(), r.flow.as_deref()), (Some("Face mask"), Some("6–10 L/min")));
    assert_eq!(initial_oxygen(Some(44.0), Some(85.0)).device.as_deref(), Some("Non-rebreathing mask"));
}

// ---------------- TBSA ----------------
fn entry(id: &str, fraction: f64, depth: &str) -> RegionEntry {
    RegionEntry { region_id: id.into(), fraction, depth: depth.into() }
}

#[test]
fn tbsa_tables_total_100() {
    assert!(approx(rule_of_nines().iter().map(|r| r.pct).sum(), 100.0));
    for band in LB_AGE_BANDS {
        assert!(approx(lund_browder_regions(band).iter().map(|r| r.pct).sum(), 100.0), "{band}");
    }
}

#[test]
fn tbsa_rejects_double_counting_and_excludes_erythema() {
    let r = compute_tbsa(&TbsaInput {
        method: "rule_of_nines".into(),
        age_band: None,
        regions: vec![entry("trunk_ant", 1.0, "deep_partial"), entry("trunk_ant", 1.0, "deep_partial"), entry("r_arm_ant", 1.0, "superficial")],
        palms: None,
    });
    assert!(r.errors[0].contains("more than once"));
    assert_eq!(r.tbsa, 18.0);
    assert_eq!(r.by_depth.superficial, 4.5);
}

#[test]
fn tbsa_uses_age_specific_lund_browder() {
    let lb = |band: Option<&str>| {
        compute_tbsa(&TbsaInput {
            method: "lund_browder".into(),
            age_band: band.map(String::from),
            regions: vec![entry("head_ant", 1.0, "superficial_partial"), entry("r_thigh_ant", 1.0, "superficial_partial")],
            palms: None,
        })
    };
    assert_eq!(lb(Some("<1")).tbsa, 12.25);
    assert_eq!(lb(Some("adult")).tbsa, 8.25);
    let none = compute_tbsa(&TbsaInput { method: "lund_browder".into(), age_band: None, regions: vec![], palms: None });
    assert!(none.errors[0].contains("Age band"));
}

#[test]
fn tbsa_derives_special_areas_and_adds_palms() {
    let r = compute_tbsa(&TbsaInput {
        method: "lund_browder".into(),
        age_band: Some("adult".into()),
        regions: vec![entry("r_hand_ant", 1.0, "deep_partial")],
        palms: Some(Palms { count: 3.0, depth: "superficial_partial".into() }),
    });
    assert_eq!(r.tbsa, 4.25);
    assert_eq!(r.special_areas, vec!["hands"]);
}

fn tbsa(sp: f64, dp: f64, ft: f64) -> TbsaResult {
    TbsaResult {
        tbsa: sp + dp + ft,
        by_depth: ByDepth { superficial: 0.0, superficial_partial: sp, deep_partial: dp, full_thickness: ft },
        special_areas: vec![],
        errors: vec![],
    }
}

fn level(age: Option<f64>, t: TbsaResult, flags: &[&str], dressing: bool) -> String {
    burn_care_level(&CareLevelInput { age_years: age, tbsa: t, flags: flags.iter().map(|s| s.to_string()).collect(), regular_dressing_available: dressing })
        .level
}

#[test]
fn care_level_age_specific_thresholds() {
    assert_eq!(level(Some(30.0), tbsa(9.0, 0.0, 0.0), &[], true), "primary");
    assert_eq!(level(Some(30.0), tbsa(11.0, 0.0, 0.0), &[], true), "secondary");
    assert_eq!(level(Some(8.0), tbsa(6.0, 0.0, 0.0), &[], true), "secondary");
    assert_eq!(level(Some(30.0), tbsa(9.0, 0.0, 0.0), &[], false), "secondary");
    assert_eq!(level(None, tbsa(2.0, 0.0, 0.0), &[], true), "secondary");
}

#[test]
fn care_level_escalates_to_tertiary() {
    assert_eq!(level(Some(30.0), tbsa(0.0, 41.0, 0.0), &[], true), "tertiary");
    assert_eq!(level(Some(30.0), tbsa(0.0, 0.0, 11.0), &[], true), "tertiary");
    assert_eq!(level(Some(30.0), tbsa(5.0, 0.0, 0.0), &["inhalation"], true), "tertiary");
    assert_eq!(level(Some(30.0), tbsa(5.0, 0.0, 0.0), &["unconscious"], true), "tertiary_immediate");
}

// ---------------- fluids ----------------
fn at(h: f64) -> String {
    let base = chrono::DateTime::parse_from_rfc3339("2026-11-06T10:00:00Z").unwrap();
    (base + chrono::Duration::milliseconds((h * 3_600_000.0) as i64)).to_rfc3339()
}

struct F {
    protocol: &'static str,
    population: &'static str,
    weight: f64,
    t: TbsaResult,
    injury: Option<f64>,
    calc: f64,
    prior: f64,
    electrical: bool,
    maint: Option<&'static str>,
}

fn fluids(f: F) -> FluidResult {
    burn_fluids(&FluidInput {
        protocol: f.protocol.into(),
        population: f.population.into(),
        weight_kg: f.weight,
        tbsa: f.t,
        injury_at: f.injury.map(at),
        calculated_at: at(f.calc),
        prior_resuscitation_ml: f.prior,
        electrical: f.electrical,
        adult_maintenance: f.maint.map(String::from),
    })
}

fn base(protocol: &'static str, population: &'static str, weight: f64, t: TbsaResult) -> F {
    F { protocol, population, weight, t, injury: Some(0.0), calc: 1.0, prior: 0.0, electrical: false, maint: None }
}

#[test]
fn stg_modified_brooke_worked_example() {
    // 70 kg, 40% TBSA, 2 h after burn, 500 mL already given
    let r = fluids(F { calc: 2.0, prior: 500.0, maint: Some("dns_2500_per_day"), ..base(MODIFIED_BROOKE, "adult", 70.0, tbsa(20.0, 20.0, 0.0)) });
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(r.rl24, 5600.0); // 2 × 70 × 40
    assert_eq!(r.first_half, 2800.0);
    assert_eq!(r.rate_first_window, Some(383.0)); // (2800 − 500) / 6 h
    assert_eq!(r.rate_second_window, Some(175.0)); // 2800 / 16 h
    assert_eq!(r.maintenance24, Some(2500.0));
    assert_eq!(r.second24.rl, Some(2800.0));
    assert_eq!(r.urine_target_ml_per_hour, [35.0, 70.0]);
}

#[test]
fn modified_brooke_requires_explicit_maintenance_choice() {
    let r = fluids(base(MODIFIED_BROOKE, "adult", 70.0, tbsa(40.0, 0.0, 0.0)));
    assert!(r.errors.join(",").contains("maintenance option"));
}

#[test]
fn modified_parkland_uses_3_ml() {
    let r = fluids(F { calc: 0.0, ..base(MODIFIED_PARKLAND, "adult", 60.0, tbsa(30.0, 0.0, 0.0)) });
    assert_eq!(r.rl24, 5400.0);
}

#[test]
fn paediatric_stg_with_holliday_segar() {
    assert_eq!(holliday_segar_ml_per_hour(25.0), 65.0);
    assert_eq!(holliday_segar_ml_per_hour(8.0), 32.0);
    let r = fluids(base(STG_PAEDIATRIC, "paediatric", 25.0, tbsa(20.0, 0.0, 0.0)));
    assert_eq!(r.rl24, 1000.0);
    assert_eq!(r.maintenance24, Some(1560.0));
    assert!(r.indicated);
    assert_eq!(r.urine_target_ml_per_hour, [25.0, 25.0]);
    assert!(!fluids(base(STG_PAEDIATRIC, "paediatric", 25.0, tbsa(9.5, 0.0, 0.0))).indicated);
}

#[test]
fn rejects_population_mismatch_and_implausible_weight() {
    let r = fluids(base(STG_PAEDIATRIC, "adult", 70.0, tbsa(30.0, 0.0, 0.0)));
    assert!(r.errors.join(",").contains("not applicable"));
    let r = fluids(base(MODIFIED_PARKLAND, "adult", 0.0, tbsa(30.0, 0.0, 0.0)));
    assert!(r.errors.join(",").contains("Weight"));
}

#[test]
fn nepal_stp_counts_deep_and_full_only_and_needs_over_20() {
    let r = fluids(base(NP_STP_ATLS10, "adult", 70.0, tbsa(30.0, 10.0, 5.0)));
    assert_eq!(r.tbsa_used, 15.0);
    assert!(!r.indicated);
    let r = fluids(F { electrical: true, ..base(NP_STP_ATLS10, "adult", 70.0, tbsa(0.0, 10.0, 5.0)) });
    assert_eq!(r.rl24, 4200.0);
}

#[test]
fn does_not_invent_burn_time_and_handles_delay() {
    let none = fluids(F { injury: None, calc: 3.0, ..base(MODIFIED_PARKLAND, "adult", 70.0, tbsa(40.0, 0.0, 0.0)) });
    assert_eq!(none.rate_first_window, None);
    assert!(none.warnings.join(",").contains("Time of burn not recorded"));
    let late = fluids(F { calc: 10.0, prior: 2000.0, ..base(MODIFIED_PARKLAND, "adult", 70.0, tbsa(40.0, 0.0, 0.0)) });
    // 8400 total; first half 4200, 2000 given → 2200 behind; (4200 + 2200) / 14 h = 457
    assert_eq!(late.rate_first_window, None);
    assert_eq!(late.rate_second_window, Some(457.0));
    assert!(late.warnings.join(",").contains("first-8-h window has passed"));
}

#[test]
fn sepsis_needs_three_and_ignores_platelets_before_day_3() {
    let sel: Vec<String> = ["temp", "hr", "platelets"].iter().map(|s| s.to_string()).collect();
    let r = burn_sepsis_screen(&sel, Some(1.0));
    assert_eq!((r.count, r.suspected), (2, false));
    let r = burn_sepsis_screen(&sel, Some(4.0));
    assert_eq!((r.count, r.suspected), (3, true));
}

// ---------------- ACLS ----------------
const M: i64 = 60_000;
fn find<'a>(s: &'a ArrestState, id: &str) -> Option<&'a Prompt> {
    s.prompts.iter().find(|p| p.id == id)
}

#[test]
fn acls_first_rhythm_and_two_minute_countdown() {
    let s = arrest_state(&[TimelineEvent::new("cpr_start", 0)], 30_000, "adult");
    assert_eq!(s.prompts[0].id, "first_rhythm");
    assert!(find(&s, "rhythm_check").unwrap().text.contains("1:30"));
    let s = arrest_state(&[TimelineEvent::new("cpr_start", 0)], 2 * M + 5000, "adult");
    assert_eq!(find(&s, "rhythm_check").unwrap().level, PromptLevel::Due);
}

#[test]
fn acls_non_shockable_epi_asap_then_window() {
    let ev = vec![TimelineEvent::new("cpr_start", 0), TimelineEvent::with("rhythm_check", 10_000, json!({"rhythm": "asystole"}))];
    assert_eq!(find(&arrest_state(&ev, 20_000, "adult"), "epi").unwrap().level, PromptLevel::Due);
    let mut with_epi = ev.clone();
    with_epi.push(TimelineEvent::with("drug", 60_000, json!({"drug": "epinephrine"})));
    assert_eq!(find(&arrest_state(&with_epi, 60_000 + 2 * M, "adult"), "epi").unwrap().level, PromptLevel::Upcoming);
    assert_eq!(find(&arrest_state(&with_epi, 60_000 + 4 * M, "adult"), "epi").unwrap().level, PromptLevel::Due);
    assert_eq!(find(&arrest_state(&with_epi, 60_000 + 6 * M, "adult"), "epi").unwrap().level, PromptLevel::Overdue);
    assert!(find(&arrest_state(&ev, 20_000, "adult"), "shock").is_none());
}

#[test]
fn acls_shockable_sequence() {
    let mut ev = vec![TimelineEvent::new("cpr_start", 0), TimelineEvent::with("rhythm_check", 5000, json!({"rhythm": "vf"}))];
    assert_eq!(arrest_state(&ev, 6000, "adult").prompts[0].id, "shock");
    ev.push(TimelineEvent::new("shock", 10_000));
    assert!(find(&arrest_state(&ev, 11_000, "adult"), "shock").is_none());
    assert!(find(&arrest_state(&ev, 11_000, "adult"), "epi").is_none());
    ev.push(TimelineEvent::with("rhythm_check", 2 * M + 10_000, json!({"rhythm": "vf"})));
    ev.push(TimelineEvent::new("shock", 2 * M + 15_000));
    assert_eq!(find(&arrest_state(&ev, 2 * M + 20_000, "adult"), "epi").unwrap().level, PromptLevel::Due);
    ev.push(TimelineEvent::with("rhythm_check", 4 * M + 15_000, json!({"rhythm": "vf"})));
    ev.push(TimelineEvent::new("shock", 4 * M + 20_000));
    assert!(find(&arrest_state(&ev, 4 * M + 25_000, "adult"), "antiarrhythmic").unwrap().text.contains("300 mg"));
    ev.push(TimelineEvent::with("drug", 4 * M + 40_000, json!({"drug": "amiodarone"})));
    ev.push(TimelineEvent::with("rhythm_check", 6 * M + 20_000, json!({"rhythm": "pvt"})));
    ev.push(TimelineEvent::new("shock", 6 * M + 25_000));
    assert!(find(&arrest_state(&ev, 6 * M + 30_000, "adult"), "antiarrhythmic").unwrap().text.contains("150 mg"));
}

#[test]
fn acls_rosc_and_paediatric() {
    let ev = vec![
        TimelineEvent::new("cpr_start", 0),
        TimelineEvent::with("rhythm_check", 1000, json!({"rhythm": "asystole"})),
        TimelineEvent::new("rosc", 5 * M),
    ];
    let ids: Vec<_> = arrest_state(&ev, 6 * M, "adult").prompts.into_iter().map(|p| p.id).collect();
    assert_eq!(ids, vec!["post_rosc"]);
    let p = arrest_state(&ev[..2], 10_000, "paediatric");
    assert!(find(&p, "paeds_unconfigured").is_some());
    assert!(find(&p, "epi").is_none());
}

#[test]
fn checklists_are_complete() {
    assert_eq!(CHECKLISTS.len(), 4);
    assert_eq!(CHECKLISTS.iter().map(|c| c.sections.iter().map(|s| s.items.len()).sum::<usize>()).sum::<usize>(), 47);
    assert!(checklist_item_ids("checklist.burn-primary").contains(&"p_tt"));
    assert_eq!(INJURY_PATHWAYS.len(), 6);
}
