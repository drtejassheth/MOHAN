//! Orders and results: ordering from the patient page, and the work lists of the Laboratory (Med4a),
//! Radiology (Med4b) and the pharmacy (Adm4d). Features modelled on OpenMRS orders, laboratory, radiology
//! and dispensing apps.
use crate::api::{self, J, human, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, Info, NumField, ReasonButton, use_act};
use crate::patients::age_text;
use crate::placement::unit_name;
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::{Value, json};

fn status_badge(s: &str) -> &'static str {
    match s {
        "completed" => "badge badge-ok",
        "cancelled" | "declined" => "badge badge-muted",
        "in_progress" => "badge badge-warn",
        _ => "badge",
    }
}

fn flag_class(f: &str) -> &'static str {
    match f {
        "normal" => "",
        "low" | "high" | "abnormal" => "v-abnormal",
        _ => "v-critical",
    }
}

fn flag_text(f: &str) -> &'static str {
    match f {
        "low" => "L",
        "high" => "H",
        "critical_low" => "LL",
        "critical_high" => "HH",
        "abnormal" => "!",
        _ => "",
    }
}

/// Results of a lab order or the report of a scan.
#[component]
pub fn OrderResults(o: Value) -> Element {
    let results = o.arr("results");
    let report = o["report"].clone();
    rsx! {
        if !results.is_empty() {
            table { class: "table dense results",
                tbody {
                    for r in results.iter() {
                        tr { key: "{r.str_(\"code\")}", class: flag_class(&r.str_("flag")),
                            td { {r.str_("name")} }
                            td { strong { {r.ostr("valueNum").or(r.ostr("valueText")).unwrap_or_default()} } " " {r.str_("unit")} " " strong { {flag_text(&r.str_("flag"))} } }
                            td { class: "muted small", {r.ostr("refRange").map(|x| format!("({x})")).unwrap_or_default()} }
                        }
                    }
                }
            }
        }
        if !report.is_null() {
            div { class: "small report",
                div { strong { "Findings: " } {report.str_("findings")} }
                div { strong { "Impression: " } {report.str_("impression")} }
                if let Some(u) = report.ostr("imageUrl") { a { href: "{u}", target: "_blank", rel: "noopener", "Open images" } }
                div { class: "muted", {format!("{} · {}", report.str_("reportedBy"), short_time(report.ostr("reportedAt").as_deref()))} }
            }
        }
    }
}

