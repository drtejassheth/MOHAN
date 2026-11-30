//! Command centre, ring overview, subdivision pages and the Phase 1 platform screens.
use crate::api::{self, J, fmt_time, human, new_key};
use crate::app::{Ctx, Route, refresh_me};
use crate::icons::*;
use crate::med1::board::EdBoard;
use crate::med1::common::{ActStatus, ConfirmButton, Info, use_act};
use crate::med1::reference::{CodesHome, ContentRegistry, TraumaReference};
use dioxus::prelude::*;
use mohan_core::schemas::{ITEM_TYPES, TASK_REASON_REQUIRED, task_transitions};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Subdivisions with working screens (some delivered ahead of their catalogue phase).
/// Every Medical section now has working patient screens (ED board, queue, or ward view).
pub const IMPLEMENTED: &[&str] = &[
    "Adm1a", "Adm1b", "Adm1c", "Adm2a", "Adm2b", "Adm3a", "Adm3b", "Adm3c", "Adm3d", "Adm4a", "Adm4b", "Adm4c", "Adm4d", "Edu3d",
    "Med1a", "Med1b", "Med1c", "Med1d", "Med2a", "Med2b", "Med2c", "Med2d",
    "Med3a", "Med3b", "Med3c", "Med3d", "Med4a", "Med4b", "Med4c", "Med4d",
];

fn live(phase: i64, code: &str) -> bool {
    phase <= 1 || IMPLEMENTED.contains(&code)
}

fn phase_label(phase: i64, code: &str) -> String {
    if phase <= 1 {
        "Phase 1 · foundation available".into()
    } else if IMPLEMENTED.contains(&code) {
        format!("Working (partial) · catalogue Phase {phase}, delivered early")
    } else {
        format!("Planned · Phase {phase}")
    }
}

fn greeting() -> &'static str {
    let h: u32 = api::now_ist().format("%H").to_string().parse().unwrap_or(9);
    if h < 12 { "Good morning" } else if h < 17 { "Good afternoon" } else { "Good evening" }
}

// ---------------- Home ----------------
#[component]
fn EdSnapshot() -> Element {
    let ctx = use_context::<Ctx>();
    let mut rows = use_signal(|| None::<Vec<Value>>);
    use_future(move || async move {
        loop {
            if let Ok(r) = api::get("/v1/ed/board").await {
                rows.set(Some(r.arr("episodes")));
            }
            crate::platform::sleep(std::time::Duration::from_secs(20)).await;
        }
    });
    let Some(rows) = rows() else { return rsx! {} };
    let count = |f: &dyn Fn(&Value) -> bool| rows.iter().filter(|r| f(r)).count();
    let tiles = [
        ("Red", count(&|r| r["triageCategory"] == "RED"), "Immediate", "stat-red"),
        ("Yellow", count(&|r| r["triageCategory"] == "YELLOW"), "Within 30 min", "stat-yellow"),
        ("Green", count(&|r| r["triageCategory"] == "GREEN"), "Within 60 min", "stat-green"),
        ("Waiting", count(&|r| r["triageCategory"].is_null()), "Not yet triaged", "stat-none"),
        ("Codes", count(&|r| !r["activeCodeId"].is_null()), "Resuscitation in progress", "stat-alert"),
        ("MTP", count(&|r| r.flag("mtpActive")), "Massive transfusion active", "stat-alert"),
    ];
    rsx! {
        button { class: "card ed-snapshot", aria_label: "Open the emergency board", onclick: move |_| ctx.go(Route::Sub("Med1a".into())),
            div { class: "card-head",
                h3 { span { class: "live-dot", aria_hidden: "true" } "Emergency" }
                span { class: "small muted", {format!("{} patients ", rows.len())} ChevronIcon {} }
            }
            div { class: "stat-row",
                for (label, n, sub, cls) in tiles {
                    div { key: "{label}", class: format!("stat {cls} {}", if n > 0 { "has" } else { "" }), title: "{sub}",
                        strong { "{n}" } span { "{label}" }
                    }
                }
            }
        }
    }
}

