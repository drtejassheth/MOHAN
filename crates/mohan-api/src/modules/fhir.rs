//! Adm3b — FHIR R4 export of a patient's record (features modelled on the OpenMRS FHIR2 module). ABDM health
//! records are exchanged as FHIR bundles; this builds a `collection` bundle with the Patient, Encounters,
//! Conditions, AllergyIntolerances, Observations (vital signs, lab results), DiagnosticReports (imaging),
//! MedicationRequests and Immunizations. Read-only; every export is audited.
use crate::app::{AppState, Cx, St, ok};
use crate::db::RowExt;
use crate::error::ApiResult;
use crate::p;
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::authz::{require_permission, res_id};
use axum::extract::Path;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router, extract::State};
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/fhir/Patient/{id}", get(patient)).route("/v1/fhir/Patient/{id}/everything", get(everything))
}

const ABHA_SYSTEM: &str = "https://healthid.abdm.gov.in";

fn date_only(v: &Value, k: &str) -> Value {
    v.os(k).map(|s| json!(s.chars().take(10).collect::<String>())).unwrap_or(Value::Null)
}

async fn patient_resource(st: &AppState, ctx: &crate::platform::context::Ctx, id: &str) -> ApiResult<Value> {
    crate::modules::chart::patient_row(&st.db, ctx, id).await?;
    let p = st
        .db
        .one(
            r#"SELECT id, uhid, given_name, family_name, alias, sex_admin, birth_date, age_estimate_years::float AS age, phone, address_line, city_village,
                      district, state, pin_code, abha_number, kin_name, kin_relation, kin_phone, is_provisional FROM patient WHERE id = $1"#,
            &p![id],
        )
        .await?;
    let mut ids = vec![json!({ "use": "official", "system": format!("urn:mohan:{}:uhid", ctx.facility_code), "value": p.s("uhid") })];
    if let Some(a) = p.os("abha_number") {
        ids.push(json!({ "system": ABHA_SYSTEM, "value": format!("{}-{}-{}-{}", &a[0..2], &a[2..6], &a[6..10], &a[10..14]) }));
    }
    let name = match p.os("given_name") {
        Some(g) => json!([{ "use": "official", "given": [g], "family": p.os("family_name") }]),
        None => json!([{ "use": "temp", "text": p.s("alias") }]),
    };
    let gender = match p.s("sex_admin").as_str() {
        "male" => "male",
        "female" => "female",
        "other" => "other",
        _ => "unknown",
    };
    let mut r = json!({
        "resourceType": "Patient", "id": p.s("id"), "identifier": ids, "active": true, "name": name, "gender": gender,
        "meta": { "tag": if p.b("is_provisional") { json!([{ "code": "provisional", "display": "Identity not yet confirmed" }]) } else { json!([]) } },
    });
    if let Some(b) = p.os("birth_date") {
        r["birthDate"] = json!(b);
    } else if let Some(a) = p.f("age") {
        r["extension"] = json!([{ "url": "urn:mohan:estimated-age-years", "valueDecimal": a }]);
    }
    if let Some(ph) = p.os("phone") {
        r["telecom"] = json!([{ "system": "phone", "value": ph }]);
    }
    let line: Vec<String> = p.os("address_line").into_iter().collect();
    if !line.is_empty() || p.os("city_village").is_some() || p.os("state").is_some() {
        r["address"] = json!([{ "line": line, "city": p.os("city_village"), "district": p.os("district"), "state": p.os("state"), "postalCode": p.os("pin_code"), "country": "IN" }]);
    }
    if let Some(k) = p.os("kin_name") {
        r["contact"] = json!([{ "relationship": [{ "text": p.os("kin_relation") }], "name": { "text": k }, "telecom": p.os("kin_phone").map(|t| json!([{ "system": "phone", "value": t }])) }]);
    }
    Ok(r)
}

async fn patient(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3b:fhir.export", res_id("patient", &id)).await?;
    let r = patient_resource(&st, &ctx, &id).await?;
    audit_standalone(&st.db, &Audit::new("fhir.patient", "success").by(&ctx).resource("patient", &id)).await?;
    Ok(ok(r))
}

const VITAL_LOINC: &[(&str, &str, &str, &str)] = &[
    ("pulse", "8867-4", "Heart rate", "/min"),
    ("resp_rate", "9279-1", "Respiratory rate", "/min"),
    ("temp_c", "8310-5", "Body temperature", "Cel"),
    ("spo2", "59408-5", "Oxygen saturation", "%"),
    ("weight_kg", "29463-7", "Body weight", "kg"),
    ("height_cm", "8302-2", "Body height", "cm"),
];

