//! Patient lists (OpenMRS-style): named lists of patients, shared within the facility.
use crate::api::{self, J, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, ConfirmButton, use_act};
use crate::patients::{PatientPicker, age_text};
use crate::placement::unit_name;
use dioxus::prelude::*;
use serde_json::{Value, json};

#[component]
pub fn ListsPage() -> Element {
    let ctx = use_context::<Ctx>();
    let mut lists = use_signal(Vec::<Value>::new);
    let mut name = use_signal(String::new);
    let mut desc = use_signal(String::new);
    let mut tick = use_signal(|| 0u64);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/lists").await {
            lists.set(r.arr("lists"));
        }
    });
    rsx! {
        section {
            div { class: "page-head", div { h1 { "Patient Lists" } } }
            div { class: "card",
                div { class: "inline-form",
                    label { class: "grow", "New list " input { value: "{name}", placeholder: "e.g. Diabetes follow-up", oninput: move |e| name.set(e.value()) } }
                    label { class: "grow", "Description " input { value: "{desc}", oninput: move |e| desc.set(e.value()) } }
                    button { class: "btn btn-primary", disabled: name.read().trim().chars().count() < 2 || act.busy(), onclick: move |_| {
                        let body = json!({ "name": name.read().trim(), "description": desc.read().trim() });
                        spawn(async move { if act.run(Some("Created"), api::post("/v1/lists", body)).await.is_some() { name.set(String::new()); desc.set(String::new()); tick += 1; } });
                    }, "Create" }
                    ActStatus { act }
                }
                table { class: "table board",
                    thead { tr { th { "List" } th { "Patients" } th { "Made by" } th { "Created" } } }
                    tbody {
                        if lists.read().is_empty() { tr { td { colspan: 4, class: "muted", "No lists yet." } } }
                        for l in lists.read().iter() {
                            {
                                let id = l.str_("id");
                                rsx! {
                                    tr { key: "{id}", class: "clickable", onclick: move |_| ctx.go(Route::List(id.clone())),
                                        td { strong { {l.str_("name")} } if let Some(d) = l.ostr("description") { div { class: "small muted", "{d}" } } }
                                        td { {l.int("size").to_string()} }
                                        td { {l.str_("owner")} if l.flag("mine") { " " span { class: "badge", "you" } } }
                                        td { {short_time(l.ostr("createdAt").as_deref())} }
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

#[component]
pub fn ListPage(id: String) -> Element {
    let ctx = use_context::<Ctx>();
    let id_sig = use_signal(|| id.clone());
    let mut data = use_signal(|| Value::Null);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);
    let mut adding = use_signal(|| false);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&format!("/v1/lists/{}", id_sig())).await {
            Ok(r) => data.set(r),
            Err(e) => err.set(Some(e.message)),
        }
    });
    if let Some(e) = err() {
        return rsx! { div { class: "card alert alert-error", "{e}" } };
    }
    let d = data();
    let l = d["list"].clone();
    let (i1, i2) = (id.clone(), id.clone());
    rsx! {
        section {
            button { class: "link small", onclick: move |_| ctx.go(Route::Lists), "← Lists" }
            div { class: "page-head", div { h1 { {l.str_("name")} } if let Some(x) = l.ostr("description") { p { class: "muted", "{x}" } } } }
            div { class: "card",
                div { class: "card-head",
                    h3 { "Patients " span { class: "badge", {d.arr("members").len().to_string()} } }
                    div { class: "actions",
                        button { class: "btn btn-primary", onclick: move |_| adding.toggle(), if adding() { "Close" } else { "+ Add patient" } }
                        if l.flag("mine") {
                            ConfirmButton { label: "Delete list", class: "btn", question: "Delete this list? The patients themselves are not affected.",
                                onconfirm: move |_| { let id = i1.clone(); spawn(async move { if act.run(None, api::post(&format!("/v1/lists/{id}/delete"), json!({}))).await.is_some() { ctx.go(Route::Lists); } }); } }
                        }
                        ActStatus { act }
                    }
                }
                if adding() {
                    PatientPicker { onpick: move |p: Value| { let id = i2.clone(); spawn(async move {
                        if act.run(Some("Added"), api::post(&format!("/v1/lists/{id}/members"), json!({ "patientId": p.str_("id") }))).await.is_some() { tick += 1; }
                    }); } }
                }
                table { class: "table board",
                    thead { tr { th { "Patient" } th { "Where now" } th { "Added" } th {} } }
                    tbody {
                        if d.arr("members").is_empty() { tr { td { colspan: 4, class: "muted", "No patients on this list." } } }
                        for m in d.arr("members") {
                            {
                                let pid = m.str_("id");
                                let (p2, lid) = (pid.clone(), id.clone());
                                rsx! {
                                    tr { key: "{pid}",
                                        td { button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {m.str_("label")} }
                                            div { class: "small muted", {format!("{} · {}, {}", m.str_("uhid"), m.str_("sex"), age_text(&m))} } }
                                        td { if let Some(u) = m.ostr("unitCode") { span { class: "badge", {unit_name(&ctx, &u)} } } else { span { class: "muted", "not in hospital" } } }
                                        td { class: "small", {format!("{} · {}", short_time(m.ostr("addedAt").as_deref()), m.str_("addedBy"))} }
                                        td { button { class: "btn btn-sm", onclick: move |_| { let (lid, p2) = (lid.clone(), p2.clone()); spawn(async move {
                                            if act.run(None, api::post(&format!("/v1/lists/{lid}/members/{p2}/remove"), json!({}))).await.is_some() { tick += 1; }
                                        }); }, "Remove" } }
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
