//! Registers: the hospital's logbooks, all drawn from one description (mohan_core::registers) — a list with
//! search, a form made from the register's fields, statuses, what is due, history and a printed page.
use crate::api::{self, J, fmt_time, now_ist};
use crate::app::Ctx;
use crate::med1::common::{ActStatus, Info, use_act};
use dioxus::prelude::*;
use serde_json::{Map, Value, json};

/// A register to open when its page next shows (set by "due soon" links): register code.
pub static OPEN_REGISTER: GlobalSignal<Option<String>> = Signal::global(|| None);

fn today() -> String {
    now_ist().format("%Y-%m-%d").to_string()
}

/// "Overdue 3 d", "Today", "In 5 d" or the date, with the badge colour.
fn due_badge(due: &str) -> (String, &'static str) {
    let Ok(d) = chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d") else { return (String::new(), "badge badge-muted") };
    let days = (d - now_ist().date_naive()).num_days();
    match days {
        x if x < 0 => (format!("Overdue {} d", -x), "badge badge-bad"),
        0 => ("Today".into(), "badge badge-warn"),
        x if x <= 14 => (format!("In {x} d"), "badge badge-warn"),
        _ => (crate::print::fmt_day(due), "badge badge-muted"),
    }
}

fn cell(def_field: &Value, data: &Value) -> String {
    let v = &data[def_field.str_("key").as_str()];
    if def_field.str_("kind") == "date" { v.as_str().map(crate::print::fmt_day).unwrap_or_default() } else { mohan_core::registers::show(v) }
}

/// All the registers of some sections (one section, or the four of a division), as small tabs.
#[component]
pub fn Registers(sections: Vec<String>) -> Element {
    let mut defs = use_signal(|| None::<Vec<Value>>);
    let mut active = use_signal(String::new);
    let mut tick = use_signal(|| 0u64);
    // Asked again when the page moves to another section (the same component stays on screen).
    let _load = use_resource(use_reactive!(|(sections,)| async move {
        let _ = tick();
        if sections.iter().all(|s| !mohan_core::registers::REGISTERS.iter().any(|r| r.section == s)) {
            defs.set(Some(vec![]));
            return;
        }
        if let Ok(r) = api::get("/v1/registers").await {
            let mine: Vec<Value> = r.arr("registers").into_iter().filter(|d| sections.contains(&d.str_("section"))).collect();
            let wanted = OPEN_REGISTER.peek().clone().filter(|w| mine.iter().any(|d| d.str_("code") == *w));
            if let Some(w) = wanted {
                active.set(w);
                *OPEN_REGISTER.write() = None;
            } else if !mine.iter().any(|d| d.str_("code") == *active.peek()) {
                active.set(mine.first().map(|d| d.str_("code")).unwrap_or_default());
            }
            defs.set(Some(mine));
        }
    }));
    let Some(list) = defs() else { return rsx! {} };
    if list.is_empty() {
        return rsx! {};
    }
    rsx! {
        if list.len() > 1 {
            div { class: "reg-tabs", role: "tablist", aria_label: "Registers",
                for d in list.iter() {
                    {
                        let code = d.str_("code");
                        let on = code == active();
                        let (due, over) = (d.int("dueSoon"), d.int("overdue"));
                        let c2 = code.clone();
                        rsx! {
                            button { key: "{code}", role: "tab", aria_selected: on, class: if on { "on" } else { "" }, title: d.str_("help"), onclick: move |_| active.set(c2.clone()),
                                {d.str_("name")}
                                if d.int("open") > 0 { span { class: "badge badge-muted", {d.int("open").to_string()} } }
                                if due > 0 { span { class: if over > 0 { "badge badge-bad" } else { "badge badge-warn" }, title: "Due within two weeks or overdue", "{due} due" } }
                            }
                        }
                    }
                }
            }
        }
        if let Some(d) = list.iter().find(|d| d.str_("code") == active()).cloned() {
            RegisterView { key: "{active}", def: d, onchange: move |_| tick += 1 }
        }
    }
}