#[component]
pub fn PatientOrders(id: String) -> Element {
    let ctx = use_context::<Ctx>();
    let id_sig = use_signal(|| id.clone());
    let mut orders = use_signal(Vec::<Value>::new);
    let mut tick = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/patients/{}/orders", id_sig())).await {
            orders.set(r.arr("orders"));
        }
    });
    let can_order = ctx.has("Med2a:order.place");
    let act = use_act();
    rsx! {
        if can_order { OrderForm { id: id.clone(), ondone: move |_| tick += 1 } }
        div { class: "card",
            div { class: "card-head", h3 { "Orders " span { class: "badge", {orders.read().len().to_string()} } } ActStatus { act } }
            if orders.read().is_empty() { p { class: "muted", "None" } }
            for o in orders.read().iter() {
                {
                    let oid = o.str_("id");
                    let open = matches!(o.str_("status").as_str(), "ordered" | "in_progress");
                    rsx! {
                        div { key: "{oid}", class: "hist",
                            div {
                                span { class: "badge", {human(&o.str_("kind"))} } " " strong { {o.str_("name")} } " "
                                span { class: status_badge(&o.str_("status")), {human(&o.str_("status"))} } " "
                                if o.str_("priority") != "routine" { span { class: "badge badge-bad", {o.str_("priority")} } " " }
                                span { class: "muted small", {format!("{} · {} · {}", o.str_("orderNo"), short_time(o.ostr("orderedAt").as_deref()), o.str_("orderedBy"))} }
                                if o.str_("kind") != "drug" && o.str_("status") == "completed" { " " crate::print::PrintFetch { kind: "report".to_string(), url: format!("/v1/print/order/{}", o.str_("id")), label: "Report".to_string() } }
                                if open && can_order { " " ReasonButton { label: "Cancel", placeholder: "Why cancel?", min: 3, onsubmit: move |r: String| { let oid = oid.clone(); spawn(async move {
                                    if act.run(Some("Cancelled"), api::post(&format!("/v1/orders/{oid}/cancel"), json!({ "reason": r }))).await.is_some() { tick += 1; } }); } } }
                            }
                            if o.str_("kind") == "drug" {
                                div { class: "small", {format!("{} {} {} {}{} · qty {} · dispensed {}", o.num("dose").unwrap_or(0.0), o.str_("doseUnit"), o.str_("route"), o.str_("frequency"),
                                    o.ostr("durationDays").map(|d| format!(" × {d} days")).unwrap_or_default(), o.num("quantity").unwrap_or(0.0), o.num("dispensedQty").unwrap_or(0.0))}
                                    if let Some(a) = o.ostr("allergyOverride") { span { class: "badge badge-bad", title: "Prescribed despite a recorded allergy: {a}", "allergy override" } } }
                            }
                            if let Some(i) = o.ostr("instructions") { div { class: "small muted", "{i}" } }
                            if let Some(r) = o.ostr("stopReason") { div { class: "small muted", {format!("Stopped: {r}")} } }
                            OrderResults { o: o.clone() }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn OrderForm(id: String, ondone: EventHandler<()>) -> Element {
    let mut cat = use_signal(|| None::<Value>);
    let mut kind = use_signal(|| "lab".to_string());
    let mut code = use_signal(String::new);
    let mut priority = use_signal(|| "routine".to_string());
    let mut instructions = use_signal(String::new);
    let mut dose = use_signal(|| Some(1.0));
    let mut dose_unit = use_signal(|| "tab".to_string());
    let mut route = use_signal(|| "oral".to_string());
    let mut freq = use_signal(|| "BD".to_string());
    let mut days = use_signal(|| Some(5.0));
    let mut qty = use_signal(|| None::<f64>);
    let mut override_reason = use_signal(String::new);
    let mut allergy_warn = use_signal(|| None::<String>);
    let act = use_act();
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/orderables").await {
                cat.set(Some(r));
            }
        });
    });
    let Some(c) = cat() else { return rsx! {} };
    let concepts: Vec<Value> = c.arr("concepts").into_iter().filter(|x| x.str_("kind") == kind()).collect();
    let drugs = c.arr("drugs");
    let id2 = id.clone();
    let place = move |_| {
        let mut body = json!({ "kind": kind(), "priority": priority() });
        if !instructions.read().trim().is_empty() {
            body["instructions"] = json!(instructions.read().trim());
        }
        if kind() == "drug" {
            body["itemId"] = json!(code());
            body["dose"] = json!(dose());
            body["doseUnit"] = json!(dose_unit());
            body["route"] = json!(route());
            body["frequency"] = json!(freq());
            if let Some(d) = days() { body["durationDays"] = json!(d as i64); }
            if let Some(q) = qty() { body["quantity"] = json!(q); }
            if !override_reason.read().trim().is_empty() { body["allergyOverride"] = json!(override_reason.read().trim()); }
        } else {
            body["conceptCode"] = json!(code());
        }
        let id = id2.clone();
        spawn(async move {
            allergy_warn.set(None);
            match api::post(&format!("/v1/patients/{id}/orders"), body.clone()).await {
                Ok(_) => {
                    let mut ok = act.ok;
                    ok.set(Some("Ordered".into()));
                    code.set(String::new());
                    instructions.set(String::new());
                    override_reason.set(String::new());
                    qty.set(None);
                    ondone.call(());
                }
                Err(e) if e.code == "allergy_warning" => allergy_warn.set(Some(e.message)),
                Err(e) => act.fail(e.to_string()),
            }
        });
    };
    let selected_price = if kind() == "drug" { drugs.iter().find(|d| d.str_("id") == code()).map(|d| d.int("pricePaise")) } else { concepts.iter().find(|x| x.str_("code") == code()).map(|x| x.int("pricePaise")) };
    rsx! {
        div { class: "card order-box",
            div { class: "card-head",
                h3 { "New order" }
                div { class: "seg", for (k, l) in [("lab", "Lab"), ("imaging", "Imaging"), ("drug", "Medicine")] {
                    button { key: "{k}", class: if kind() == k { "on" } else { "" }, onclick: move |_| { kind.set(k.to_string()); code.set(String::new()); allergy_warn.set(None); }, "{l}" } } }
            }
            div { class: "inline-form",
                select { class: "grow", value: "{code}", onchange: move |e| { code.set(e.value()); allergy_warn.set(None); },
                    option { value: "", if kind() == "drug" { "Medicine…" } else { "Test…" } }
                    if kind() == "drug" {
                        for d in drugs.iter() { option { key: "{d.str_(\"id\")}", value: d.str_("id"),
                            {format!("{} {} {} — {} in stock", d.str_("name"), d.str_("strength"), d.str_("form"), d.num("onHand").unwrap_or(0.0))} } }
                    } else {
                        for x in concepts.iter() { option { key: "{x.str_(\"code\")}", value: x.str_("code"), {format!("{} · {}", x.str_("name"), x.str_("category"))} } }
                    }
                }
                select { value: "{priority}", onchange: move |e| priority.set(e.value()), for p in ["routine", "urgent", "stat"] { option { key: "{p}", value: "{p}", selected: priority().to_string() == p.to_string(), "{p}" } } }
                if let Some(pr) = selected_price.filter(|p| *p > 0) { span { class: "muted small", title: "Billed automatically", {if kind() == "drug" { format!("{} each", rupees(pr)) } else { rupees(pr) }} } }
            }
            if kind() == "drug" {
                div { class: "inline-form",
                    NumField { label: "Dose", value: dose(), onchange: move |x| dose.set(x) }
                    select { value: "{dose_unit}", onchange: move |e| dose_unit.set(e.value()), for u in ["tab", "cap", "ml", "mg", "g", "vial", "amp", "drop", "puff", "sachet", "unit"] { option { key: "{u}", value: "{u}", selected: dose_unit().to_string() == u.to_string(), "{u}" } } }
                    select { value: "{route}", onchange: move |e| route.set(e.value()), for r in ["oral", "iv", "im", "sc", "topical", "inhaled", "eye", "ear", "rectal"] { option { key: "{r}", value: "{r}", selected: route().to_string() == r.to_string(), "{r}" } } }
                    select { value: "{freq}", onchange: move |e| freq.set(e.value()), for f in ["OD", "BD", "TDS", "QID", "HS", "Q6H", "Q8H", "Q12H", "SOS", "STAT"] { option { key: "{f}", value: "{f}", selected: freq().to_string() == f, "{f}" } } }
                    NumField { label: "Days", value: days(), onchange: move |x| days.set(x), min: 1.0, max: 365.0 }
                    NumField { label: "Qty", value: qty(), onchange: move |x| qty.set(x) }
                    Info { text: "Leave Qty empty for tablets/capsules: it is worked out as dose × times a day × days. Give it for SOS or liquids.".to_string() }
                }
            }
            div { class: "inline-form",
                input { class: "grow", placeholder: "Instructions (optional)", value: "{instructions}", oninput: move |e| instructions.set(e.value()) }
                button { class: "btn btn-primary", disabled: code.read().is_empty() || act.busy(), onclick: place, "Order" }
                ActStatus { act }
            }
            if let Some(w) = allergy_warn() {
                div { class: "alert alert-error",
                    strong { "Allergy warning: " } "{w}"
                    div { class: "inline-form",
                        input { class: "grow", placeholder: "Reason to prescribe anyway", value: "{override_reason}", oninput: move |e| override_reason.set(e.value()) }
                    }
                    p { class: "small", "Then press Order again." }
                }
            }
        }
    }
}

// ---------------- Work lists ----------------

/// A message that must stay on screen after the row it came from leaves the list (e.g. a critical result).
pub static DESK_NOTICE: GlobalSignal<Option<String>> = Signal::global(|| None);

#[derive(Clone, Copy, PartialEq)]
enum Desk {
    Lab,
    Imaging,
    Pharmacy,
}

impl Desk {
    fn path(self) -> &'static str {
        match self {
            Desk::Lab => "/v1/lab/worklist",
            Desk::Imaging => "/v1/imaging/worklist",
            Desk::Pharmacy => "/v1/pharmacy/queue",
        }
    }
}

