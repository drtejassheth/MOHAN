//! Med2a — records patients share from the RADHA app (.radha file + share code).
//! Import, review, correct, add notes, and send an updated file back to the patient.
use crate::api::{self, J, fmt_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, Info, use_act};
use dioxus::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SECTIONS: &[(&str, &str)] = &[
    ("history", "Diabetes & medical history"),
    ("lifestyle", "Smoking, alcohol & tobacco"),
    ("complications", "Diabetes complications"),
    ("admissions", "Hospital admissions & immunisation"),
    ("general", "Examination: vitals & general"),
    ("foot", "Examination: feet"),
    ("systemic", "Examination: skin & systems"),
];

fn sex_label(s: &str) -> &'static str {
    match s {
        "M" => "Male",
        "F" => "Female",
        _ => "",
    }
}

fn shown(v: &Value) -> String {
    match v {
        Value::Null => "—".into(),
        Value::String(s) if s.is_empty() => "—".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "Yes".into() } else { "No".into() },
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// List of imported records, with the import step.
#[component]
pub fn RadhaRecords(can_import: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let mut records = use_signal(Vec::<Value>::new);
    let mut picked = use_signal(|| None::<(String, String)>); // (file name, file text)
    let mut code = use_signal(String::new);
    let act = use_act();
    let load = move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/radha/records").await {
                records.set(r.arr("records"));
            }
        });
    };
    use_hook(move || load());
    let pick = move |_| {
        spawn(async move {
            let Some(h) = rfd::AsyncFileDialog::new().set_title("Open a RADHA share file").add_filter("RADHA share file", &["radha", "json"]).pick_file().await else { return };
            let bytes = h.read().await;
            match String::from_utf8(bytes) {
                Ok(text) => {
                    picked.set(Some((h.file_name(), text)));
                    code.set(String::new());
                }
                Err(_) => {
                    let mut e = act.err;
                    e.set(Some("That file is not a RADHA share file.".into()));
                }
            }
        });
    };
    let open = move |_| {
        let Some((name, text)) = picked() else { return };
        spawn(async move {
            if let Some(r) = act.run(None, api::post("/v1/radha/import", json!({ "file": text, "code": code(), "fileName": name }))).await {
                picked.set(None);
                load();
                ctx.go(Route::Radha(r.str_("id")));
            }
        });
    };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Records shared by patients (RADHA)" }
                Info { text: "Patients using the RADHA app can share their profile and lab reports as an encrypted .radha file. They send the file (WhatsApp, email, AirDrop) and tell you its 12-character code. Open it here to review and correct it, then send an updated file back.".to_string() }
                span { class: "spacer" }
                if can_import { button { class: "btn btn-primary", onclick: pick, "Open .radha file…" } }
            }
            if let Some((name, _)) = picked() {
                div { class: "inline-form",
                    span { class: "code", "{name}" }
                    label { "Share code "
                        input { autofocus: true, value: "{code}", placeholder: "K7Q2-9MXR-4TBW", size: 16, oninput: move |e| code.set(e.value()),
                            onkeydown: move |e| if e.key() == Key::Enter { open(()) } }
                    }
                    button { class: "btn btn-primary", disabled: act.busy() || code.read().trim().is_empty(), onclick: move |_| open(()), "Open" }
                    button { class: "btn", onclick: move |_| picked.set(None), "Cancel" }
                }
            }
            ActStatus { act }
            if records.read().is_empty() {
                p { class: "muted", "No shared records yet." }
            } else {
                table { class: "table",
                    thead { tr { th { "Patient" } th { "Reports" } th { "Latest report" } th { "Shared by" } th { "Imported" } th { "Changes" } } }
                    tbody {
                        for r in records.read().iter() {
                            {
                                let id = r.str_("id");
                                let id2 = id.clone();
                                rsx! {
                                    tr { key: "{id}", class: "clickable", onclick: move |_| ctx.go(Route::Radha(id2.clone())),
                                        td { strong { {r.str_("patientName")} } " " span { class: "muted", {sex_label(&r.str_("patientSex"))} } }
                                        td { {r.int("reportCount").to_string()} }
                                        td { {r.ostr("latestReport").unwrap_or_else(|| "—".into())} }
                                        td { {format!("{} ({})", r.str_("sourceApp"), r.str_("sourceRole"))} }
                                        td { {format!("{} · {}", fmt_time(r.ostr("importedAt").as_deref()), r.str_("importedBy"))} }
                                        td { {if r.int("revisionCount") > 0 { format!("{} revision(s)", r.int("revisionCount")) } else { "—".into() }} }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Reports,
    Profile,
    Documents,
    History,
}

/// One imported record: review, correct, add notes, send back.
#[component]
pub fn RadhaRecordView(id: String) -> Element {
    let ctx = use_context::<Ctx>();
    let mut rec = use_signal(|| None::<Value>);
    let mut err = use_signal(|| None::<String>);
    let mut tab = use_signal(|| Tab::Reports);
    let mut report_i = use_signal(|| None::<usize>);
    let mut edits = use_signal(BTreeMap::<String, Value>::new);
    let mut note = use_signal(String::new);
    let mut sent = use_signal(|| None::<(String, String)>); // (code, saved path)
    let act = use_act();
    let id_sig = use_signal(|| id.clone());
    let load = move || {
        spawn(async move {
            match api::get(&format!("/v1/radha/records/{}", id_sig())).await {
                Ok(r) => {
                    rec.set(Some(r));
                    edits.set(BTreeMap::new());
                }
                Err(e) => err.set(Some(e.to_string())),
            }
        });
    };
    use_hook(move || load());
    let can_edit = ctx.has("Med2a:radha.edit");

    let Some(r) = rec() else {
        return rsx! { div { class: "card", if let Some(e) = err() { p { class: "alert alert-error", "{e}" } } else { p { class: "muted", "Loading…" } } } };
    };
    let pl = &r["payload"];
    let pt = &pl["patient"];
    let reports = pl.arr("reports");
    // Latest report first by default.
    let cur_i = report_i().unwrap_or_else(|| {
        reports.iter().enumerate().max_by(|a, b| a.1.str_("date").cmp(&b.1.str_("date"))).map(|(i, _)| i).unwrap_or(0)
    });
    let pending = edits.read().len();
    // Current value at a JSON pointer, with any unsaved edit applied.
    let val = move |path: &str| -> Value {
        if let Some(v) = edits.read().get(path) {
            return v.clone();
        }
        rec.read().as_ref().and_then(|r| r["payload"].pointer(path).cloned()).unwrap_or(Value::Null)
    };
    let mut set = move |path: String, v: Value| {
        let original = rec.read().as_ref().and_then(|r| r["payload"].pointer(&path).cloned()).unwrap_or(Value::Null);
        let mut e = edits.write();
        if original == v { e.remove(&path); } else { e.insert(path, v); }
    };
    let save = move |_| {
        let version = rec.read().as_ref().map(|r| r.int("version")).unwrap_or(0);
        let list: Vec<Value> = edits.read().iter().map(|(p, v)| json!({ "path": p, "value": v })).collect();
        let n = note();
        spawn(async move {
            if act.run(Some("Changes saved"), api::post(&format!("/v1/radha/records/{}/edits", id_sig()), json!({ "version": version, "edits": list, "note": n }))).await.is_some() {
                note.set(String::new());
                load();
            }
        });
    };
    let send_back = move |_| {
        spawn(async move {
            let Some(x) = act.run(None, api::post(&format!("/v1/radha/records/{}/export", id_sig()), json!({}))).await else { return };
            let Some(h) = rfd::AsyncFileDialog::new().set_title("Save the file for the patient").set_file_name(x.str_("fileName")).add_filter("RADHA share file", &["radha"]).save_file().await else {
                let mut e = act.err;
                e.set(Some("Not saved: no file chosen. Press Send back again when ready.".into()));
                return;
            };
            match h.write(x.str_("file").as_bytes()).await {
                Ok(()) => sent.set(Some((x.str_("code"), h.path().display().to_string()))),
                Err(e) => {
                    let mut er = act.err;
                    er.set(Some(format!("Could not save the file: {e}")));
                }
            }
        });
    };

    let tabs = [(Tab::Reports, format!("Reports ({})", reports.len())), (Tab::Profile, "Profile & clinical record".to_string()),
        (Tab::Documents, format!("Documents ({})", pl.arr("documents").len())), (Tab::History, format!("Changes ({})", pl.arr("revisions").len()))];
    let sex = sex_label(&pt.str_("sex"));
    let dob = pt.str_("dob");
    rsx! {
        section {
            nav { class: "crumbs", aria_label: "Breadcrumb",
                button { class: "link", onclick: move |_| ctx.go(Route::Sub("Med2a".into())), "Outpatients · RADHA records" }
            }
            div { class: "pt-banner", aria_label: "Patient banner",
                div { class: "pt-main",
                    span { class: "pt-name", {pt.str_("name")} }
                    span { class: "badge badge-muted", title: "Shared by the patient from the RADHA app; not verified by the hospital", "PATIENT-SHARED" }
                    if !sex.is_empty() { span { class: "pt-meta", "{sex}" } }
                    if !dob.is_empty() { span { class: "pt-meta", "born {dob}" } }
                    span { class: "pt-meta", {format!("from {} · imported {} by {}", r.str_("sourceApp"), fmt_time(r.ostr("importedAt").as_deref()), r.str_("importedBy"))} }
                }
            }
            div { class: "card",
                div { class: "card-head",
                    if pending > 0 { strong { {format!("{pending} unsaved change(s)")} } } else { span { class: "muted", {format!("Version {}", r.int("version"))} } }
                    span { class: "spacer" }
                    if can_edit && pending > 0 {
                        input { value: "{note}", placeholder: "Note for the patient (optional)", size: 32, oninput: move |e| note.set(e.value()) }
                        button { class: "btn", onclick: move |_| edits.set(BTreeMap::new()), "Discard" }
                        button { class: "btn btn-primary", disabled: act.busy(), onclick: save, "Save changes" }
                    }
                    if can_edit && pending == 0 {
                        button { class: "btn btn-primary", disabled: act.busy(), title: "Make a new encrypted file with your changes and a new code, to send to the patient", onclick: send_back, "Send back to patient…" }
                    }
                    ActStatus { act }
                }
                if let Some((code, path)) = sent() {
                    div { class: "alert alert-info", role: "status",
                        p { strong { "File saved for the patient: " } span { class: "code", "{path}" } }
                        p { "Share code: " strong { class: "code", style: "font-size: 1.4em; letter-spacing: 0.08em;", "{code}" } }
                        p { class: "muted", "Send the file to the patient, and tell them the code separately (for example by phone). In RADHA they choose Patients → Import shared file." }
                    }
                }
            }
            div { class: "tabs", role: "tablist",
                for (t, label) in tabs {
                    button { key: "{label}", role: "tab", aria_selected: tab() == t, class: if tab() == t { "on" } else { "" }, onclick: move |_| tab.set(t), "{label}" }
                }
            }
            match tab() {
                Tab::Reports => rsx! {
                    if reports.is_empty() { div { class: "card", p { class: "muted", "No lab reports in this file." } } } else {
                        div { class: "card",
                            div { class: "inline-form",
                                label { "Report "
                                    select { onchange: move |e| report_i.set(e.value().parse().ok()),
                                        for (i, rp) in reports.iter().enumerate() {
                                            option { key: "{i}", value: "{i}", selected: i == cur_i, {format!("{} · {} · {} tests", rp.str_("date"), rp["source"].str_("fileName"), rp.arr("rows").len())} }
                                        }
                                    }
                                }
                            }
                            {
                                let rp = reports[cur_i].clone();
                                let notes_path = format!("/reports/{cur_i}/doctorNotes");
                                let np2 = notes_path.clone();
                                let rows = rp.arr("rows");
                                let an = &rp["analysis"];
                                rsx! {
                                    if !an.str_("headline").is_empty() { p { strong { {an.str_("headline")} } " " span { class: "muted", {an.str_("summary")} } } }
                                    label { class: "grow", "Doctor's notes for this report"
                                        textarea { rows: 3, disabled: !can_edit, value: shown_text(&val(&notes_path)), oninput: move |e| set(np2.clone(), if e.value().is_empty() { Value::Null } else { json!(e.value()) }) }
                                    }
                                    table { class: "table",
                                        thead { tr { th { "Test" } th { "Value (as printed)" } th { "Unit" } th { "Standard value" } th { "Reference" } th { "Status" } th { "Use" } } }
                                        tbody {
                                            for (j, row) in rows.iter().enumerate() {
                                                {
                                                    let vp = format!("/reports/{cur_i}/rows/{j}/rawValue");
                                                    let up = format!("/reports/{cur_i}/rows/{j}/rawUnit");
                                                    let ip = format!("/reports/{cur_i}/rows/{j}/include");
                                                    let (vp2, up2, ip2) = (vp.clone(), up.clone(), ip.clone());
                                                    let changed = edits.read().contains_key(&vp) || edits.read().contains_key(&up);
                                                    let status = row.str_("status");
                                                    let range = match (row.num("low"), row.num("high")) {
                                                        (Some(l), Some(h)) => format!("{l} – {h} {}", row.str_("unit")),
                                                        (Some(l), None) => format!("≥ {l} {}", row.str_("unit")),
                                                        (None, Some(h)) => format!("≤ {h} {}", row.str_("unit")),
                                                        _ => "—".into(),
                                                    };
                                                    let included = val(&ip).as_bool().unwrap_or(true);
                                                    rsx! {
                                                        tr { key: "{j}", class: if !included { "row-dim" } else { "" },
                                                            td { strong { {row.str_("name")} }
                                                                if row.str_("rawName") != row.str_("name") { br {} span { class: "muted", {format!("“{}”", row.str_("rawName"))} } }
                                                                if row.str_("editedBy") == "doctor" { br {} span { class: "badge badge-warn", "edited by doctor" } }
                                                            }
                                                            td { input { inputmode: "decimal", size: 8, disabled: !can_edit, value: shown_text(&val(&vp)),
                                                                class: if changed { "save-pending" } else { "" },
                                                                oninput: move |e| set(vp2.clone(), e.value().trim().parse::<f64>().map(|x| json!(x)).unwrap_or(Value::Null)) } }
                                                            td { input { size: 9, disabled: !can_edit, value: shown_text(&val(&up)), oninput: move |e| set(up2.clone(), json!(e.value())) } }
                                                            td { {format!("{} {}", shown(&row["value"]), row.str_("unit"))} }
                                                            td { class: "muted", "{range}" }
                                                            td { span { class: match status.as_str() { "low" | "high" => "badge badge-warn", "normal" => "badge badge-ok", _ => "badge badge-muted" }, {if row.flag("critical") { "CRITICAL".to_string() } else { status.to_uppercase() }} } }
                                                            td { input { r#type: "checkbox", disabled: !can_edit, checked: included, onchange: move |e| set(ip2.clone(), json!(e.checked())) } }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if !rp.arr("calculators").is_empty() {
                                        h4 { "Calculators (from RADHA)" }
                                        ul { class: "link-list",
                                            for c in rp.arr("calculators") { li { key: "{c.str_(\"id\")}", strong { {c.str_("name")} } {format!(": {} {} — {}", shown(&c["value"]), c.str_("unit"), c.str_("band"))} } }
                                        }
                                    }
                                    if !an.arr("observations").is_empty() {
                                        h4 { "Observations (from RADHA's rules)" }
                                        for o in an.arr("observations") {
                                            div { class: "ref-card", key: "{o.str_(\"title\")}",
                                                strong { {o.str_("title")} } " " span { class: "badge badge-muted", {o.str_("severity")} }
                                                p { {o.str_("detail")} }
                                                p { class: "muted", {o.arr("evidence").iter().map(|e| e.as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join(" · ")} }
                                            }
                                        }
                                    }
                                    if !an.arr("questions").is_empty() {
                                        h4 { "The patient's questions" }
                                        ol { for (k, q) in an.arr("questions").iter().enumerate() { li { key: "{k}", {q.str_("text")} } } }
                                    }
                                    if !rp.str_("rawText").is_empty() {
                                        details { summary { "Original report text" } pre { class: "code", style: "white-space: pre-wrap; max-height: 420px; overflow: auto;", {rp.str_("rawText")} } }
                                    }
                                }
                            }
                        }
                    }
                },
                Tab::Profile => rsx! { ProfilePanel { payload: pl.clone(), can_edit, edits, on_set: move |(p, v): (String, Value)| set(p, v) } },
                Tab::Documents => rsx! {
                    div { class: "card",
                        if pl.arr("documents").is_empty() { p { class: "muted", "No clinical documents in this file." } }
                        for d in pl.arr("documents") {
                            details { key: "{d.str_(\"id\")}", summary { {format!("{} · {}", d.str_("date"), d.str_("fileName"))} }
                                pre { class: "code", style: "white-space: pre-wrap; max-height: 420px; overflow: auto;", {d.str_("rawText")} } }
                        }
                    }
                },
                Tab::History => rsx! {
                    div { class: "card",
                        if pl.arr("revisions").is_empty() { p { class: "muted", "No changes yet." } }
                        for (k, rv) in pl.arr("revisions").iter().enumerate().rev() {
                            div { key: "{k}", class: "ref-card",
                                strong { {rv.str_("summary")} }
                                p { class: "muted", {format!("{} · {} ({} {})", fmt_time(rv.ostr("at").as_deref()), rv["by"].str_("name"), rv["by"].str_("app"), rv["by"].str_("role"))} }
                                ul { for (m, c) in rv.arr("changes").iter().enumerate() { li { key: "{m}", strong { {describe_path(&c.str_("path"), pl)} } {format!(": {} → {}", shown(&c["from"]), shown(&c["to"]))} } } }
                            }
                        }
                    }
                },
            }
        }
    }
}

/// "/reports/1/rows/19/rawValue" → "12 Mar report · HbA1c (value)", using the record itself for names.
fn describe_path(path: &str, pl: &Value) -> String {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let field_label = |k: &str| pl["dictionary"]["recordFields"][k]["label"].as_str().map(String::from);
    match parts.as_slice() {
        ["reports", i, rest @ ..] => {
            let rp = i.parse::<usize>().ok().and_then(|i| pl["reports"].get(i).cloned()).unwrap_or(Value::Null);
            let date = rp.str_("date");
            match rest {
                ["doctorNotes"] => format!("{date} report · doctor's notes"),
                ["rows", j, f] => {
                    let name = j.parse::<usize>().ok().and_then(|j| rp["rows"].get(j).map(|r| r.str_("name"))).unwrap_or_default();
                    let what = match *f { "rawValue" => "value", "rawUnit" => "unit", "include" => "used in analysis", other => other };
                    format!("{date} report · {name} ({what})")
                }
                _ => path.to_string(),
            }
        }
        ["patient", "record", k] => field_label(k).unwrap_or_else(|| k.to_string()),
        ["patient", "conditions", k] => format!("Condition: {k}"),
        ["patient", k] => match *k {
            "medications" => "Current medicines".into(), "allergies" => "Allergies".into(), "otherConditions" => "Other conditions".into(),
            "familyHistory" => "Family history".into(), "notes" => "Notes".into(), "heightCm" => "Height (cm)".into(), "weightKg" => "Weight (kg)".into(),
            "sbp" => "Systolic BP".into(), "dbp" => "Diastolic BP".into(), other => other.to_string(),
        },
        _ => path.to_string(),
    }
}

fn shown_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[component]
fn ProfilePanel(payload: Value, can_edit: bool, edits: Signal<BTreeMap<String, Value>>, on_set: EventHandler<(String, Value)>) -> Element {
    let pt = &payload["patient"];
    let val = |path: &str| -> Value { edits.read().get(path).cloned().unwrap_or_else(|| payload.pointer(path).cloned().unwrap_or(Value::Null)) };
    let fields = payload["dictionary"]["recordFields"].as_object().cloned().unwrap_or_default();
    let text_fields = [("medications", "Current medicines"), ("allergies", "Allergies"), ("otherConditions", "Other conditions"), ("familyHistory", "Family history"), ("notes", "Notes")];
    let num_fields = [("heightCm", "Height (cm)"), ("weightKg", "Weight (kg)"), ("sbp", "Systolic BP"), ("dbp", "Diastolic BP")];
    let conditions = [("diabetes", "Diabetes / prediabetes"), ("hypertension", "High blood pressure"), ("ckd", "Kidney disease"), ("liver", "Liver disease"), ("heart", "Heart disease / stroke"), ("thyroid", "Thyroid disorder")];
    rsx! {
        div { class: "card",
            h3 { "Profile" }
            p { class: "muted", {format!("Smoking: {} · Alcohol: {} · Phone: {}", shown(&pt["smoking"]), shown(&pt["alcohol"]), shown(&pt["phone"]))} }
            div { class: "inline-form",
                for (k, label) in num_fields {
                    {
                        let path = format!("/patient/{k}");
                        let p2 = path.clone();
                        rsx! { label { key: "{k}", "{label} " input { inputmode: "decimal", size: 7, disabled: !can_edit, value: shown_text(&val(&path)),
                            oninput: move |e| on_set.call((p2.clone(), e.value().trim().parse::<f64>().map(|x| json!(x)).unwrap_or(Value::Null))) } } }
                    }
                }
            }
            div { class: "inline-form",
                for (k, label) in conditions {
                    {
                        let path = format!("/patient/conditions/{k}");
                        let p2 = path.clone();
                        rsx! { label { key: "{k}", input { r#type: "checkbox", disabled: !can_edit, checked: val(&path).as_bool().unwrap_or(false), onchange: move |e| on_set.call((p2.clone(), json!(e.checked()))) } " {label}" } }
                    }
                }
            }
            for (k, label) in text_fields {
                {
                    let path = format!("/patient/{k}");
                    let p2 = path.clone();
                    rsx! { label { key: "{k}", class: "grow", "{label}"
                        textarea { rows: 2, disabled: !can_edit, value: shown_text(&val(&path)), oninput: move |e| on_set.call((p2.clone(), json!(e.value()))) } } }
                }
            }
        }
        for (sec, title) in SECTIONS {
            {
                // Height, weight, BP, allergies and family history are edited in the Profile card above.
                let mut keys: Vec<(String, Value)> = fields.iter()
                    .filter(|(k, f)| f["section"] == *sec && !["heightCm", "weightKg", "bpSitting", "allergies", "familyHistory"].contains(&k.as_str()))
                    .map(|(k, f)| (k.clone(), f.clone())).collect();
                keys.sort_by(|a, b| a.1.str_("label").cmp(&b.1.str_("label")));
                let filled = keys.iter().filter(|(k, _)| !matches!(val(&format!("/patient/record/{k}")), Value::Null)).count();
                rsx! {
                    details { key: "{sec}", class: "card", open: filled > 0,
                        summary { strong { "{title}" } span { class: "muted", {format!(" · {filled} of {} filled", keys.len())} } }
                        table { class: "table",
                            tbody {
                                for (k, f) in keys {
                                    {
                                        let path = format!("/patient/record/{k}");
                                        let p2 = path.clone();
                                        let src = &pt["sources"][&k];
                                        let numeric = matches!(f.str_("type").as_str(), "number" | "year");
                                        let opts: Vec<String> = match f.str_("type").as_str() {
                                            "yesno" => vec!["yes".into(), "no".into()],
                                            "presence" => vec!["present".into(), "absent".into()],
                                            _ => f.arr("options").iter().filter_map(|o| o.as_str().map(String::from)).collect(),
                                        };
                                        let cur = shown_text(&val(&path));
                                        rsx! {
                                            tr { key: "{k}",
                                                td { {f.str_("label")} }
                                                td {
                                                    if !opts.is_empty() {
                                                        select { disabled: !can_edit, onchange: move |e| on_set.call((p2.clone(), if e.value().is_empty() { Value::Null } else { json!(e.value()) })),
                                                            option { value: "", selected: cur.is_empty(), "—" }
                                                            for o in opts { option { key: "{o}", value: "{o}", selected: o == cur, "{o}" } }
                                                        }
                                                    } else {
                                                        input { size: 24, disabled: !can_edit, value: "{cur}", inputmode: if numeric { "decimal" } else { "text" },
                                                            oninput: move |e| {
                                                                let t = e.value();
                                                                let v = if t.trim().is_empty() { Value::Null } else if numeric { t.trim().parse::<f64>().map(|x| json!(x)).unwrap_or(json!(t)) } else { json!(t) };
                                                                on_set.call((p2.clone(), v));
                                                            } }
                                                    }
                                                }
                                                td { class: "muted",
                                                    if src.is_object() && src.str_("kind") != "manual" {
                                                        span { title: format!("As printed: “{}”", src.str_("printed")), {format!("📄 {} · {}{}", src.str_("fileName"), src.str_("date"), src.ostr("page").or_else(|| src["page"].as_i64().map(|p| p.to_string())).map(|p| format!(" · p. {p}")).unwrap_or_default())} }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
