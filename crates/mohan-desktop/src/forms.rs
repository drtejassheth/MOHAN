//! Clinical forms (features modelled on OpenMRS form builder, form engine and fast data entry): the Forms
//! page (design, publish, retire), filling a form from the patient page, and quick back-entry of paper forms.
use crate::api::{self, J, short_time};
use crate::app::Ctx;
use crate::med1::common::{ActStatus, ConfirmButton, Info, use_act};
use crate::patients::{PatientPicker, age_text};
use dioxus::prelude::*;
use serde_json::{Map, Value, json};

const TYPES: &[(&str, &str)] = &[("text", "Text"), ("number", "Number"), ("choice", "Choice"), ("yesno", "Yes / no"), ("date", "Date"), ("note", "Heading / note")];

fn key_from(label: &str) -> String {
    let mut k: String = label.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    while k.contains("__") {
        k = k.replace("__", "_");
    }
    let k = k.trim_matches('_').chars().take(40).collect::<String>();
    if k.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) { k } else { format!("f_{k}") }
}

/// Fill in a form's fields (the "form engine").
#[component]
pub fn FormFields(fields: Vec<Value>, answers: Signal<Map<String, Value>>) -> Element {
    let mut answers = answers;
    rsx! {
        div { class: "form-fields",
            for f in fields.iter() {
                {
                    let key = f.str_("key");
                    let ty = f.str_("type");
                    let label = format!("{}{}", f.str_("label"), if f.flag("required") { " *" } else { "" });
                    let cur = answers.read().get(&key).cloned().unwrap_or(Value::Null);
                    let text = match &cur { Value::String(s) => s.clone(), Value::Null => String::new(), v => v.to_string() };
                    let k2 = key.clone();
                    let k3 = key.clone();
                    let mut set = move |v: Value| { answers.write().insert(k2.clone(), v); };
                    match ty.as_str() {
                        "note" => rsx! { h4 { key: "{key}", class: "form-note", {f.str_("label")} } },
                        "yesno" => rsx! {
                            div { key: "{key}", class: "form-field", span { "{label}" }
                                div { class: "seg",
                                    button { class: if cur == json!(true) { "on" } else { "" }, onclick: move |_| set(json!(true)), "Yes" }
                                    button { class: if cur == json!(false) { "on" } else { "" }, onclick: move |_| { let mut a = answers; a.write().insert(k3.clone(), json!(false)); }, "No" }
                                }
                            }
                        },
                        "choice" => rsx! {
                            label { key: "{key}", class: "form-field", "{label}"
                                select { value: "{text}", onchange: move |e| set(json!(e.value())),
                                    option { value: "", "—" }
                                    for o in f.arr("options") { option { key: "{o}", value: o.as_str().unwrap_or(""), {o.as_str().unwrap_or("")} } }
                                }
                            }
                        },
                        "number" => rsx! {
                            label { key: "{key}", class: "form-field", "{label}"
                                span { class: "num-wrap",
                                    input { r#type: "number", inputmode: "decimal", value: "{text}", step: "any",
                                        oninput: move |e| { let v = e.value(); set(v.trim().parse::<f64>().map(|x| json!(x)).unwrap_or(if v.trim().is_empty() { Value::Null } else { json!(v) })); } }
                                    if let Some(u) = f.ostr("unit") { span { class: "unit", "{u}" } }
                                }
                            }
                        },
                        "date" => rsx! { label { key: "{key}", class: "form-field", "{label}" input { r#type: "date", value: "{text}", oninput: move |e| set(json!(e.value())) } } },
                        _ => rsx! { label { key: "{key}", class: "form-field wide", "{label}" input { value: "{text}", oninput: move |e| set(json!(e.value())) } } },
                    }
                }
            }
        }
    }
}

fn answer_text(fields: &[Value], answers: &Value) -> Vec<(String, String)> {
    fields
        .iter()
        .filter(|f| f.str_("type") != "note")
        .filter_map(|f| {
            let v = answers.get(f.str_("key"))?;
            let t = match v {
                Value::Bool(b) => if *b { "Yes".into() } else { "No".into() },
                Value::String(s) => s.clone(),
                Value::Null => return None,
                other => format!("{other}{}", f.ostr("unit").map(|u| format!(" {u}")).unwrap_or_default()),
            };
            Some((f.str_("label"), t))
        })
        .collect()
}

/// The patient page's Forms tab: fill a published form; past entries.
#[component]
pub fn PatientForms(id: String) -> Element {
    let id_sig = use_signal(|| id.clone());
    let mut forms = use_signal(Vec::<Value>::new);
    let mut responses = use_signal(Vec::<Value>::new);
    let mut pick = use_signal(String::new);
    let answers = use_signal(Map::<String, Value>::new);
    let mut tick = use_signal(|| 0u64);
    let act = use_act();
    let ctx = use_context::<Ctx>();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/patients/{}/forms", id_sig())).await {
            responses.set(r.arr("responses"));
        }
        if ctx.has("Med2a:chart.write") {
            if let Ok(r) = api::get("/v1/forms").await {
                forms.set(r.arr("forms").into_iter().filter(|f| f.str_("status") == "published").collect());
            }
        }
    });
    let chosen = forms.read().iter().find(|f| f.str_("id") == pick()).cloned();
    rsx! {
        if ctx.has("Med2a:chart.write") {
            div { class: "card",
                div { class: "inline-form",
                    select { class: "grow", value: "{pick}", onchange: move |e| { pick.set(e.value()); let mut a = answers; a.set(Map::new()); },
                        option { value: "", if forms.read().is_empty() { "No published forms" } else { "Fill a form…" } }
                        for f in forms.read().iter() { option { key: "{f.str_(\"id\")}", value: f.str_("id"), {f.str_("name")} } }
                    }
                    ActStatus { act }
                }
                if let Some(f) = chosen {
                    if let Some(d) = f.ostr("description") { p { class: "muted small", "{d}" } }
                    FormFields { fields: f.arr("fields"), answers }
                    div { class: "actions",
                        button { class: "btn btn-primary", disabled: act.busy(), onclick: move |_| {
                            let body = json!({ "formId": pick(), "answers": Value::Object(answers.read().clone()) });
                            let id = id_sig();
                            spawn(async move { if act.run(Some("Saved"), api::post(&format!("/v1/patients/{id}/forms"), body)).await.is_some() { pick.set(String::new()); tick += 1; } });
                        }, "Save" }
                    }
                }
            }
        }
        div { class: "card",
            h3 { "Filled forms " span { class: "badge", {responses.read().len().to_string()} } }
            if responses.read().is_empty() { p { class: "muted", "None" } }
            for r in responses.read().iter() {
                div { key: "{r.str_(\"id\")}", class: "hist",
                    div { strong { {r.str_("formName")} } span { class: "muted small", {format!(" · {} · {}{}", short_time(r.ostr("enteredAt").as_deref()), r.str_("enteredBy"), if r.flag("backEntry") { " · from paper" } else { "" })} } }
                    div { class: "small", {answer_text(&r.arr("fields"), &r["answers"]).into_iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(" · ")} }
                }
            }
        }
    }
}

