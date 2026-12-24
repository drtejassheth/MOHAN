//! The hospital's own details: name, address, phone, registration numbers, logo and paper size. Entered once
//! here; every printed page (prescription, bill, receipt, report, certificate) takes its letterhead from here.
use crate::api::{self, J};
use crate::med1::common::{ActStatus, Info, use_act};
use dioxus::prelude::*;
use serde_json::{Value, json};

const FIELDS: [(&str, &str, &str); 9] = [
    ("tagline", "Tagline", "A line under the name"),
    ("phone", "Phone", ""),
    ("email", "Email", ""),
    ("website", "Website", ""),
    ("timings", "Timings", "OPD 9 am to 1 pm, 5 pm to 8 pm"),
    ("registrationNo", "Registration no.", "Clinical establishment registration"),
    ("gstin", "GSTIN", "15 characters"),
    ("drugLicenceNo", "Drug licence", "Pharmacy licence numbers"),
    ("printFooter", "Footer", "A line at the foot of printed pages"),
];

#[component]
pub fn HospitalScreen() -> Element {
    let mut h = use_signal(|| None::<Value>);
    // None = keep the present logo, Some("") = remove it, Some(data) = a new picture.
    let mut logo = use_signal(|| None::<String>);
    let act = use_act();
    let _load = use_resource(move || async move {
        if let Ok(r) = api::get("/v1/hospital").await {
            h.set(Some(r));
        }
    });
    let Some(d) = h() else { return rsx! {} };
    let can = d.flag("canEdit");
    let mut set = move |k: &'static str, v: String| {
        if let Some(x) = h.write().as_mut() {
            x[k] = json!(v);
        }
    };
    let choose = move |_| {
        spawn(async move {
            let Some(f) = rfd::AsyncFileDialog::new().set_title("Hospital logo").add_filter("Picture", &["png", "jpg", "jpeg", "webp"]).pick_file().await else { return };
            let name = f.file_name().to_lowercase();
            let mime = if name.ends_with(".png") { "image/png" } else if name.ends_with(".webp") { "image/webp" } else { "image/jpeg" };
            let bytes = f.read().await;
            if bytes.len() > 300 * 1024 {
                act.fail("The picture is too large: keep it under 300 KB");
                return;
            }
            use base64::Engine;
            logo.set(Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes))));
        });
    };
    let save = move |_| {
        let Some(x) = h.peek().clone() else { return };
        let mut body = json!({ "name": x.str_("name"), "address": x.str_("address"), "rxPaper": x.str_("rxPaper") });
        for (k, _, _) in FIELDS {
            body[k] = json!(x.str_(k));
        }
        if let Some(l) = logo.peek().clone() {
            body["logo"] = json!(l);
        }
        spawn(async move {
            if let Some(r) = act.run(Some("Saved"), api::post("/v1/hospital", body)).await {
                *crate::print::HOSPITAL.write() = r.clone();
                h.set(Some(r));
                logo.set(None);
            }
        });
    };
    let shown_logo = logo().or_else(|| d.ostr("logo")).filter(|l| !l.is_empty());
    let (is_demo, demo_open) = (d.flag("demo"), d.flag("demoOpen"));
    rsx! {
        if can && !is_demo {
            crate::setup::TrainingCopy { open: demo_open, onchange: move |now: bool| { if let Some(x) = h.write().as_mut() { x["demoOpen"] = json!(now); } } }
        }
        div { class: "card",
            div { class: "card-head",
                h3 { "Hospital " Info { text: "Entered once. The prescription, bill, receipt, reports and certificates all print this letterhead.".to_string() } }
                ActStatus { act }
            }
            if !can { p { class: "muted small", "Only an administrator can change these details." } }
            div { class: "form-fields",
                label { class: "form-field wide", "Name" input { disabled: !can, value: d.str_("name"), oninput: move |e| set("name", e.value()) } }
                label { class: "form-field wide", "Address" textarea { rows: 2, disabled: !can, value: d.str_("address"), oninput: move |e| set("address", e.value()) } }
                for (k, label, hint) in FIELDS {
                    label { key: "{k}", class: "form-field", "{label}" input { disabled: !can, placeholder: "{hint}", value: d.str_(k), oninput: move |e| set(k, e.value()) } }
                }
                label { class: "form-field", span { "Paper " Info { text: "The paper prescriptions print on. A5 is half of A4.".to_string() } }
                    select { disabled: !can, onchange: move |e| set("rxPaper", e.value()),
                        for p in mohan_core::rx::PAPERS.iter() { option { key: "{p}", value: "{p}", selected: d.str_("rxPaper") == *p, "{p}" } }
                    }
                }
            }
            div { class: "inline-form",
                if let Some(l) = shown_logo { img { class: "hospital-logo", src: "{l}", alt: "Hospital logo" } } else { span { class: "muted small", "No logo" } }
                if can {
                    button { class: "btn btn-sm", onclick: choose, "Choose logo…" }
                    button { class: "btn btn-sm", disabled: logo().as_deref() == Some("") || (logo().is_none() && d.ostr("logo").is_none()), onclick: move |_| logo.set(Some(String::new())), "Remove logo" }
                }
            }
            if can { button { class: "btn btn-primary", disabled: act.busy() || d.str_("name").trim().chars().count() < 3, onclick: save, "Save" } }
        }
    }
}