async fn everything(State(st): St, Extension(ctx): Cx, Path(id): Path<String>) -> ApiResult<Response> {
    require_permission(&st.db, &ctx, "Adm3b:fhir.export", res_id("patient", &id)).await?;
    let pr = patient_resource(&st, &ctx, &id).await?;
    let subject = json!({ "reference": format!("Patient/{id}") });
    let mut entries = vec![pr];
    let db = &st.db;
    for v in db.rows("SELECT id, unit_code, reason, arrived_at, closed_at, status FROM patient_visit WHERE patient_id = $1 AND facility_id = $2", &p![&id, &ctx.facility_id]).await? {
        let class = if v.s("unit_code").starts_with("Med1") { ("EMER", "emergency") } else if v.s("unit_code").starts_with("Med3") { ("IMP", "inpatient encounter") } else { ("AMB", "ambulatory") };
        entries.push(json!({
            "resourceType": "Encounter", "id": v.s("id"), "status": if v.s("status") == "active" { "in-progress" } else { "finished" },
            "class": { "system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": class.0, "display": class.1 },
            "subject": subject, "reasonCode": [{ "text": v.s("reason") }],
            "serviceType": { "text": mohan_core::subdivision_name(&v.s("unit_code")) },
            "period": { "start": v.os("arrived_at"), "end": v.os("closed_at") },
        }));
    }
    for c in db.rows("SELECT id, name, icd_code, onset_date, status, recorded_at FROM condition WHERE patient_id = $1", &p![&id]).await? {
        let mut coding = vec![];
        if let Some(icd) = c.os("icd_code") {
            coding.push(json!({ "system": "http://hl7.org/fhir/sid/icd-10", "code": icd }));
        }
        entries.push(json!({
            "resourceType": "Condition", "id": c.s("id"), "subject": subject, "code": { "coding": coding, "text": c.s("name") },
            "clinicalStatus": { "coding": [{ "system": "http://terminology.hl7.org/CodeSystem/condition-clinical", "code": if c.s("status") == "active" { "active" } else { "resolved" } }] },
            "onsetDateTime": c.os("onset_date"), "recordedDate": c.os("recorded_at"),
        }));
    }
    for a in db.rows("SELECT id, allergen, kind, reaction, severity, status FROM allergy WHERE patient_id = $1", &p![&id]).await? {
        let cat = match a.s("kind").as_str() {
            "drug" => "medication",
            "food" => "food",
            "environment" => "environment",
            _ => "biologic",
        };
        entries.push(json!({
            "resourceType": "AllergyIntolerance", "id": a.s("id"), "patient": subject, "code": { "text": a.s("allergen") }, "category": [cat],
            "clinicalStatus": { "coding": [{ "system": "http://terminology.hl7.org/CodeSystem/allergyintolerance-clinical", "code": a.s("status") }] },
            "criticality": if a.s("severity") == "severe" { "high" } else { "low" },
            "reaction": a.os("reaction").map(|r| json!([{ "description": r, "severity": a.s("severity") }])),
        }));
    }
    for v in db
        .rows(
            "SELECT id, taken_at, bp_systolic, bp_diastolic, pulse, resp_rate, temp_c::float AS temp_c, spo2, weight_kg::float AS weight_kg, height_cm::float AS height_cm
               FROM vital_sign WHERE patient_id = $1 AND entered_in_error_at IS NULL ORDER BY taken_at",
            &p![&id],
        )
        .await?
    {
        let vs = json!([{ "coding": [{ "system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "vital-signs" }] }]);
        for (k, loinc, label, unit) in VITAL_LOINC {
            if let Some(x) = v[*k].as_f64() {
                entries.push(json!({
                    "resourceType": "Observation", "id": format!("{}-{k}", v.s("id")), "status": "final", "category": vs, "subject": subject,
                    "code": { "coding": [{ "system": "http://loinc.org", "code": loinc, "display": label }] }, "effectiveDateTime": v.os("taken_at"),
                    "valueQuantity": { "value": x, "unit": unit, "system": "http://unitsofmeasure.org", "code": unit },
                }));
            }
        }
        if let (Some(s), Some(d)) = (v["bp_systolic"].as_f64(), v["bp_diastolic"].as_f64()) {
            entries.push(json!({
                "resourceType": "Observation", "id": format!("{}-bp", v.s("id")), "status": "final", "category": vs, "subject": subject,
                "code": { "coding": [{ "system": "http://loinc.org", "code": "85354-9", "display": "Blood pressure panel" }] }, "effectiveDateTime": v.os("taken_at"),
                "component": [
                    { "code": { "coding": [{ "system": "http://loinc.org", "code": "8480-6", "display": "Systolic" }] }, "valueQuantity": { "value": s, "unit": "mm[Hg]" } },
                    { "code": { "coding": [{ "system": "http://loinc.org", "code": "8462-4", "display": "Diastolic" }] }, "valueQuantity": { "value": d, "unit": "mm[Hg]" } },
                ],
            }));
        }
    }
    for r in db
        .rows(
            "SELECT r.id, r.component_name, r.value_num::float AS value_num, r.value_text, r.unit, r.flag, r.ref_range, r.entered_at, o.name AS test
               FROM lab_result r JOIN clinical_order o ON o.id = r.order_id WHERE o.patient_id = $1 ORDER BY r.entered_at",
            &p![&id],
        )
        .await?
    {
        let interp = match r.s("flag").as_str() {
            "low" => "L",
            "high" => "H",
            "critical_low" => "LL",
            "critical_high" => "HH",
            "abnormal" => "A",
            _ => "N",
        };
        let mut o = json!({
            "resourceType": "Observation", "id": r.s("id"), "status": "final", "subject": subject, "effectiveDateTime": r.os("entered_at"),
            "category": [{ "coding": [{ "system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "laboratory" }] }],
            "code": { "text": format!("{} — {}", r.s("test"), r.s("component_name")) },
            "interpretation": [{ "coding": [{ "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation", "code": interp }] }],
        });
        match r["value_num"].as_f64() {
            Some(x) => o["valueQuantity"] = json!({ "value": x, "unit": r.os("unit") }),
            None => o["valueString"] = json!(r.os("value_text")),
        }
        if let Some(rr) = r.os("ref_range") {
            o["referenceRange"] = json!([{ "text": rr }]);
        }
        entries.push(o);
    }
    for i in db
        .rows(
            "SELECT o.id, o.name, i.findings, i.impression, i.image_url, i.reported_at FROM imaging_report i JOIN clinical_order o ON o.id = i.order_id WHERE o.patient_id = $1",
            &p![&id],
        )
        .await?
    {
        entries.push(json!({
            "resourceType": "DiagnosticReport", "id": i.s("id"), "status": "final", "subject": subject, "code": { "text": i.s("name") },
            "category": [{ "coding": [{ "system": "http://terminology.hl7.org/CodeSystem/v2-0074", "code": "RAD" }] }],
            "issued": i.os("reported_at"), "conclusion": i.s("impression"),
            "presentedForm": [{ "contentType": "text/plain", "title": "Findings", "data": base64_text(&i.s("findings")) }],
            "imagingStudy": i.os("image_url").map(|u| json!([{ "display": u }])),
        }));
    }
    for m in db
        .rows(
            "SELECT id, name, status, dose::float AS dose, dose_unit, route, frequency, duration_days, quantity::float AS quantity, instructions, ordered_at
               FROM clinical_order WHERE patient_id = $1 AND kind = 'drug'",
            &p![&id],
        )
        .await?
    {
        let status = match m.s("status").as_str() {
            "ordered" | "in_progress" => "active",
            "completed" => "completed",
            _ => "cancelled",
        };
        entries.push(json!({
            "resourceType": "MedicationRequest", "id": m.s("id"), "status": status, "intent": "order", "subject": subject,
            "medicationCodeableConcept": { "text": m.s("name") }, "authoredOn": m.os("ordered_at"),
            "dosageInstruction": [{ "text": format!("{} {} {} {} for {} days{}", m["dose"], m.s("dose_unit"), m.s("route"), m.s("frequency"),
                m.oi("duration_days").map(|d| d.to_string()).unwrap_or_else(|| "?".into()), m.os("instructions").map(|i| format!(" — {i}")).unwrap_or_default()) }],
            "dispenseRequest": { "quantity": { "value": m["quantity"] } },
        }));
    }
    for i in db.rows("SELECT id, vaccine, dose_no, given_on, batch_no FROM immunization WHERE patient_id = $1", &p![&id]).await? {
        entries.push(json!({
            "resourceType": "Immunization", "id": i.s("id"), "status": "completed", "patient": subject, "vaccineCode": { "text": i.s("vaccine") },
            "occurrenceDateTime": date_only(&i, "given_on"), "lotNumber": i.os("batch_no"),
            "protocolApplied": i.oi("dose_no").map(|d| json!([{ "doseNumberPositiveInt": d }])),
        }));
    }
    let count = entries.len();
    let bundle = json!({
        "resourceType": "Bundle", "type": "collection", "timestamp": crate::modules::ed_common::now_iso(),
        "meta": { "source": format!("urn:mohan:{}", ctx.facility_code) },
        "entry": entries.into_iter().map(|r| json!({ "fullUrl": format!("urn:mohan:{}/{}", r["resourceType"].as_str().unwrap_or(""), r["id"].as_str().unwrap_or("")), "resource": r })).collect::<Vec<_>>(),
    });
    audit_standalone(&st.db, &Audit::new("fhir.export", "success").by(&ctx).resource("patient", &id).details(json!({ "resources": count }))).await?;
    Ok(ok(bundle))
}

fn base64_text(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}