#[component]
pub fn LabWorklist() -> Element {
    rsx! { Worklist { desk: Desk::Lab } }
}
#[component]
pub fn ImagingWorklist() -> Element {
    rsx! { Worklist { desk: Desk::Imaging } }
}
#[component]
pub fn PharmacyQueue() -> Element {
    rsx! { Worklist { desk: Desk::Pharmacy } }
}

#[component]
fn Worklist(desk: Desk) -> Element {
    let ctx = use_context::<Ctx>();
    let mut status = use_signal(|| "ordered".to_string());
    let mut data = use_signal(|| None::<Value>);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&format!("{}?status={}", desk.path(), status())).await {
            Ok(r) => data.set(Some(r)),
            Err(e) => err.set(Some(e.to_string())),
        }
    });
    // Refresh every 20 s so new orders appear.
    use_future(move || async move {
        loop {
            crate::platform::sleep(std::time::Duration::from_secs(20)).await;
            tick += 1;
        }
    });
    if let Some(e) = err() {
        return rsx! { div { class: "card notice", "{e}" } };
    }
    let Some(d) = data() else { return rsx! {} };
    let counts = d["counts"].clone();
    let (title, tabs): (&str, [(&str, String); 3]) = match desk {
        Desk::Lab => ("Lab work", [("ordered", format!("To collect {}", counts.int("ordered"))), ("in_progress", format!("Results due {}", counts.int("in_progress"))), ("completed", format!("Done {}", counts.int("done_today")))]),
        Desk::Imaging => ("Imaging work", [("ordered", format!("To schedule {}", counts.int("ordered"))), ("in_progress", format!("To report {}", counts.int("in_progress"))), ("completed", format!("Done {}", counts.int("done_today")))]),
        Desk::Pharmacy => ("Medicine orders", [("ordered", format!("New {}", counts.int("ordered"))), ("in_progress", format!("Part given {}", counts.int("in_progress"))), ("completed", format!("Done {}", counts.int("done_today")))]),
    };
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "{title}" } button { class: "btn btn-sm", onclick: move |_| tick += 1, "Refresh" } }
            if let Some(n) = DESK_NOTICE() { div { class: "alert alert-error", role: "alert", "{n} " button { class: "btn btn-sm", onclick: move |_| *DESK_NOTICE.write() = None, "Noted" } } }
            div { class: "tabs",
                for (k, l) in tabs {
                    button { key: "{k}", class: if status() == k { "on" } else { "" }, onclick: move |_| status.set(k.to_string()), "{l}" }
                }
            }
            if d.arr("orders").is_empty() { p { class: "muted", "Nothing here" } }
            for o in d.arr("orders") {
                {
                    let oid = o.str_("id");
                    let pid = o.str_("patientId");
                    rsx! {
                        div { key: "{oid}", class: "work-row",
                            div { class: "work-head",
                                if o.str_("priority") != "routine" { span { class: "badge badge-bad", {o.str_("priority").to_uppercase()} } " " }
                                strong { {o.str_("name")} } " · "
                                button { class: "link strong", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {o.str_("patientLabel")} }
                                span { class: "muted small", {format!(" {} · {}, {} · {} · {}{}", o.str_("uhid"), o.str_("sex"), age_text(&o), o.str_("orderNo"), short_time(o.ostr("orderedAt").as_deref()),
                                    o.ostr("unitCode").map(|u| format!(" · in {}", unit_name(&ctx, &u))).unwrap_or_default())} }
                                if let Some(sn) = o.ostr("sampleNo") { " " span { class: "badge", "{sn}" } }
                                if let Some(i) = o.ostr("instructions") { div { class: "small muted", "{i}" } }
                            }
                            match desk {
                                Desk::Lab => rsx! { LabActions { o: o.clone(), ondone: move |_| tick += 1 } },
                                Desk::Imaging => rsx! { ImagingActions { o: o.clone(), ondone: move |_| tick += 1 } },
                                Desk::Pharmacy => rsx! { DispenseActions { o: o.clone(), ondone: move |_| tick += 1 } },
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Decline(id: String, ondone: EventHandler<()>) -> Element {
    let act = use_act();
    rsx! {
        ReasonButton { label: "Decline", placeholder: "Why? (e.g. sample haemolysed)", min: 3, onsubmit: move |r: String| { let id = id.clone(); spawn(async move {
            if act.run(Some("Declined"), api::post(&format!("/v1/orders/{id}/decline"), json!({ "reason": r }))).await.is_some() { ondone.call(()); } }); } }
        ActStatus { act }
    }
}

#[component]
fn LabActions(o: Value, ondone: EventHandler<()>) -> Element {
    let mut vals = use_signal(std::collections::HashMap::<String, String>::new);
    let act = use_act();
    let id = o.str_("id");
    let status = o.str_("status");
    let comps = o.arr("components");
    if status == "ordered" {
        let (i1, i2) = (id.clone(), id.clone());
        let label = json!({ "patientLabel": o.str_("patientLabel"), "uhid": o.str_("uhid"), "name": o.str_("name"), "specimen": o.str_("specimen") });
        return rsx! {
            div { class: "actions",
                span { class: "small muted", {o.ostr("specimen").map(|s| format!("Sample: {s}")).unwrap_or_default()} }
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| { let id = i1.clone(); let mut label = label.clone(); spawn(async move {
                    if let Some(r) = act.run(Some("Collected"), api::post(&format!("/v1/orders/{id}/collect"), json!({}))).await {
                        label["sampleNo"] = r["sampleNo"].clone();
                        crate::print::print_html(crate::print::render("sample", &label));
                        ondone.call(());
                    } }); }, "Collect + label" }
                Decline { id: i2, ondone }
                ActStatus { act }
            }
        };
    }
    if status == "in_progress" {
        let id2 = id.clone();
        let cs = comps.clone();
        let o2 = o.clone();
        let save = move |_| {
            let values: Vec<Value> = cs.iter().map(|c| json!({ "code": c.str_("code"), "value": vals.read().get(&c.str_("code")).cloned().unwrap_or_default() })).collect();
            let id = id2.clone();
            let o2 = o2.clone();
            spawn(async move {
                if let Some(r) = act.run(Some("Results saved"), api::post(&format!("/v1/orders/{id}/results"), json!({ "values": values }))).await {
                    if !r.arr("critical").is_empty() {
                        *DESK_NOTICE.write() = Some(format!("CRITICAL result for {}: {} — the ordering section has an urgent to-do; phone the doctor now",
                            o2.str_("patientLabel"), r.arr("critical").iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")));
                    }
                    ondone.call(());
                }
            });
        };
        return rsx! {
            div { class: "result-entry",
                for c in comps.iter() {
                    {
                        let code = c.str_("code");
                        let range = match (c.num("low"), c.num("high")) { (Some(l), Some(h)) => format!("{l}–{h}"), _ => c.ostr("normal").map(|n| format!("normal: {n}")).unwrap_or_default() };
                        let current = vals.read().get(&code).cloned().unwrap_or_default();
                        let live = current.parse::<f64>().ok().map(|x| mohan_core::records::lab_flag(x, c.num("low"), c.num("high"), c.num("critLow"), c.num("critHigh"))).unwrap_or("normal");
                        let k2 = code.clone();
                        rsx! {
                            label { key: "{code}", class: format!("num {}", flag_class(live)), {c.str_("name")}
                                span { class: "num-wrap",
                                    input { value: "{current}", inputmode: if c.str_("type") == "number" { "decimal" } else { "text" },
                                        oninput: move |e| { vals.write().insert(k2.clone(), e.value()); } }
                                    span { class: "unit", {c.str_("unit")} }
                                }
                                span { class: "small muted", "{range}" }
                            }
                        }
                    }
                }
                div { class: "actions",
                    button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: save, "Save results" }
                    Decline { id: id.clone(), ondone }
                    ActStatus { act }
                }
            }
        };
    }
    rsx! { OrderResults { o: o.clone() } }
}

#[component]
fn ImagingActions(o: Value, ondone: EventHandler<()>) -> Element {
    let mut when = use_signal(|| api::to_local_input(Some(&(chrono::Utc::now() + chrono::Duration::minutes(30)).to_rfc3339())));
    let mut findings = use_signal(String::new);
    let mut impression = use_signal(String::new);
    let mut url = use_signal(String::new);
    let act = use_act();
    let id = o.str_("id");
    let status = o.str_("status");
    if status == "completed" || status == "declined" || status == "cancelled" {
        return rsx! { OrderResults { o: o.clone() } };
    }
    let (i1, i2, i3) = (id.clone(), id.clone(), id.clone());
    rsx! {
        div { class: "actions",
            if let Some(s) = o.ostr("scheduledAt") { span { class: "badge", {format!("Booked {}", short_time(Some(&s)))} } }
            input { r#type: "datetime-local", value: "{when}", oninput: move |e| when.set(e.value()) }
            button { class: "btn btn-sm", onclick: move |_| { let id = i1.clone(); let Some(t) = api::from_local_input(&when()) else { return }; spawn(async move {
                if act.run(Some("Booked"), api::post(&format!("/v1/orders/{id}/schedule"), json!({ "at": t }))).await.is_some() { ondone.call(()); } }); },
                if status == "ordered" { "Book slot" } else { "Re-book" } }
            Decline { id: i3, ondone }
        }
        div { class: "edit-details",
            label { "Findings" textarea { rows: 2, value: "{findings}", oninput: move |e| findings.set(e.value()) } }
            div { class: "inline-form",
                label { class: "grow", "Impression" input { value: "{impression}", oninput: move |e| impression.set(e.value()) } }
                label { class: "grow", "Images link (PACS) " input { value: "{url}", placeholder: "https://…", oninput: move |e| url.set(e.value()) } }
                button { class: "btn btn-primary btn-sm", disabled: findings.read().trim().len() < 5 || impression.read().trim().len() < 3 || act.busy(), onclick: move |_| {
                    let id = i2.clone();
                    let mut body = json!({ "findings": findings.read().trim(), "impression": impression.read().trim() });
                    if !url.read().trim().is_empty() { body["imageUrl"] = json!(url.read().trim()); }
                    spawn(async move { if act.run(Some("Reported"), api::post(&format!("/v1/orders/{id}/report"), body)).await.is_some() { ondone.call(()); } });
                }, "Save report" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn DispenseActions(o: Value, ondone: EventHandler<()>) -> Element {
    let left = o.num("quantity").unwrap_or(0.0) - o.num("dispensedQty").unwrap_or(0.0);
    let mut q = use_signal(move || Some(left));
    let act = use_act();
    let id = o.str_("id");
    let allergies: Vec<String> = o.arr("allergies").iter().filter_map(|a| a.as_str().map(String::from)).collect();
    if !matches!(o.str_("status").as_str(), "ordered" | "in_progress") {
        return rsx! { div { class: "small muted", {format!("{} · given {}", human(&o.str_("status")), o.num("dispensedQty").unwrap_or(0.0))} } };
    }
    let i2 = id.clone();
    rsx! {
        div { class: "small", {format!("{} {} {} {}{} · prescribed {} · left {left} · in stock {}", o.num("dose").unwrap_or(0.0), o.str_("doseUnit"), o.str_("route"), o.str_("frequency"),
            o.ostr("durationDays").map(|d| format!(" × {d} days")).unwrap_or_default(), o.num("quantity").unwrap_or(0.0), o.num("onHand").unwrap_or(0.0))} }
        if !allergies.is_empty() { div { class: "small text-danger", {format!("Allergies: {}", allergies.join(", "))} if let Some(r) = o.ostr("allergyOverride") { {format!(" — doctor's reason: {r}")} } } }
        div { class: "actions",
            NumField { label: "Give", value: q(), onchange: move |x| q.set(x), min: 0.0, max: left }
            button { class: "btn btn-primary btn-sm", disabled: q().is_none_or(|x| x <= 0.0) || act.busy(), onclick: move |_| { let id = id.clone(); let n = q().unwrap_or(0.0); spawn(async move {
                if let Some(r) = act.run(Some("Dispensed"), api::post(&format!("/v1/orders/{id}/dispense"), json!({ "quantity": n }))).await {
                    let b: Vec<String> = r.arr("batches").iter().map(|b| format!("{} × {}", b.str_("batchNo"), b.num("qty").unwrap_or(0.0))).collect();
                    let mut ok = act.ok;
                    ok.set(Some(format!("Dispensed from {}", b.join(", "))));
                    ondone.call(());
                } }); }, "Dispense" }
            Decline { id: i2, ondone }
            ActStatus { act }
        }
    }
}