/// The Forms page: list, design and publish forms.
#[component]
pub fn FormsPage() -> Element {
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut editing = use_signal(|| None::<Value>);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/forms").await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! { div { class: "page-head", h1 { "Forms" } } } };
    let design = d.flag("canDesign");
    rsx! {
        section {
            div { class: "page-head", div { h1 { "Forms" } } }
            if let Some(f) = editing() {
                FormDesigner { key: "{f.str_(\"id\")}", form: f, ondone: move |_| { editing.set(None); tick += 1; } }
            }
            div { class: "card",
                div { class: "card-head",
                    h3 { "Forms" }
                    if design && editing().is_none() { button { class: "btn btn-primary btn-sm", onclick: move |_| editing.set(Some(json!({ "id": "", "name": "", "fields": [] }))), "+ New form" } }
                    ActStatus { act }
                }
                table { class: "table board",
                    thead { tr { th { "Form" } th { "Section" } th { "Status" } th { "Fields" } th { "Filled" } th {} } }
                    tbody {
                        for f in d.arr("forms") {
                            {
                                let fid = f.str_("id");
                                let (f1, f2) = (fid.clone(), fid.clone());
                                let fv = f.clone();
                                let st = f.str_("status");
                                rsx! {
                                    tr { key: "{fid}",
                                        td { strong { {f.str_("name")} } if let Some(x) = f.ostr("description") { div { class: "small muted", "{x}" } } }
                                        td { {f.ostr("unitCode").map(|u| mohan_core::subdivision_name(&u)).unwrap_or_else(|| "Any".into())} }
                                        td { span { class: if st == "published" { "badge badge-ok" } else if st == "draft" { "badge badge-warn" } else { "badge badge-muted" }, {format!("{st} v{}", f.int("version"))} } }
                                        td { {f.arr("fields").len().to_string()} }
                                        td { {f.int("responses").to_string()} }
                                        td { if design && st != "retired" {
                                            button { class: "btn btn-sm", onclick: move |_| editing.set(Some(fv.clone())), "Edit" }
                                            if st == "draft" { button { class: "btn btn-sm btn-primary", onclick: move |_| { let id = f1.clone(); spawn(async move {
                                                if act.run(Some("Published"), api::post(&format!("/v1/forms/{id}/publish"), json!({}))).await.is_some() { tick += 1; } }); }, "Publish" } }
                                            ConfirmButton { label: "Retire", class: "btn btn-sm", question: "Stop using this form? Filled forms are kept.", onconfirm: move |_| { let id = f2.clone(); spawn(async move {
                                                if act.run(Some("Retired"), api::post(&format!("/v1/forms/{id}/retire"), json!({}))).await.is_some() { tick += 1; } }); } }
                                        } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            QuickEntry {}
        }
    }
}

#[component]
fn FormDesigner(form: Value, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let id = form.str_("id");
    let mut name = use_signal({ let v = form.str_("name"); move || v });
    let mut desc = use_signal({ let v = form.str_("description"); move || v });
    let mut unit = use_signal({ let v = form.str_("unitCode"); move || v });
    let mut fields = use_signal({ let v = form.arr("fields"); move || v });
    let mut preview = use_signal(|| false);
    let answers = use_signal(Map::<String, Value>::new);
    let act = use_act();
    let mut upd = move |i: usize, k: &str, v: Value| {
        let mut f = fields.write();
        if let Some(x) = f.get_mut(i) {
            x[k] = v;
        }
    };
    let save = move |_| {
        let body = json!({ "name": name.read().trim(), "description": if desc.read().trim().is_empty() { Value::Null } else { json!(desc.read().trim()) },
            "unitCode": if unit.read().is_empty() { Value::Null } else { json!(unit()) }, "fields": fields() });
        let id = id.clone();
        spawn(async move {
            let path = if id.is_empty() { "/v1/forms".to_string() } else { format!("/v1/forms/{id}") };
            if act.run(Some("Saved as draft"), api::post(&path, body)).await.is_some() {
                ondone.call(());
            }
        });
    };
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { if form.str_("id").is_empty() { "New form" } else { "Edit form" } Info { text: "Saving keeps it as a draft; Publish makes it available to fill. Editing a published form makes the next version.".to_string() } }
                div { class: "seg", button { class: if !preview() { "on" } else { "" }, onclick: move |_| preview.set(false), "Design" } button { class: if preview() { "on" } else { "" }, onclick: move |_| preview.set(true), "Preview" } } }
            div { class: "inline-form",
                input { class: "grow", placeholder: "Form name", value: "{name}", oninput: move |e| name.set(e.value()) }
                select { value: "{unit}", onchange: move |e| unit.set(e.value()),
                    option { value: "", "Any section" }
                    for s in ctx.all_subs() { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: unit().to_string() == s.str_("code"), {s.str_("name")} } }
                }
            }
            input { class: "wide", placeholder: "Description (optional)", value: "{desc}", oninput: move |e| desc.set(e.value()) }
            if preview() {
                FormFields { fields: fields(), answers }
            } else {
                table { class: "table dense field-table",
                    thead { tr { th { "Question" } th { "Type" } th { "Options / unit / range" } th { "Required" } th {} } }
                    tbody {
                        for (i, f) in fields().into_iter().enumerate() {
                            tr { key: "{i}",
                                td { input { value: f.str_("label"), oninput: move |e| { let l = e.value(); upd(i, "key", json!(key_from(&l))); upd(i, "label", json!(l)); } } }
                                td { select { value: f.str_("type"), onchange: move |e| upd(i, "type", json!(e.value())),
                                    for (k, l) in TYPES.iter() { option { key: "{k}", value: "{k}", "{l}" } } } }
                                td {
                                    if f.str_("type") == "choice" {
                                        input { placeholder: "Option 1, Option 2, …", value: f.arr("options").iter().filter_map(|o| o.as_str()).collect::<Vec<_>>().join(", "),
                                            oninput: move |e| upd(i, "options", json!(e.value().split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>())) }
                                    }
                                    if f.str_("type") == "number" {
                                        input { placeholder: "unit", size: 6, value: f.str_("unit"), oninput: move |e| upd(i, "unit", json!(e.value())) }
                                        input { placeholder: "min", size: 4, value: f.ostr("min").unwrap_or_default(), oninput: move |e| upd(i, "min", e.value().parse::<f64>().map(|x| json!(x)).unwrap_or(Value::Null)) }
                                        input { placeholder: "max", size: 4, value: f.ostr("max").unwrap_or_default(), oninput: move |e| upd(i, "max", e.value().parse::<f64>().map(|x| json!(x)).unwrap_or(Value::Null)) }
                                    }
                                }
                                td { input { r#type: "checkbox", checked: f.flag("required"), onchange: move |e| upd(i, "required", json!(e.checked())) } }
                                td {
                                    button { class: "link small", disabled: i == 0, onclick: move |_| { let mut v = fields.write(); v.swap(i, i - 1); }, "↑" }
                                    button { class: "link small", onclick: move |_| { let mut v = fields.write(); if i < v.len() { v.remove(i); } }, "Remove" }
                                }
                            }
                        }
                    }
                }
                button { class: "btn btn-sm", onclick: move |_| { let n = fields.read().len() + 1; fields.write().push(json!({ "key": format!("q{n}"), "label": "", "type": "text", "required": false })); }, "+ Question" }
            }
            div { class: "actions",
                button { class: "btn btn-primary", disabled: act.busy() || name.read().trim().len() < 3 || fields.read().is_empty(), onclick: save, "Save draft" }
                button { class: "btn", onclick: move |_| ondone.call(()), "Cancel" }
                ActStatus { act }
            }
        }
    }
}

/// Fast data entry: back-enter paper forms, one patient after another, without leaving the page.
#[component]
pub fn QuickEntry() -> Element {
    let ctx = use_context::<Ctx>();
    let mut forms = use_signal(Vec::<Value>::new);
    let mut pick = use_signal(String::new);
    let mut patient = use_signal(|| None::<Value>);
    let mut answers = use_signal(Map::<String, Value>::new);
    let mut count = use_signal(|| 0u32);
    let act = use_act();
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/forms").await {
                forms.set(r.arr("forms").into_iter().filter(|f| f.str_("status") == "published").collect());
            }
        });
    });
    if !ctx.has("Med2a:chart.write") {
        return rsx! {};
    }
    let chosen = forms.read().iter().find(|f| f.str_("id") == pick()).cloned();
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Quick entry " Info { text: "Enter paper forms after the fact: choose the form once, then patient, answers, Save & next.".to_string() } }
                if count() > 0 { span { class: "badge badge-ok", {format!("{} entered", count())} } } }
            select { value: "{pick}", onchange: move |e| { pick.set(e.value()); answers.set(Map::new()); },
                option { value: "", "Form…" }
                for f in forms.read().iter() { option { key: "{f.str_(\"id\")}", value: f.str_("id"), selected: pick().to_string() == f.str_("id"), {f.str_("name")} } }
            }
            if let Some(f) = chosen {
                if let Some(p) = patient() {
                    div { class: "inline-form", strong { {p.str_("label")} } span { class: "muted", {format!(" {} · {}, {}", p.str_("uhid"), p.str_("sex"), age_text(&p))} }
                        button { class: "link small", onclick: move |_| patient.set(None), "Change" } }
                    FormFields { fields: f.arr("fields"), answers }
                    div { class: "actions",
                        button { class: "btn btn-primary", disabled: act.busy(), onclick: move |_| {
                            let body = json!({ "formId": pick(), "answers": Value::Object(answers.read().clone()), "backEntry": true });
                            let pid = patient().map(|p| p.str_("id")).unwrap_or_default();
                            spawn(async move {
                                if act.run(Some("Saved — next patient"), api::post(&format!("/v1/patients/{pid}/forms"), body)).await.is_some() {
                                    answers.set(Map::new());
                                    patient.set(None);
                                    count += 1;
                                }
                            });
                        }, "Save & next" }
                        ActStatus { act }
                    }
                } else {
                    PatientPicker { onpick: move |p: Value| patient.set(Some(p)) }
                    ActStatus { act }
                }
            }
        }
    }
}