#[component]
pub fn Home() -> Element {
    let ctx = use_context::<Ctx>();
    let mut notes = use_signal(Vec::<Value>::new);
    use_future(move || async move {
        if let Ok(r) = api::get("/v1/notifications").await {
            notes.set(r.arr("notifications"));
        }
    });
    let me = ctx.me.read().clone().unwrap_or_default();
    let mine: Vec<Value> = ctx.all_subs().into_iter().filter(|s| s.flag("canView")).collect();
    let first_name = me["user"].str_("displayName").split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    let rings = ctx.rings.read().clone();
    rsx! {
        section {
            div { class: "hero",
                div {
                    p { class: "eyebrow", {me["facility"].str_("code")} }
                    h1 { {format!("{}, {first_name}", greeting())} }
                }
                div { class: "hero-stats",
                    div { strong { {mine.len().to_string()} } span { "Queues" } }
                    div { strong { {IMPLEMENTED.len().to_string()} } span { "Live" } }
                    div { strong { {notes.read().len().to_string()} } span { "Alerts" } }
                }
            }
            Tour {}
            if ctx.has("Med1a:episode.register") {
                button { class: "card quick-arrival", onclick: move |_| ctx.go(Route::Arrival),
                    span { class: "quick-plus", aria_hidden: "true", "+" }
                    span { class: "quick-text",
                        strong { "New Arrival" }
                    }
                    ChevronIcon {}
                }
            }
            if ctx.has("Med1a:board.view") { EdSnapshot {} }
            div { class: "ring-grid",
                for r in rings.iter() {
                    {
                        let code = r.str_("code");
                        let avail = r.arr("divisions").iter().flat_map(|d| d.arr("subdivisions")).filter(|s| s.flag("canView")).count();
                        let c2 = code.clone();
                        rsx! {
                            button { key: "{code}", class: "card ring-card ring-{code}", onclick: move |_| ctx.go(Route::Ring(c2.clone())),
                                div { class: "ring-card-head",
                                    span { class: "ring-chip", RingIcon { code: code.clone() } }
                                    div { h2 { {r.str_("name")} } }
                                }
                                ol {
                                    for d in r.arr("divisions") {
                                        li { key: "{d.str_(\"code\")}", title: d.str_("formalName"), {d.str_("name")} }
                                    }
                                }
                                div { class: "meter", aria_label: "{avail} of 16 queues available", title: "{avail} of 16 queues open to you",
                                    span { style: format!("width: {}%", avail as f64 / 16.0 * 100.0) }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "two-col",
                div { class: "card",
                    h3 { "My Queues" }
                    if mine.is_empty() {
                        p { class: "muted", "None" }
                    } else {
                        ul { class: "link-list queue-list",
                            for s in mine.iter() {
                                {
                                    let sc = s.str_("code");
                                    let s2 = sc.clone();
                                    rsx! { li { key: "{sc}", button { class: "link", title: s.str_("formalName"), onclick: move |_| ctx.go(Route::Sub(s2.clone())), {s.str_("name")} } } }
                                }
                            }
                        }
                    }
                }
                div { class: "card",
                    h3 { "Alerts" }
                    if notes.read().is_empty() {
                        p { class: "muted", "None" }
                    } else {
                        ul { class: "link-list",
                            for n in notes.read().iter().take(8) {
                                li { key: "{n.str_(\"id\")}", span { class: "nav-code", {n.str_("targetCode")} } {n.str_("title")} " " span { class: "muted small", {fmt_time(n.ostr("createdAt").as_deref())} } }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn RingView(code: String) -> Element {
    let ctx = use_context::<Ctx>();
    let Some(ring) = ctx.rings.read().iter().find(|r| r.str_("code") == code).cloned() else { return rsx! {} };
    rsx! {
        section { class: "ring-{code}",
            div { class: "page-head",
                span { class: "ring-chip big-chip", RingIcon { code: code.clone() } }
                div { h1 { {ring.str_("name")} } }
            }
            div { class: "div-grid",
                for d in ring.arr("divisions") {
                    div { key: "{d.str_(\"code\")}", class: "card div-card",
                        div { class: "div-card-head",
                            div { h2 { title: d.str_("formalName"), {d.str_("name")} } }
                        }
                        div { class: "sub-list",
                            for s in d.arr("subdivisions") {
                                {
                                    let sc = s.str_("code");
                                    let is_live = live(s.int("phase"), &sc);
                                    let access = if s.flag("canWork") { ("badge badge-ok", "work") } else if s.flag("canView") { ("badge", "view") } else { ("badge badge-muted", "no access") };
                                    let s2 = sc.clone();
                                    rsx! {
                                        button { key: "{sc}", class: "sub-row", title: s.str_("formalName"), onclick: move |_| ctx.go(Route::Sub(s2.clone())),
                                            span { class: "sub-name", {s.str_("name")} }
                                            span { class: if is_live { "badge badge-ok" } else { "badge badge-muted" },
                                                {if is_live { "Live" } else { "Planned" }} }
                                            if access.1 == "no access" { span { class: access.0, "Locked" } }
                                            ChevronIcon {}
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

/// The section last opened in each department, so the department reopens where you were.
pub static LAST_SECTION: GlobalSignal<HashMap<String, String>> = Signal::global(HashMap::new);

// ---------------- Department (with its sections as tabs) ----------------
#[component]
pub fn SubdivisionView(code: String) -> Element {
    let ctx = use_context::<Ctx>();
    let rings = ctx.rings.read().clone();
    let Some(ring) = rings.iter().find(|r| r.str_("code") == code[..3]).cloned() else { return rsx! {} };
    let Some(div) = ring.arr("divisions").into_iter().find(|d| d.str_("code") == code[..4]) else { return rsx! {} };
    let Some(sub) = div.arr("subdivisions").into_iter().find(|s| s.str_("code") == code) else { return rsx! {} };
    let rc = ring.str_("code");
    let phase = sub.int("phase");
    let is_live = live(phase, &code);
    let has = |p: &str| ctx.has(p);
    let can_view_queue = sub.flag("canView") || has("Adm3c:task.read_all");
    let rc2 = rc.clone();
    let dcode = div.str_("code");
    if LAST_SECTION.peek().get(&dcode) != Some(&code) {
        // Recorded after this render, not during it.
        let c = code.clone();
        spawn(async move {
            LAST_SECTION.write().insert(dcode, c);
        });
    }
    rsx! {
        section { class: "ring-{rc}",
            nav { class: "crumbs", aria_label: "Breadcrumb",
                button { class: "link", onclick: move |_| ctx.go(Route::Ring(rc2.clone())), {ring.str_("name")} }
                ChevronIcon {}
                span { {div.str_("name")} }
                ChevronIcon {}
                span { {sub.str_("name")} }
            }
            div { class: "page-head",
                span { class: "ring-chip big-chip", RingIcon { code: rc.clone() } }
                div {
                    h1 { title: div.str_("formalName"), {div.str_("name")} }
                }
                span { class: if is_live { "badge status-badge badge-ok" } else { "badge status-badge badge-muted" }, title: phase_label(phase, &code), {if is_live { "Live" } else { "Planned" }} }
            }
            div { class: "tabs section-tabs", role: "tablist", aria_label: "Sections",
                for s in div.arr("subdivisions") {
                    {
                        let sc = s.str_("code");
                        let on = sc == code;
                        let s2 = sc.clone();
                        rsx! {
                            button { key: "{sc}", role: "tab", aria_selected: on, class: format!("{} {}", if on { "on" } else { "" }, if s.flag("canView") { "" } else { "dim" }),
                                title: format!("{sc} · {}", s.str_("formalName")), onclick: move |_| ctx.go(Route::Sub(s2.clone())), {s.str_("name")} }
                        }
                    }
                }
            }
            if code == "Med4a" && has("Med4a:lab.work") { crate::orders::LabWorklist {} }
            if code == "Med4b" && has("Med4b:imaging.work") { crate::orders::ImagingWorklist {} }
            if code == "Med3b" && (has("Med3b:theatre.schedule") || can_view_queue) { crate::theatre::TheatreList {} }
            if code.starts_with("Med") && has("Med2a:chart.write") { crate::admin::SectionTodos { key: "todo-{code}", code: code.clone() } }
            if code.starts_with("Med3") && can_view_queue {
                crate::wards::WardView { key: "ward-{code}", code: code.clone() }
            }
            if code.starts_with("Med") && !code.starts_with("Med1") && !code.starts_with("Med3") && can_view_queue {
                crate::placement::UnitPatients { key: "{code}", code: code.clone(), can_register: has("Med1a:episode.register") }
            }
            if code == "Adm4a" && has("Adm4a:item.read") { ItemsScreen { can_create: has("Adm4a:item.create") } }
            if code == "Adm3d" && has("Adm3d:audit.read") { AuditScreen {} }
            if code == "Adm3a" { BreakGlassScreen {} }
            if code == "Med2a" && has("Med2a:radha.read") { crate::radha::RadhaRecords { can_import: has("Med2a:radha.import") } }
            if code == "Adm3a" && has("Adm3a:user.manage") { crate::admin::UsersScreen {} }
            if code == "Adm3a" { ChartLookup {} }
            if code == "Adm3b" && has("Adm3b:fhir.export") { crate::admin::IntegrationsScreen {} }
            if code == "Adm1a" && has("Adm1a:message.send") { crate::admin::RemindersScreen {} }
            if code == "Adm1b" { crate::forms::QuickEntry {} }
            if code == "Adm1c" { crate::admin::StaffScreen {} }
            if code == "Adm2a" && has("Adm2a:bill.manage") { crate::billing::BillsScreen { payments: false } crate::billing::PriceList {} }
            if code == "Adm2b" && has("Adm2b:payment.take") { crate::billing::BillsScreen { payments: true } }
            if code == "Adm4b" && (has("Adm4c:stock.manage") || has("Adm4a:item.read")) { crate::stock::ReorderScreen {} }
            if code == "Adm4c" && (has("Adm4c:stock.manage") || has("Adm4a:item.read") || has("Adm4d:dispense")) { crate::stock::StockScreen {} }
            if code == "Adm4d" && has("Adm4d:dispense") { crate::orders::PharmacyQueue {} }
            if code == "Adm4d" && has("Adm4c:stock.manage") { crate::stock::IssueForm {} }
            if code == "Adm4d" && has("Adm4d:dispense") { crate::stock::ReactionsList {} }
            if code == "Adm3c" && has("Adm3c:outbox.read") { OutboxScreen {} }
            if code == "Med1a" && has("Med1a:board.view") { EdBoard { can_register: has("Med1a:episode.register"), unit: None } }
            if code == "Med1b" && has("Med1a:board.view") { EdBoard { can_register: has("Med1a:episode.register"), unit: Some("Med1b".to_string()) } TraumaReference {} }
            if code == "Med1c" && has("Med1a:board.view") { EdBoard { can_register: has("Med1a:episode.register"), unit: Some("Med1c".to_string()) } }
            if code == "Med1d" && has("Med1a:board.view") { EdBoard { can_register: has("Med1a:episode.register"), unit: Some("Med1d".to_string()) } }
            if code == "Med1d" { CodesHome { can_run: has("Med1d:code.run") } }
            if code == "Edu3d" && has("Edu3d:content.read") { ContentRegistry { can_approve: has("Edu3d:content.approve") } }
            if !IMPLEMENTED.contains(&code.as_str()) && phase > 1 {
                div { class: "card notice",
                    strong { "Coming soon" }
                    Info { text: format!("{code} is scheduled for Phase {phase}. Until then this screen only shows the tasks sent to {code}, so work requested of it is still visible.") }
                }
            }
            if can_view_queue {
                TaskQueue { code: code.clone(), can_work: sub.flag("canWork") }
            } else {
                div { class: "card notice", "No access" }
            }
        }
    }
}

// ---------------- Cross-ring tasks ----------------
#[component]
fn TaskQueue(code: String, can_work: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let mut tasks = use_signal(Vec::<Value>::new);
    let mut err = use_signal(|| None::<String>);
    let mut reasons = use_signal(HashMap::<String, String>::new);
    let code_sig = use_signal(|| code.clone());
    let reload = move || {
        let c = code_sig();
        spawn(async move {
            match api::get(&format!("/v1/tasks?targetCode={c}")).await {
                Ok(r) => {
                    tasks.set(r.arr("tasks"));
                }
                Err(e) => err.set(Some(e.to_string())),
            }
        });
    };
    use_hook(move || reload());
    let workable: Vec<String> = ctx.all_subs().iter().filter(|s| s.flag("canWork")).map(|s| s.str_("code")).collect();
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Tasks" } button { class: "btn", onclick: move |_| reload(), "Refresh" } }
            if let Some(e) = err() { p { class: "alert alert-error", role: "alert", "{e}" } }
            if !workable.is_empty() { NewTaskForm { origins: workable.clone(), on_created: move |_| reload() } }
            table { class: "table",
                thead { tr { th { "Title" } th { "From" } th { "Priority" } th { "Status" } th { "Updated" } th { "Action" } } }
                tbody {
                    if tasks.read().is_empty() { tr { td { colspan: 6, class: "muted", "No tasks." } } }
                    for t in tasks.read().iter().cloned() {
                        {
                            let id = t.str_("id");
                            let status = t.str_("status");
                            let nexts = task_transitions(&status);
                            let version = t.int("version");
                            rsx! {
                                tr { key: "{id}",
                                    td { {t.str_("title")} }
                                    td { class: "code", {t.str_("originCode")} }
                                    td { span { class: "badge prio-{t.str_(\"priority\")}", {t.str_("priority")} } }
                                    td { span { class: "badge st-{status}", {human(&status)} } " " span { class: "muted small", "v{version}" } }
                                    td { class: "small", {fmt_time(t.ostr("updatedAt").as_deref())} }
                                    td {
                                        if can_work && !nexts.is_empty() {
                                            div { class: "actions",
                                                for to in nexts.iter().copied() {
                                                    {
                                                        let id2 = id.clone();
                                                        rsx! {
                                                            button { key: "{to}", class: if ["failed", "cancelled"].contains(&to) { "btn btn-sm btn-danger" } else { "btn btn-sm" },
                                                                onclick: move |_| {
                                                                    let reason = reasons.read().get(&id2).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                                                                    if TASK_REASON_REQUIRED.contains(&to) && reason.is_none() {
                                                                        err.set(Some(format!("Enter a reason before marking the task {to}.")));
                                                                        return;
                                                                    }
                                                                    let id3 = id2.clone();
                                                                    spawn(async move {
                                                                        let mut body = json!({ "to": to, "expectedVersion": version });
                                                                        if let Some(r) = reason { body["reason"] = json!(r); }
                                                                        match api::post(&format!("/v1/tasks/{id3}/transition"), body).await {
                                                                            Ok(_) => err.set(None),
                                                                            Err(e) => err.set(Some(e.to_string())),
                                                                        }
                                                                        reload();
                                                                    });
                                                                },
                                                                {human(to)}
                                                            }
                                                        }
                                                    }
                                                }
                                                {
                                                    let id4 = id.clone();
                                                    let cur = reasons.read().get(&id).cloned().unwrap_or_default();
                                                    rsx! { input { class: "reason", placeholder: "reason (for fail/cancel)", aria_label: "Reason", value: "{cur}",
                                                        oninput: move |e| { reasons.write().insert(id4.clone(), e.value()); } } }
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

fn code_label(ctx: &Ctx) -> String {
    match &*ctx.route.read() {
        Route::Sub(c) => c.clone(),
        _ => String::new(),
    }
}

#[component]
fn NewTaskForm(origins: Vec<String>, on_created: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let target = code_label(&ctx);
    let mut origin = use_signal(|| origins.first().cloned().unwrap_or_default());
    let mut title = use_signal(String::new);
    let mut priority = use_signal(|| "routine".to_string());
    let mut key = use_signal(new_key);
    let act = use_act();
    let t2 = target.clone();
    rsx! {
        div { class: "inline-form",
            label { "From " select { value: "{origin}", onchange: move |e| origin.set(e.value()), for o in origins.iter() { option { key: "{o}", value: "{o}", "{o}" } } } }
            label { class: "grow", "New task " input { value: "{title}", placeholder: "Request work from {target}", oninput: move |e| { title.set(e.value()); } } }
            label { "Priority " select { value: "{priority}", onchange: move |e| priority.set(e.value()), option { "routine" } option { "urgent" } option { "emergency" } } }
            button { class: "btn btn-primary", disabled: act.busy() || title.read().trim().chars().count() < 3,
                onclick: move |_| {
                    let t = t2.clone();
                    spawn(async move {
                        // The same key is reused on retry after a failure, so a lost response cannot create a duplicate.
                        let body = json!({ "originCode": origin(), "targetCode": t, "title": title(), "priority": priority() });
                        if act.run(Some("Task created"), api::post_idem("/v1/tasks", body, &key())).await.is_some() {
                            key.set(new_key());
                            title.set(String::new());
                            on_created.call(());
                        }
                    });
                },
                "Create"
            }
            ActStatus { act }
        }
    }
}

// ---------------- Adm4a item master ----------------
#[component]
fn ItemsScreen(can_create: bool) -> Element {
    let mut items = use_signal(Vec::<Value>::new);
    let mut f = use_signal(|| HashMap::from([("itemType".to_string(), "consumable".to_string())]));
    let mut key = use_signal(new_key);
    let act = use_act();
    let load = move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/items").await {
                items.set(r.arr("items"));
            }
        });
    };
    use_hook(move || load());
    let val = move |k: &str| f.read().get(k).cloned().unwrap_or_default();
    let mut set = move |k: &'static str, v: String| {
        f.write().insert(k.to_string(), v);
        key.set(new_key());
    };
    rsx! {
        div { class: "card",
            h3 { "Items" }
            if can_create {
                div { class: "inline-form",
                    label { "Code " input { value: val("code"), placeholder: "SYR-5ML", oninput: move |e| set("code", e.value()) } }
                    label { class: "grow", "Name " input { value: val("name"), oninput: move |e| set("name", e.value()) } }
                    label { "Type " select { value: val("itemType"), onchange: move |e| set("itemType", e.value()), for t in ITEM_TYPES.iter() { option { key: "{t}", "{t}" } } } }
                    label { "Unit " input { value: val("baseUnit"), placeholder: "ea", size: 6, oninput: move |e| set("baseUnit", e.value()) } }
                    label { "Reorder at " input { value: val("reorderLevel"), inputmode: "decimal", size: 7, oninput: move |e| set("reorderLevel", e.value()) } }
                    button { class: "btn btn-primary", disabled: act.busy(),
                        onclick: move |_| {
                            let body: serde_json::Map<String, Value> = f.read().iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), json!(v))).collect();
                            spawn(async move {
                                if let Some(r) = act.run(None, api::post_idem("/v1/items", Value::Object(body), &key())).await {
                                    let mut ok = act.ok;
                                    ok.set(Some(format!("Saved {}", r.str_("code"))));
                                    key.set(new_key());
                                    f.set(HashMap::from([("itemType".to_string(), "consumable".to_string())]));
                                    load();
                                }
                            });
                        },
                        "Add item"
                    }
                    ActStatus { act }
                }
            }
            table { class: "table",
                thead { tr { th { "Code" } th { "Name" } th { "Type" } th { "Unit" } th { "Reorder" } th { "Status" } } }
                tbody {
                    for i in items.read().iter() {
                        tr { key: "{i.str_(\"id\")}",
                            td { class: "code", {i.str_("code")} } td { {i.str_("name")} } td { {i.str_("itemType")} } td { {i.str_("baseUnit")} }
                            td { {i.ostr("reorderLevel").unwrap_or_else(|| "—".into())} } td { {i.str_("status")} }
                        }
                    }
                }
            }
        }
    }
}

// ---------------- Adm3d audit ----------------
#[component]
fn AuditScreen() -> Element {
    let mut events = use_signal(Vec::<Value>::new);
    let mut verify = use_signal(|| None::<Value>);
    let load = move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/audit?limit=200").await {
                events.set(r.arr("events"));
            }
        });
    };
    use_hook(move || load());
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Audit Trail" }
                div { class: "actions",
                    button { class: "btn", onclick: move |_| { spawn(async move {
                        let v = match api::get("/v1/audit/verify").await { Ok(v) => v, Err(e) => json!({ "ok": false, "error": e.to_string() }) };
                        verify.set(Some(v));
                    }); }, "Verify hash chain" }
                    button { class: "btn", onclick: move |_| load(), "Refresh" }
                }
            }
            if let Some(v) = verify() {
                p { class: if v.flag("ok") { "alert alert-info" } else { "alert alert-error" },
                    {if v.flag("ok") { format!("✓ Chain intact — {} events verified", v.int("checked")) }
                     else { format!("✕ Chain BROKEN at event {} {}", v.ostr("firstBrokenId").unwrap_or_else(|| "?".into()), v.str_("error")) }}
                }
            }
            table { class: "table dense",
                thead { tr { th { "#" } th { "Time" } th { "Actor" } th { "Action" } th { "Resource" } th { "Outcome" } th { "Reason" } } }
                tbody {
                    for e in events.read().iter() {
                        {
                            let bg = !e["breakGlassId"].is_null();
                            let cls = if bg { "row-bg" } else if e["outcome"] == "denied" { "row-denied" } else { "" };
                            let rid: String = e.str_("resourceId").chars().take(13).collect();
                            rsx! {
                                tr { key: "{e.str_(\"id\")}", class: cls,
                                    td { {e.str_("id")} }
                                    td { class: "small", {fmt_time(e.ostr("occurredAt").as_deref())} }
                                    td { {e.ostr("actorName").unwrap_or_else(|| e.str_("actorType"))} }
                                    td { class: "code", {format!("{}{}", e.str_("action"), if bg { " ⚑BG" } else { "" })} }
                                    td { class: "small", {format!("{} {rid}", e.str_("resourceType"))} }
                                    td { span { class: "badge out-{e.str_(\"outcome\")}", {e.str_("outcome")} } }
                                    td { class: "small", {e.ostr("reason").or_else(|| e["details"].ostr("permission")).unwrap_or_default()} }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---------------- Adm3a break-glass ----------------
#[component]
fn BreakGlassScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let mut patient = use_signal(String::new);
    let mut reason = use_signal(String::new);
    let mut minutes = use_signal(|| 30i64);
    let act = use_act();
    let mut grants = use_signal(Vec::<Value>::new);
    let mut review = use_signal(HashMap::<String, (String, String)>::new);
    let can_review = ctx.has("Adm3a:breakglass.review");
    let load = move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/break-glass/reviews").await {
                grants.set(r.arr("grants"));
            }
        });
    };
    use_hook(move || if can_review { load() });
    let valid_ref = !patient.read().is_empty() && patient.read().chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let rev_act = use_act();
    rsx! {
        if ctx.has("Adm3a:breakglass.request") {
            div { class: "card bg-card",
                h3 { "Emergency Access " Info { text: "Break-glass. Use only when a patient needs care now and you lack routine access. Scoped to one patient, max 60 minutes, reviewed afterwards.".to_string() } }
                div { class: "inline-form",
                    label { "Patient ref " input { value: "{patient}", placeholder: "PT-SYN-0001", oninput: move |e| patient.set(e.value()) } }
                    label { "Minutes " input { r#type: "number", min: 5, max: 60, value: "{minutes}", oninput: move |e| minutes.set(e.value().parse().unwrap_or(30)) } }
                    label { class: "grow", "Reason " input { value: "{reason}", oninput: move |e| reason.set(e.value()) } }
                    ConfirmButton {
                        label: "Activate", class: "btn btn-danger", disabled: act.busy() || !valid_ref || reason.read().trim().chars().count() < 10,
                        question: format!("Activate emergency access to {} for {} minutes? This is audited and will be reviewed.", patient(), minutes()),
                        onconfirm: move |_| { spawn(async move {
                            let body = json!({ "patientRef": patient(), "reason": reason(), "minutes": minutes() });
                            if let Some(r) = act.run(None, api::post("/v1/break-glass", body)).await {
                                let mut ok = act.ok;
                                ok.set(Some(format!("Emergency access active until {}", fmt_time(r.ostr("expiresAt").as_deref()))));
                                refresh_me(ctx).await;
                            }
                        }); }
                    }
                    ActStatus { act }
                }
            }
        }
        if can_review {
            div { class: "card",
                div { class: "card-head", h3 { "Reviews" } ActStatus { act: rev_act } }
                table { class: "table",
                    thead { tr { th { "User" } th { "Patient" } th { "Reason" } th { "Granted" } th { "Actions logged" } th { "Review" } } }
                    tbody {
                        for g in grants.read().iter() {
                            {
                                let gid = g.str_("id");
                                let cur = review.read().get(&gid).cloned().unwrap_or_else(|| ("appropriate".into(), String::new()));
                                let (g1, g2, g3) = (gid.clone(), gid.clone(), gid.clone());
                                rsx! {
                                    tr { key: "{gid}",
                                        td { {g.str_("user")} } td { class: "code", {g.str_("patientRef")} } td { class: "small", {g.str_("reason")} }
                                        td { class: "small", {fmt_time(g.ostr("grantedAt").as_deref())} } td { {g.int("auditedActions").to_string()} }
                                        td {
                                            if let Some(o) = g.ostr("reviewOutcome") { span { class: "badge", "{o}" } } else {
                                                div { class: "actions",
                                                    select { aria_label: "Outcome", value: "{cur.0}",
                                                        onchange: move |e| { let mut r = review.write(); let ent = r.entry(g1.clone()).or_insert(("appropriate".into(), String::new())); ent.0 = e.value(); },
                                                        option { "appropriate" } option { "inappropriate" } option { "needs_followup" }
                                                    }
                                                    input { placeholder: "note", aria_label: "Review note", value: "{cur.1}",
                                                        oninput: move |e| { let mut r = review.write(); let ent = r.entry(g2.clone()).or_insert(("appropriate".into(), String::new())); ent.1 = e.value(); } }
                                                    button { class: "btn btn-sm", onclick: move |_| {
                                                        let (o, n) = review.read().get(&g3).cloned().unwrap_or_else(|| ("appropriate".into(), String::new()));
                                                        let id = g3.clone();
                                                        spawn(async move {
                                                            rev_act.run(Some("Review saved"), api::post(&format!("/v1/break-glass/{id}/review"), json!({ "outcome": o, "note": n }))).await;
                                                            load();
                                                        });
                                                    }, "Submit" }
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

#[component]
fn ChartLookup() -> Element {
    let ctx = use_context::<Ctx>();
    let mut pref = use_signal(String::new);
    let mut out = use_signal(|| None::<String>);
    rsx! {
        div { class: "card",
            h3 { "Break-glass check " Info { text: "Tests chart access for a patient reference (for example after a break-glass grant).".to_string() } }
            div { class: "inline-form",
                label { "Patient ref " input { value: "{pref}", placeholder: "PT-SYN-0001", oninput: move |e| pref.set(e.value()) } }
                button { class: "btn", disabled: pref.read().is_empty(), onclick: move |_| { spawn(async move {
                    let r = api::get(&format!("/v1/chart/{}", pref())).await;
                    out.set(Some(match r {
                        Ok(v) => format!("{}{}", v.str_("note"), if v.flag("viaBreakGlass") { " — opened via BREAK-GLASS." } else { "" }),
                        Err(e) => e.to_string(),
                    }));
                    refresh_me(ctx).await;
                }); }, "Open" }
            }
            if let Some(o) = out() { p { class: "alert alert-info", "{o}" } }
        }
    }
}

// ---------------- Adm3c outbox ----------------
#[component]
fn OutboxScreen() -> Element {
    let mut data = use_signal(|| None::<Value>);
    let load = move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/outbox").await {
                data.set(Some(r));
            }
        });
    };
    use_hook(move || load());
    let Some(d) = data() else { return rsx! {} };
    let s = &d["status"];
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Outbox" } button { class: "btn", onclick: move |_| load(), "Refresh" } }
            p {
                {format!("Pending {} · retrying {} · ", s.int("pending"), s.int("retrying"))}
                strong { class: if s.int("deadLettered") > 0 { "text-danger" } else { "" }, {format!("failed {}", s.int("deadLettered"))} }
                {format!(" · oldest pending {}s", s.int("oldestPendingSeconds"))}
            }
            table { class: "table dense",
                thead { tr { th { "Type" } th { "From → To" } th { "Recorded" } th { "Delivered" } th { "Attempts" } th { "Error" } } }
                tbody {
                    for e in d.arr("events") {
                        tr { key: "{e.str_(\"eventId\")}", class: if e["deadLetteredAt"].is_null() { "" } else { "row-denied" },
                            td { class: "code", {e.str_("type")} }
                            td { class: "code", {format!("{} → {}", e.str_("originCode"), e.ostr("targetCode").unwrap_or_else(|| "—".into()))} }
                            td { class: "small", {fmt_time(e.ostr("recordedAt").as_deref())} }
                            td { class: "small", {if !e["publishedAt"].is_null() { fmt_time(e.ostr("publishedAt").as_deref()) } else if !e["deadLetteredAt"].is_null() { "FAILED".into() } else { "pending".into() }} }
                            td { {e.int("attempts").to_string()} }
                            td { class: "small", {e.str_("lastError")} }
                        }
                    }
                }
            }
        }
    }
}

/// First-use tour (features modelled on the OpenMRS onboarding app): five steps, dismissed once per device.
#[component]
fn Tour() -> Element {
    let mut step = use_signal(|| if crate::platform::store_read("tour_done").is_some() { None } else { Some(0usize) });
    const STEPS: &[(&str, &str)] = &[
        ("Arrival", "Press + Arrival once when a patient comes in: name, section and complaint. The visit, queue token, ED episode and fees follow automatically."),
        ("Find patient", "The search box at the top finds by name (even spelt differently), UHID, ABHA or phone. A mistyped UHID is caught by its check digit."),
        ("Patient page", "Tabs hold the chart (vitals, notes, allergies, problems), orders, forms, files and bills. Alerts show on the banner."),
        ("Departments", "Each department on the left is one page; its sections are tabs — lab, radiology, pharmacy, theatre, billing and stores each have their work list there."),
        ("Reports", "Reports shows the hospital's figures and finds groups of patients; Integrations exports FHIR bundles and monthly DHIS2 figures."),
    ];
    let Some(i) = step() else { return rsx! {} };
    let (title, text) = STEPS[i.min(STEPS.len() - 1)];
    let done = move |_| { crate::platform::store_write("tour_done", "1"); step.set(None); };
    rsx! {
        div { class: "card tour", role: "note",
            div { class: "card-head",
                strong { {format!("Quick tour {}/{} · {title}", i + 1, STEPS.len())} }
                button { class: "link small", onclick: done, "Skip" }
            }
            p { "{text}" }
            div { class: "actions",
                if i > 0 { button { class: "btn btn-sm", onclick: move |_| step.set(Some(i - 1)), "Back" } }
                if i + 1 < STEPS.len() { button { class: "btn btn-primary btn-sm", onclick: move |_| step.set(Some(i + 1)), "Next" } }
                else { button { class: "btn btn-primary btn-sm", onclick: move |_| { crate::platform::store_write("tour_done", "1"); step.set(None); }, "Done" } }
            }
        }
    }
}