#[component]
pub fn RegisterView(def: Value, onchange: EventHandler<()>) -> Element {
    let code = def.str_("code");
    let mut rows = use_signal(Vec::<Value>::new);
    let mut show = use_signal(|| "open".to_string());
    let mut q = use_signal(String::new);
    let mut tick = use_signal(|| 0u64);
    // None = the list; Some(Null) = a new entry; Some(entry) = an entry being looked at.
    let mut editing = use_signal(|| None::<Value>);
    let act = use_act();
    let c1 = code.clone();
    let _load = use_resource(move || {
        let code = c1.clone();
        async move {
            let _ = tick();
            let term = q();
            if let Ok(r) = api::get(&format!("/v1/registers/{code}?show={}&q={}", show(), crate::patients::encode(term.trim()))).await {
                rows.set(r.arr("entries"));
            }
        }
    });
    let fields = def.arr("fields");
    let cols: Vec<Value> = fields.iter().filter(|f| f.flag("list")).cloned().collect();
    let (numbered, has_patient, has_due, prints, can_work) = (def.flag("numbered"), def.str_("patient") != "no", !def.arr("due").is_empty(), def.flag("prints"), def.flag("canWork"));
    let open_entry = move |id: String| {
        spawn(async move {
            if let Some(e) = act.run(None, api::get(&format!("/v1/register-entries/{id}"))).await {
                editing.set(Some(e));
            }
        });
    };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { {def.str_("name")} " " Info { text: def.str_("help") } }
                ActStatus { act }
                select { class: "small", value: "{show}", aria_label: "Which entries", onchange: move |e| show.set(e.value()),
                    option { value: "open", selected: show() == "open", "Open" }
                    option { value: "closed", selected: show() == "closed", "Closed" }
                    option { value: "all", selected: show() == "all", "All" }
                }
                input { r#type: "search", class: "reg-search", placeholder: "Search…", value: "{q}", oninput: move |e| q.set(e.value()) }
                if can_work { button { class: "btn btn-primary btn-sm", onclick: move |_| editing.set(Some(Value::Null)), "+ Add" } }
            }
            if let Some(e) = editing() {
                EntryForm { key: "{e.str_(\"id\")}", def: def.clone(), entry: e, patient: None,
                    onclose: move |changed: bool| { editing.set(None); if changed { tick += 1; onchange.call(()); } } }
            }
            table { class: "table dense reg-table",
                thead { tr {
                    if numbered { th { "No." } }
                    if has_patient { th { "Patient" } }
                    for f in cols.iter() { th { key: "{f.str_(\"key\")}", {f.str_("label")} } }
                    if has_due { th { "Due" } }
                    th { "Status" }
                    if prints { th {} }
                } }
                tbody {
                    if rows.read().is_empty() { tr { td { colspan: 12, class: "muted", if show() == "open" { "Nothing open." } else { "Nothing here." } } } }
                    for e in rows.read().iter() {
                        {
                            let id = e.str_("id");
                            let (id2, id3) = (id.clone(), id.clone());
                            let due = e.ostr("dueOn").filter(|_| !e.flag("closed")).map(|d| due_badge(&d));
                            let open_entry = open_entry;
                            rsx! {
                                tr { key: "{id}", class: if e.flag("closed") { "row-dim reg-row" } else { "reg-row" }, tabindex: "0", title: "Open",
                                    onclick: move |_| open_entry(id2.clone()),
                                    if numbered { td { class: "small", {e.str_("number")} } }
                                    if has_patient { td { {e.ostr("patientName").unwrap_or_default()} div { class: "small muted", {e.ostr("patientUhid").unwrap_or_default()} } } }
                                    for f in cols.iter() { td { key: "{f.str_(\"key\")}", {cell(f, &e["data"])} } }
                                    if has_due { td { if let Some((text, cls)) = due { span { class: "{cls}", "{text}" } } } }
                                    td { span { class: if e.flag("closed") { "badge badge-muted" } else { "badge" }, {e.str_("status")} } }
                                    if prints { td { class: "row-actions", crate::print::PrintFetch { kind: "register".to_string(), url: format!("/v1/register-entries/{id3}") } } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The form for one entry, made from the register's fields. `entry` is Null for a new one.
/// `patient`: the patient it is about when opened from a patient's page (id, label).
#[component]
pub fn EntryForm(def: Value, entry: Value, patient: Option<(String, String)>, onclose: EventHandler<bool>) -> Element {
    let is_new = !entry.is_object();
    let fields = def.arr("fields");
    let start: Map<String, Value> = if is_new {
        // A new entry starts with today's date where a date is needed.
        fields.iter().filter(|f| f.str_("kind") == "date" && f.flag("required")).map(|f| (f.str_("key"), json!(today()))).collect()
    } else {
        entry["data"].as_object().cloned().unwrap_or_default()
    };
    let mut vals = use_signal(|| start);
    let statuses: Vec<String> = def.arr("statuses").iter().filter_map(|s| s.as_str().map(String::from)).collect();
    let first_status = statuses.first().cloned().unwrap_or_default();
    let mut status = use_signal(|| if is_new { first_status } else { entry.str_("status") });
    let mut note = use_signal(String::new);
    let fixed = patient.clone();
    let mut picked = use_signal(|| fixed.or_else(|| entry.ostr("patientId").map(|id| (id, format!("{} · {}", entry.str_("patientName"), entry.str_("patientUhid"))))));
    let act = use_act();
    let can_work = if is_new { true } else { entry.flag("canWork") };
    let link = def.str_("patient");
    let code = def.str_("code");
    let prints = def.flag("prints");
    let entry_id = entry.ostr("id");
    let version = entry.int("version");

    let missing: Vec<String> = fields.iter().filter(|f| f.flag("required") && vals.read().get(&f.str_("key")).is_none_or(|v| v.is_null() || v.as_str() == Some(""))).map(|f| f.str_("label")).collect();
    let need_patient = link == "required" && picked.read().is_none();
    let mut set = move |k: String, v: Value| {
        let mut m = vals.write();
        if v.is_null() || v.as_str() == Some("") || v == json!(false) {
            m.remove(&k);
        } else {
            m.insert(k, v);
        }
    };
    let save = move |print: bool| {
        let (code, entry_id) = (code.clone(), entry_id.clone());
        let data = Value::Object(vals.peek().clone());
        let n = note.peek().trim().to_string();
        spawn(async move {
            let saved = match entry_id {
                None => {
                    let mut body = json!({ "data": data, "status": status() });
                    if let Some((pid, _)) = picked.peek().clone() {
                        body["patientId"] = json!(pid);
                    }
                    if !n.is_empty() {
                        body["note"] = json!(n);
                    }
                    act.run(Some("Saved"), api::post(&format!("/v1/registers/{code}"), body)).await
                }
                Some(id) => {
                    let mut body = json!({ "data": data, "status": status(), "version": version });
                    if !n.is_empty() {
                        body["note"] = json!(n);
                    }
                    act.run(Some("Saved"), api::post(&format!("/v1/register-entries/{id}"), body)).await
                }
            };
            if let Some(e) = saved {
                if print {
                    crate::print::print_html(crate::print::render("register", &e));
                }
                onclose.call(true);
            }
        });
    };
    let (save1, save2) = (save.clone(), save);
    rsx! {
        div { class: "reg-form",
            div { class: "card-head",
                strong { if is_new { {format!("New · {}", def.str_("name"))} } else { {format!("{} {}", entry.ostr("number").unwrap_or_default(), entry.str_("title"))} } }
                ActStatus { act }
                button { class: "btn btn-sm", onclick: move |_| onclose.call(false), "Close" }
            }
            if link != "no" {
                div { class: "reg-patient",
                    if let Some((_, label)) = picked() {
                        span { "Patient: " strong { "{label}" } }
                        if is_new && patient.is_none() { button { class: "link small", onclick: move |_| picked.set(None), "Change" } }
                    } else if is_new {
                        crate::patients::PatientPicker { onpick: move |p: Value| picked.set(Some((p.str_("id"), format!("{} · {}", p.str_("label"), p.str_("uhid"))))) }
                        if link == "optional" { span { class: "small muted", "Optional" } }
                    }
                }
            }
            div { class: "form-fields",
                for f in fields.iter() {
                    {
                        let (key, label, kind) = (f.str_("key"), f.str_("label"), f.str_("kind"));
                        let v = vals.read().get(&key).cloned().unwrap_or(Value::Null);
                        let star = if f.flag("required") { " *" } else { "" };
                        let k = key.clone();
                        let cls = if kind == "long" { "form-field wide" } else if kind == "check" { "form-field check" } else { "form-field" };
                        rsx! {
                            label { key: "{key}", class: "{cls}",
                                if kind != "check" { "{label}{star}" }
                                match kind.as_str() {
                                    "long" => rsx! { textarea { rows: 3, disabled: !can_work, value: v.as_str().unwrap_or(""), oninput: move |e| set(k.clone(), json!(e.value())) } },
                                    "number" => rsx! { input { r#type: "number", step: "any", min: "0", disabled: !can_work, value: mohan_core::registers::show(&v),
                                        oninput: move |e| set(k.clone(), e.value().trim().parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| json!(x)).unwrap_or(Value::Null)) } },
                                    "date" => rsx! { input { r#type: "date", disabled: !can_work, value: v.as_str().unwrap_or(""), oninput: move |e| set(k.clone(), json!(e.value())) } },
                                    "choice" => rsx! { select { disabled: !can_work, value: v.as_str().unwrap_or(""), onchange: move |e| set(k.clone(), json!(e.value())),
                                        option { value: "", selected: v.is_null(), "—" }
                                        for o in f.arr("options") { option { key: "{o.as_str().unwrap_or(\"\")}", value: o.as_str().unwrap_or(""), selected: v == o, {o.as_str().unwrap_or("").to_string()} } }
                                    } },
                                    "check" => rsx! { span { input { r#type: "checkbox", disabled: !can_work, checked: v == json!(true), onchange: move |e| set(k.clone(), json!(e.checked())) } " {label}" } },
                                    _ => rsx! { input { disabled: !can_work, value: v.as_str().unwrap_or(""), maxlength: 200, oninput: move |e| set(k.clone(), json!(e.value())) } },
                                }
                            }
                        }
                    }
                }
                label { class: "form-field", "Status"
                    select { disabled: !can_work, value: "{status}", onchange: move |e| status.set(e.value()),
                        for s in statuses.iter() { option { key: "{s}", value: "{s}", selected: status() == *s, "{s}" } }
                    }
                }
                label { class: "form-field wide", "Note"
                    input { disabled: !can_work, value: "{note}", maxlength: 1000, placeholder: "Added to the entry's history", oninput: move |e| note.set(e.value()) }
                }
            }
            if can_work {
                div { class: "confirm-row",
                    button { class: "btn btn-primary btn-sm", disabled: act.busy() || !missing.is_empty() || need_patient, onclick: move |_| save1(false), "Save" }
                    if prints { button { class: "btn btn-sm", disabled: act.busy() || !missing.is_empty() || need_patient, onclick: move |_| save2(true), "Save and print" } }
                    if need_patient { span { class: "small muted", "Choose the patient" } } else if !missing.is_empty() { span { class: "small muted", {format!("Needed: {}", missing.join(", "))} } }
                }
            }
            if !is_new {
                div { class: "small muted reg-history",
                    for h in entry.arr("history") {
                        div { key: "{h.str_(\"at\")}{h.str_(\"kind\")}", {format!("{} · {} · {}{}", fmt_time(h.ostr("at").as_deref()), h.str_("by"),
                            match h.str_("kind").as_str() { "created" => "Made", "changed" => "Changed", "status" => "Status", _ => "Note" },
                            h.ostr("note").map(|n| format!(": {n}")).unwrap_or_default())} }
                    }
                }
            }
        }
    }
}

/// The papers kept about one patient (certificates, consents, claims, diet orders…), on the patient's page.
#[component]
pub fn PatientPapers(id: String, label: String) -> Element {
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    // The register a new paper is being written in, or the entry being looked at.
    let mut adding = use_signal(|| None::<Value>);
    let mut looking = use_signal(|| None::<Value>);
    let act = use_act();
    let pid = id.clone();
    let _load = use_resource(move || {
        let pid = pid.clone();
        async move {
            let _ = tick();
            if let Ok(r) = api::get(&format!("/v1/patients/{pid}/papers")).await {
                data.set(Some(r));
            }
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let regs = d.arr("registers");
    let entries = d.arr("entries");
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Papers " Info { text: "Certificates, consent forms, referral letters, claims, diet orders and other records about this patient. The patient's details are filled in for you.".to_string() } }
                ActStatus { act }
                if !regs.is_empty() {
                    select { class: "small", value: "", aria_label: "New paper", onchange: move |e| {
                        let code = e.value();
                        if let Some(r) = regs.iter().find(|r| r.str_("code") == code) { looking.set(None); adding.set(Some(r.clone())); }
                    },
                        option { value: "", selected: true, "+ New…" }
                        for r in d.arr("registers") { option { key: "{r.str_(\"code\")}", value: r.str_("code"), selected: false, {r.str_("name")} } }
                    }
                }
            }
            if let Some(def) = adding() {
                EntryForm { key: "new-{def.str_(\"code\")}", def: def, entry: Value::Null, patient: Some((id.clone(), label.clone())),
                    onclose: move |changed: bool| { adding.set(None); if changed { tick += 1; } } }
            }
            if let Some(e) = looking() {
                EntryForm { key: "{e.str_(\"id\")}", def: e["registerDef"].clone(), entry: e.clone(), patient: Some((id.clone(), label.clone())),
                    onclose: move |changed: bool| { looking.set(None); if changed { tick += 1; } } }
            }
            table { class: "table dense reg-table",
                thead { tr { th { "Paper" } th { "No." } th { "About" } th { "Made" } th { "Status" } th {} } }
                tbody {
                    if entries.is_empty() { tr { td { colspan: 6, class: "muted", "No papers yet." } } }
                    for e in entries.iter() {
                        {
                            let eid = e.str_("id");
                            let (e2, e3) = (eid.clone(), eid.clone());
                            rsx! {
                                tr { key: "{eid}", class: if e.flag("closed") { "row-dim reg-row" } else { "reg-row" }, title: "Open",
                                    onclick: move |_| { let id = e2.clone(); spawn(async move {
                                        if let Some(full) = act.run(None, api::get(&format!("/v1/register-entries/{id}"))).await { adding.set(None); looking.set(Some(full)); } }); },
                                    td { {e.str_("registerName")} }
                                    td { class: "small", {e.ostr("number").unwrap_or_default()} }
                                    td { {e.str_("title")} }
                                    td { class: "small", {fmt_time(e.ostr("createdAt").as_deref())} div { class: "muted", {e.str_("createdBy")} } }
                                    td { span { class: if e.flag("closed") { "badge badge-muted" } else { "badge" }, {e.str_("status")} } }
                                    td { class: "row-actions", if e.flag("prints") { crate::print::PrintFetch { kind: "register".to_string(), url: format!("/v1/register-entries/{e3}") } } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// On "My work": what falls due within two weeks (services, licences, expiries, follow-ups), soonest first.
#[component]
pub fn DueSoon() -> Element {
    let ctx = use_context::<Ctx>();
    let mut rows = use_signal(Vec::<Value>::new);
    let _load = use_resource(move || async move {
        if let Ok(r) = api::get("/v1/registers/due").await {
            rows.set(r.arr("due"));
        }
    });
    if rows.read().is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "Due soon " Info { text: "Services, renewals, expiries and follow-ups that fall due within two weeks, from the registers you keep.".to_string() } } span { class: "badge", {rows.read().len().to_string()} } }
            div { class: "due-list",
                for e in rows.read().iter().take(12) {
                    {
                        let (text, cls) = due_badge(&e.str_("dueOn"));
                        let (section, code) = (e.str_("section"), e.str_("register"));
                        rsx! {
                            button { key: "{e.str_(\"id\")}", class: "due-item", onclick: move |_| {
                                *OPEN_REGISTER.write() = Some(code.clone());
                                ctx.go(crate::app::Route::Sub(section.clone()));
                            },
                                span { class: "{cls}", "{text}" }
                                strong { {e.str_("title")} }
                                span { class: "small muted", {e.str_("registerName")} }
                            }
                        }
                    }
                }
            }
        }
    }
}
