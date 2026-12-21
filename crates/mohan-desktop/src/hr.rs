//! Staff area (Adm1c): each person's own HR page, the HR office's staff records, leave and attendance.
//! Features modelled on Frappe HRMS; MOHAN's own code. Labels are kept to a word or two — the hover tips explain.
use crate::api::{self, J, human, short_time};
use crate::app::{Ctx, Route};
use crate::journey::Area;
use crate::med1::common::{ActStatus, ConfirmButton, Info, ReasonButton, use_act};
use crate::placement::unit_name;
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::{Value, json};

// ---------------- shared bits ----------------

/// Load a page of data; bump the returned counter to load it again.
pub fn use_page(path: impl Fn() -> String + Copy + 'static) -> (Signal<Option<Value>>, Signal<u64>) {
    let mut data = use_signal(|| None::<Value>);
    let tick = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&path()).await {
            Ok(r) => data.set(Some(r)),
            Err(e) => data.set(Some(json!({ "loadError": e.to_string() }))),
        }
    });
    (data, tick)
}

/// Rupees typed by a person → paise.
pub fn paise(text: &str) -> Option<i64> {
    text.trim().replace(',', "").parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0).map(|x| (x * 100.0).round() as i64)
}

/// Trimmed text, or null when empty.
pub fn opt(s: &str) -> Value {
    let t = s.trim();
    if t.is_empty() { Value::Null } else { json!(t) }
}

/// "23 Dec, 10:30 am"
pub fn when(iso: Option<&str>) -> String {
    iso.and_then(api::parse_iso).map(|t| t.with_timezone(&api::now_ist().timezone()).format("%d %b, %I:%M %P").to_string()).unwrap_or_else(|| "—".into())
}

pub fn days(x: f64) -> String {
    if x.fract() == 0.0 { format!("{}", x as i64) } else { format!("{x:.1}") }
}

pub fn status_class(s: &str) -> &'static str {
    match s {
        "approved" | "paid" | "settled" | "active" | "done" | "reviewed" | "joined" | "accepted" | "resolved" | "attended" | "pass" | "open" => "badge badge-ok",
        "pending" | "notice" | "draft" | "sent" | "planned" | "interview" | "offered" | "self_done" | "looking_into" | "on_hold" | "shortlisted" | "invited" => "badge badge-warn",
        "rejected" | "absent" | "fail" | "left" => "badge badge-bad",
        _ => "badge badge-muted",
    }
}

#[component]
pub fn Status(s: String) -> Element {
    rsx! { span { class: status_class(&s), {human(&s)} } }
}

#[component]
pub fn LoadError(d: Value) -> Element {
    rsx! { div { class: "alert alert-error", {d.str_("loadError")} } }
}

/// Approve, or refuse with a reason.
#[component]
pub fn Decide(path: String, ondone: EventHandler<()>) -> Element {
    let act = use_act();
    let (p1, p2) = (path.clone(), path);
    rsx! {
        span { class: "actions",
            button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                let p = p1.clone();
                spawn(async move { if act.run(None, api::post(&p, json!({ "approve": true }))).await.is_some() { ondone.call(()); } });
            }, "Approve" }
            ReasonButton { label: "Refuse".to_string(), placeholder: "Reason".to_string(), min: 3, onsubmit: move |note: String| {
                let p = p2.clone();
                spawn(async move { if act.run(None, api::post(&p, json!({ "approve": false, "note": note }))).await.is_some() { ondone.call(()); } });
            } }
            ActStatus { act }
        }
    }
}

/// A button that posts and reloads.
#[component]
pub fn PostButton(label: String, path: String, #[props(default)] body: Option<Value>, ondone: EventHandler<Value>, #[props(default)] class: Option<String>, #[props(default)] confirm: Option<String>) -> Element {
    let act = use_act();
    let cls = class.unwrap_or_else(|| "btn btn-sm".into());
    let go = use_callback(move |_: ()| {
        let (p, b) = (path.clone(), body.clone().unwrap_or_else(|| json!({})));
        spawn(async move { if let Some(r) = act.run(None, api::post(&p, b)).await { ondone.call(r); } });
    });
    rsx! {
        if let Some(q) = confirm { ConfirmButton { label: label.clone(), question: q, class: cls.clone(), disabled: act.busy(), onconfirm: move |_| go.call(()) } }
        else { button { class: "{cls}", disabled: act.busy(), onclick: move |_| go.call(()), "{label}" } }
        ActStatus { act }
    }
}

fn go_tab(ctx: &Ctx, tab: &str) {
    ctx.go(Route::Area(Area::Staff, tab.to_string()));
}

// ---------------- Me ----------------

#[component]
pub fn MeScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let (data, mut tick) = use_page(|| "/v1/hr/me".to_string());
    let act = use_act();
    let mut slip = use_signal(|| None::<Value>);
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let e = d["employee"].clone();
    let today = d["today"].clone();
    let mark = today["mark"].clone();
    let (has_in, has_out) = (mark.ostr("inAt").is_some(), mark.ostr("outAt").is_some());
    let check = move |kind: &'static str| {
        spawn(async move { if act.run(Some(if kind == "in" { "Checked in" } else { "Checked out" }), api::post("/v1/hr/checkin", json!({ "kind": kind }))).await.is_some() { tick += 1; } });
    };
    let waiting: Vec<(&str, &str, i64)> = [("leave", "leave", "Leave"), ("attendance", "attendance", "Attendance"), ("shifts", "attendance", "Shifts"), ("claims", "claims", "Claims"), ("advances", "claims", "Advances"), ("travel", "claims", "Travel")]
        .iter()
        .map(|(k, tab, label)| (*tab, *label, d["waiting"].int(k)))
        .filter(|x| x.2 > 0)
        .collect();
    rsx! {
        div { class: "two-col",
            div { class: "card",
                div { class: "card-head",
                    h3 { "Today " Info { text: "Check in when you start and out when you finish. Your attendance for the day follows from the times and your rostered shift.".to_string() } }
                    span { class: "muted", {today.str_("day")} if let Some(s) = today.ostr("shift") { " · " {human(&s)} " shift" } }
                }
                div { class: "actions",
                    button { class: "btn btn-primary", disabled: has_in || act.busy(), onclick: move |_| check("in"), "Check in" }
                    button { class: "btn", disabled: !has_in || act.busy(), onclick: move |_| check("out"), "Check out" }
                    ActStatus { act }
                }
                if has_in {
                    p { class: "small",
                        "In " strong { {short_time(mark.ostr("inAt").as_deref())} }
                        if has_out { " · out " strong { {short_time(mark.ostr("outAt").as_deref())} } }
                        if mark.int("lateMin") > 0 { " · " span { class: "badge badge-warn", {format!("{} min late", mark.int("lateMin"))} } }
                        " · " Status { s: mark.str_("status") }
                    }
                }
                if !waiting.is_empty() {
                    h4 { "To decide" }
                    div { class: "actions",
                        for (tab, label, n) in waiting { button { key: "{label}", class: "btn btn-sm", onclick: move |_| go_tab(&ctx, tab), "{label} " span { class: "badge badge-warn", "{n}" } } }
                    }
                }
            }
            div { class: "card",
                h3 { "My record" }
                if e.is_null() {
                    div { class: "alert alert-info", "No staff record yet. The HR office opens it; leave and payslips start from there." }
                } else {
                    p { strong { {e.str_("employeeNo")} } " · " {e.ostr("designation").unwrap_or_else(|| "No designation".into())}
                        if let Some(u) = e.ostr("unitCode") { " · " {unit_name(&ctx, &u)} } " " Status { s: e.str_("status") } }
                    p { class: "small muted", "Joined " {e.str_("joinedOn")} if let Some(s) = e.ostr("supervisor") { " · reports to " {s} } }
                    div { class: "actions",
                        for b in d.arr("balances").iter().filter(|b| b.num("allowed").unwrap_or(0.0) > 0.0) {
                            span { key: "{b.str_(\"code\")}", class: "stat-chip", title: b.str_("name"), {format!("{} {} left", b.str_("code"), days(b.num("left").unwrap_or(0.0)))} }
                        }
                    }
                }
            }
        }
        if !d.arr("steps").is_empty() {
            div { class: "card",
                h3 { "My checklist" }
                ul { for s in d.arr("steps").iter() { li { key: "{s.str_(\"id\")}", {s.str_("title")} if let Some(o) = s.ostr("ownerCode") { span { class: "small muted", " — " {unit_name(&ctx, &o)} } } } } }
            }
        }
        for i in d.arr("interviews").iter() { InterviewForm { key: "{i.str_(\"id\")}", i: i.clone(), ondone: move |_| tick += 1 } }
        if !d.arr("trainings").is_empty() {
            div { class: "card",
                h3 { "Training ahead" }
                ul { for t in d.arr("trainings").iter() { li { key: "{t.str_(\"id\")}", strong { {t.str_("title")} } " · " {when(t.ostr("startsAt").as_deref())} if let Some(p) = t.ostr("place") { " · " {p} } } } }
            }
        }
        div { class: "two-col",
            div { class: "card",
                h3 { "Payslips" }
                if d.arr("payslips").is_empty() { p { class: "muted", "None yet." } }
                table { class: "table dense",
                    tbody {
                        for s in d.arr("payslips").iter() {
                            { let id = s.str_("id"); rsx! {
                                tr { key: "{id}",
                                    td { {s.str_("month")} } td { class: "r", strong { {rupees(s.int("net"))} } } td { Status { s: s.str_("status") } }
                                    td { button { class: "btn btn-sm", onclick: move |_| { let id = id.clone(); spawn(async move { if let Ok(r) = api::get(&format!("/v1/hr/payslips/{id}")).await { slip.set(Some(r["payslip"].clone())); } }); }, "View" } }
                                }
                            } }
                        }
                    }
                }
                if let Some(s) = slip() { crate::hr_pay::Payslip { s } }
            }
            div {
                TaxDeclaration { fy: d.str_("fy"), current: d["declaration"].clone(), ondone: move |_| tick += 1 }
                Grievances { hr: false }
            }
        }
    }
}

#[component]
fn InterviewForm(i: Value, ondone: EventHandler<()>) -> Element {
    let mut rating = use_signal(|| "4".to_string());
    let mut result = use_signal(|| "pass".to_string());
    let mut text = use_signal(String::new);
    let act = use_act();
    let id = i.str_("id");
    rsx! {
        div { class: "card",
            h3 { "Interview " span { class: "small muted", {format!("{} · {} · {}", i.str_("applicant"), i.str_("opening"), i.str_("round"))} } }
            p { class: "small", {when(i.ostr("at").as_deref())} }
            div { class: "inline-form",
                label { "Rating " select { value: "{rating}", onchange: move |e| rating.set(e.value()), for r in ["1", "2", "3", "4", "5"] { option { key: "{r}", value: "{r}", selected: rating().to_string() == r.to_string(), "{r}" } } } }
                label { "Result " select { value: "{result}", onchange: move |e| result.set(e.value()), for r in ["pass", "hold", "fail"] { option { key: "{r}", value: "{r}", selected: result().to_string() == r.to_string(), {human(r)} } } } }
                input { class: "grow", placeholder: "How it went", value: "{text}", oninput: move |e| text.set(e.value()) }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || text.read().trim().len() < 3, onclick: move |_| {
                    let (id, body) = (id.clone(), json!({ "rating": rating().parse::<i64>().unwrap_or(3), "result": result(), "feedback": text() }));
                    spawn(async move { if act.run(Some("Saved"), api::post(&format!("/v1/hr/interviews/{id}/feedback"), body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn TaxDeclaration(fy: String, current: Value, ondone: EventHandler<()>) -> Element {
    let mut amount = use_signal({ let v = if current.is_null() { String::new() } else { (current.int("amount") / 100).to_string() }; move || v });
    let mut note = use_signal({ let v = current.str_("note"); move || v });
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Tax declaration " Info { text: "The amount you declare as exempt from income tax for the year (insurance, provident fund, rent and so on). It lowers your monthly tax once the accounts office has checked your proofs.".to_string() } }
            div { class: "inline-form",
                span { class: "muted", "{fy}" }
                input { placeholder: "₹", size: 10, inputmode: "decimal", value: "{amount}", oninput: move |e| amount.set(e.value()) }
                input { class: "grow", placeholder: "What it covers", value: "{note}", oninput: move |e| note.set(e.value()) }
                button { class: "btn btn-sm", disabled: act.busy() || paise(&amount()).is_none(), onclick: move |_| {
                    let body = json!({ "fy": fy.clone(), "amount": paise(&amount()).unwrap_or(0), "note": opt(&note()) });
                    spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/tax/declaration", body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            }
            if !current.is_null() { p { class: "small muted", if current.flag("verified") { "Checked by accounts." } else { "Waiting for accounts to check." } } }
        }
    }
}

const GRIEVANCE_KINDS: &[&str] = &["workplace", "conduct", "pay", "safety", "workload", "other"];

/// Grievances: raise one (anyone); the HR office sees and handles them all.
#[component]
pub fn Grievances(hr: bool) -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/grievances".to_string());
    let mut kind = use_signal(|| "workplace".to_string());
    let mut subject = use_signal(String::new);
    let mut text = use_signal(String::new);
    let act = use_act();
    let rows = data().map(|d| d.arr("grievances")).unwrap_or_default();
    rsx! {
        div { class: "card",
            h3 { "Grievances " Info { text: "Raise a concern in confidence. Only you and the HR office see what it says.".to_string() } }
            if !hr {
                div { class: "inline-form",
                    select { value: "{kind}", onchange: move |e| kind.set(e.value()), for k in GRIEVANCE_KINDS { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), {human(k)} } } }
                    input { class: "grow", placeholder: "Subject", value: "{subject}", oninput: move |e| subject.set(e.value()) }
                }
                textarea { class: "wide", rows: 2, placeholder: "What happened", value: "{text}", oninput: move |e| text.set(e.value()) }
                div { class: "actions",
                    button { class: "btn btn-sm", disabled: act.busy() || subject.read().trim().len() < 3 || text.read().trim().len() < 10, onclick: move |_| {
                        let body = json!({ "kind": kind(), "subject": subject(), "description": text() });
                        spawn(async move { if act.run(Some("Sent to the HR office"), api::post("/v1/hr/grievances", body)).await.is_some() { subject.set(String::new()); text.set(String::new()); tick += 1; } });
                    }, "Raise" }
                    ActStatus { act }
                }
            }
            for g in rows.iter() {
                { let id = g.str_("id"); let open = !["resolved", "closed"].contains(&g.str_("status").as_str()); rsx! {
                    div { key: "{id}", class: "edit-details",
                        p { strong { {g.str_("caseNo")} } " · " {g.str_("subject")} " " Status { s: g.str_("status") }
                            if hr { span { class: "small muted", " · " {g.str_("raisedBy")} " · " {human(&g.str_("kind"))} } } }
                        p { class: "small", {g.str_("description")} }
                        if let Some(r) = g.ostr("resolution") { p { class: "small", strong { "Outcome: " } {r} } }
                        if hr && open && !g.flag("mine") {
                            div { class: "actions",
                                if g.str_("status") == "open" { PostButton { label: "Look into".to_string(), path: format!("/v1/hr/grievances/{id}"), body: json!({ "status": "looking_into" }), ondone: move |_| tick += 1 } }
                                ReasonButton { label: "Resolve".to_string(), placeholder: "What was done".to_string(), min: 3, onsubmit: { let id = id.clone(); move |r: String| {
                                    let id = id.clone();
                                    spawn(async move { if api::post(&format!("/v1/hr/grievances/{id}"), json!({ "status": "resolved", "resolution": r })).await.is_ok() { tick += 1; } });
                                } } }
                            }
                        }
                    }
                } }
            }
        }
    }
}

// ---------------- People (HR office) ----------------

#[component]
pub fn PeopleScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let (data, mut tick) = use_page(|| "/v1/hr/people".to_string());
    let mut open = use_signal(|| None::<String>);
    let mut view = use_signal(|| "staff");
    let mut find = use_signal(String::new);
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let needle = find.read().trim().to_lowercase();
    let people: Vec<Value> = d.arr("people").into_iter().filter(|p| needle.is_empty() || format!("{} {} {}", p.str_("displayName"), p.str_("employeeNo"), p.str_("designation")).to_lowercase().contains(&needle)).collect();
    rsx! {
        div { class: "seg",
            button { class: if view() == "staff" { "on" } else { "" }, onclick: move |_| view.set("staff"), "Staff" }
            if d.flag("canHr") { button { class: if view() == "grievances" { "on" } else { "" }, onclick: move |_| view.set("grievances"), "Grievances" } }
        }
        if view() == "grievances" { Grievances { hr: true } } else {
            if let Some(id) = open() { PersonCard { key: "{id}", id: id.clone(), onclose: move |_| { open.set(None); tick += 1; } } }
            div { class: "card",
                div { class: "card-head",
                    h3 { "Staff " span { class: "badge", {people.len().to_string()} } " " Info { text: "Everyone who works here. Open a person to keep their record, history, checklist, documents and skills. A person with no staff number has a login but no staff record yet.".to_string() } }
                    input { placeholder: "Find", value: "{find}", oninput: move |e| find.set(e.value()) }
                }
                table { class: "table dense",
                    thead { tr { th { "Name" } th { "No." } th { "Designation" } th { "Section" } th { "Joined" } th { "Status" } th {} } }
                    tbody {
                        for p in people.iter() {
                            { let id = p.str_("id"); rsx! {
                                tr { key: "{id}",
                                    td { strong { {p.str_("displayName")} } div { class: "small muted", {p.str_("username")} } }
                                    td { {p.str_("employeeNo")} }
                                    td { {p.str_("designation")} if let Some(g) = p.ostr("grade") { span { class: "small muted", " · " {g} } } }
                                    td { {p.ostr("unitCode").map(|u| unit_name(&ctx, &u)).unwrap_or_default()} }
                                    td { {p.str_("joinedOn")} }
                                    td { if let Some(s) = p.ostr("status") { Status { s } } else { span { class: "badge badge-muted", "no record" } }
                                         if p.int("openSteps") > 0 { " " span { class: "badge badge-warn", title: "Open checklist steps", {p.int("openSteps").to_string()} } } }
                                    td { button { class: "btn btn-sm", onclick: move |_| open.set(Some(id.clone())), "Open" } }
                                }
                            } }
                        }
                    }
                }
            }
        }
    }
}

const EMPLOYMENT: &[&str] = &["full_time", "part_time", "contract", "intern", "visiting"];

#[component]
fn PersonCard(id: String, onclose: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let pid = use_signal({ let id = id.clone(); move || id });
    let (data, mut tick) = use_page(move || format!("/v1/hr/people/{}", pid()));
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let e = d["employee"].clone();
    let hr = d.flag("canHr");
    let status = e.str_("status");
    let reload = move |_: Value| tick += 1;
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { {d.str_("displayName")} " " if !e.is_null() { span { class: "small muted", {e.str_("employeeNo")} } " " Status { s: status.clone() } } }
                button { class: "btn btn-sm", onclick: move |_| onclose.call(()), "Close" }
            }
            if hr { RecordForm { key: "{e}", id: id.clone(), e: e.clone(), ondone: move |_| tick += 1 } }
            else if !e.is_null() { p { {e.str_("designation")} " · joined " {e.str_("joinedOn")} } }
            if let Some(pay) = d.get("pay").filter(|x| !x.is_null()) {
                p { class: "small", "Salary: " strong { {rupees(pay.int("basic"))} } " basic · " {pay.str_("structure")} " · from " {pay.str_("fromDay")} " " Info { text: "Set or revise it in Payroll › Set-up.".to_string() } }
            }
            if !e.is_null() {
                div { class: "two-col",
                    div {
                        h4 { "History" }
                        if hr { EventForm { id: id.clone(), ondone: move |_| tick += 1 } }
                        ul { class: "small", for v in d.arr("events").iter() { li { key: "{v.str_(\"id\")}", strong { {v.str_("effectiveOn")} } " · " {v.str_("summary")} } } }
                        h4 { "Leave " Info { text: "This year's days left of each kind. Add compensatory off, pay out earned leave or correct a balance here.".to_string() } }
                        div { class: "actions", for b in d.arr("balances").iter().filter(|b| b.num("allowed").unwrap_or(0.0) != 0.0) {
                            span { key: "{b.str_(\"code\")}", class: "stat-chip", title: b.str_("name"), {format!("{} {} / {}", b.str_("code"), days(b.num("left").unwrap_or(0.0)), days(b.num("allowed").unwrap_or(0.0)))} }
                        } }
                        if hr { AdjustForm { id: id.clone(), types: d.arr("balances"), ondone: move |_| tick += 1 } }
                    }
                    div {
                        h4 { "Checklist" }
                        if d.arr("steps").is_empty() && hr { PostButton { label: "Joining steps".to_string(), path: format!("/v1/hr/people/{id}/checklist"), body: json!({ "kind": "joining" }), ondone: reload } }
                        ul { class: "small",
                            for s in d.arr("steps").iter() {
                                li { key: "{s.str_(\"id\")}",
                                    if s.flag("done") { "✓ " } else { "○ " } {s.str_("title")}
                                    if let Some(o) = s.ostr("ownerCode") { span { class: "muted", " — " {unit_name(&ctx, &o)} } }
                                    if hr && !s.flag("done") { " " PostButton { label: "Done".to_string(), path: format!("/v1/hr/checklist/{}/done", s.str_("id")), ondone: reload } }
                                }
                            }
                        }
                        h4 { "Documents " Info { text: "A register of the papers held for this person and when they run out. The papers themselves stay in the hospital's files.".to_string() } }
                        if hr { DocForm { id: id.clone(), ondone: move |_| tick += 1 } }
                        ul { class: "small",
                            for x in d.arr("documents").iter() {
                                li { key: "{x.str_(\"id\")}", strong { {human(&x.str_("kind"))} } " · " {x.str_("title")}
                                    if let Some(u) = x.ostr("validUntil") { " · until " {u} } if x.flag("expired") { " " span { class: "badge badge-bad", "expired" } }
                                    if hr { " " PostButton { label: "Remove".to_string(), path: format!("/v1/hr/documents/{}/remove", x.str_("id")), ondone: reload } }
                                }
                            }
                        }
                        h4 { "Skills" }
                        SkillForm { id: id.clone(), ondone: move |_| tick += 1 }
                        div { class: "actions", for s in d.arr("skills").iter() { span { key: "{s.str_(\"skill\")}", class: "stat-chip", {format!("{} {}/5", s.str_("skill"), s.int("level"))} } } }
                    }
                }
                if hr { Leaving { id: id.clone(), e: e.clone(), ondone: move |_| tick += 1 } }
            }
        }
    }
}

#[component]
fn RecordForm(id: String, e: Value, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let f = |k: &str| use_signal({ let v = e.str_(k); move || v });
    let mut joined = f("joinedOn");
    let mut confirmed = f("confirmedOn");
    let mut kind = use_signal({ let v = e.ostr("employmentType").unwrap_or_else(|| "full_time".into()); move || v });
    let mut designation = f("designation");
    let mut grade = f("grade");
    let mut unit = f("unitCode");
    let mut gender = f("gender");
    let mut birth = f("birthDate");
    let mut em_name = f("emergencyName");
    let mut em_phone = f("emergencyPhone");
    let mut pay_mode = use_signal({ let v = e.ostr("payMode").unwrap_or_else(|| "bank".into()); move || v });
    let mut bank = f("bankName");
    let mut account = f("bankAccount");
    let act = use_act();
    let new = e.is_null();
    rsx! {
        div { class: "edit-details",
            if new { div { class: "alert alert-info", "No staff record yet. Give the joining date and save: the staff number and this year's leave follow by themselves." } }
            div { class: "inline-form",
                label { "Joined " input { r#type: "date", value: "{joined}", oninput: move |ev| joined.set(ev.value()) } }
                label { "Confirmed " input { r#type: "date", value: "{confirmed}", oninput: move |ev| confirmed.set(ev.value()) } }
                select { value: "{kind}", onchange: move |ev| kind.set(ev.value()), for k in EMPLOYMENT { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), {human(k)} } } }
                input { placeholder: "Designation", value: "{designation}", oninput: move |ev| designation.set(ev.value()) }
                input { placeholder: "Grade", size: 6, value: "{grade}", oninput: move |ev| grade.set(ev.value()) }
                select { value: "{unit}", onchange: move |ev| unit.set(ev.value()),
                    option { value: "", "No section" }
                    for s in ctx.all_subs() { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: unit().to_string() == s.str_("code"), {s.str_("name")} } }
                }
            }
            div { class: "inline-form",
                select { value: "{gender}", onchange: move |ev| gender.set(ev.value()), option { value: "", "Gender" } for g in ["female", "male", "other"] { option { key: "{g}", value: "{g}", selected: gender().to_string() == g.to_string(), {human(g)} } } }
                label { "Born " input { r#type: "date", value: "{birth}", oninput: move |ev| birth.set(ev.value()) } }
                input { placeholder: "Emergency contact", value: "{em_name}", oninput: move |ev| em_name.set(ev.value()) }
                input { placeholder: "Their phone", size: 12, value: "{em_phone}", oninput: move |ev| em_phone.set(ev.value()) }
                select { value: "{pay_mode}", title: "How salary is paid", onchange: move |ev| pay_mode.set(ev.value()), for m in ["bank", "cash", "cheque"] { option { key: "{m}", value: "{m}", selected: pay_mode().to_string() == m.to_string(), {human(m)} } } }
                input { placeholder: "Bank", value: "{bank}", oninput: move |ev| bank.set(ev.value()) }
                input { placeholder: "Account no.", value: "{account}", oninput: move |ev| account.set(ev.value()) }
            }
            div { class: "actions",
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || (new && joined.read().is_empty()), onclick: move |_| {
                    let body = json!({ "joinedOn": opt(&joined()), "confirmedOn": opt(&confirmed()), "employmentType": kind(), "designation": opt(&designation()), "grade": opt(&grade()),
                        "unitCode": opt(&unit()), "gender": opt(&gender()), "birthDate": opt(&birth()), "emergencyName": opt(&em_name()), "emergencyPhone": opt(&em_phone()),
                        "payMode": pay_mode(), "bankName": opt(&bank()), "bankAccount": opt(&account()) });
                    let id = id.clone();
                    spawn(async move { if act.run(Some("Saved"), api::post(&format!("/v1/hr/people/{id}"), body)).await.is_some() { ondone.call(()); } });
                }, if new { "Open record" } else { "Save" } }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn EventForm(id: String, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut kind = use_signal(|| "promotion".to_string());
    let mut on = use_signal(|| api::now_ist().format("%Y-%m-%d").to_string());
    let mut designation = use_signal(String::new);
    let mut grade = use_signal(String::new);
    let mut unit = use_signal(String::new);
    let mut note = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            select { value: "{kind}", onchange: move |e| kind.set(e.value()), for k in ["promotion", "transfer", "confirmed", "note"] { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), {human(k)} } } }
            input { r#type: "date", value: "{on}", oninput: move |e| on.set(e.value()) }
            if kind() == "promotion" {
                input { placeholder: "New designation", value: "{designation}", oninput: move |e| designation.set(e.value()) }
                input { placeholder: "Grade", size: 6, value: "{grade}", oninput: move |e| grade.set(e.value()) }
            }
            if kind() == "transfer" {
                select { value: "{unit}", onchange: move |e| unit.set(e.value()), option { value: "", "To section" } for s in ctx.all_subs() { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: unit().to_string() == s.str_("code"), {s.str_("name")} } } }
            }
            input { class: "grow", placeholder: "Note", value: "{note}", oninput: move |e| note.set(e.value()) }
            button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| {
                let body = json!({ "kind": kind(), "effectiveOn": on(), "summary": opt(&note()), "designation": opt(&designation()), "grade": opt(&grade()), "unitCode": opt(&unit()) });
                let id = id.clone();
                spawn(async move { if act.run(Some("Added"), api::post(&format!("/v1/hr/people/{id}/events"), body)).await.is_some() { note.set(String::new()); ondone.call(()); } });
            }, "Add" }
            ActStatus { act }
        }
    }
}

#[component]
fn AdjustForm(id: String, types: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut kind = use_signal(|| "comp_off".to_string());
    let mut ty = use_signal(|| "CO".to_string());
    let mut n = use_signal(|| "1".to_string());
    let mut note = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            select { value: "{kind}", title: "Comp off: a day earned by working on a day off. Pay out: unused earned leave paid with the month's salary. Correct: put a balance right (use a minus to take days away).",
                onchange: move |e| { let k = e.value(); ty.set(if k == "comp_off" { "CO" } else { "EL" }.to_string()); kind.set(k); },
                option { value: "comp_off", "Comp off" } option { value: "encashment", "Pay out" } option { value: "correction", "Correct" } }
            select { value: "{ty}", onchange: move |e| ty.set(e.value()), for t in types.iter() { option { key: "{t.str_(\"code\")}", value: t.str_("code"), selected: ty().to_string() == t.str_("code"), {t.str_("name")} } } }
            label { "Days " input { size: 4, inputmode: "decimal", value: "{n}", oninput: move |e| n.set(e.value()) } }
            input { class: "grow", placeholder: "Note", value: "{note}", oninput: move |e| note.set(e.value()) }
            button { class: "btn btn-sm", disabled: act.busy() || n.read().trim().parse::<f64>().is_err(), onclick: move |_| {
                let year: i32 = api::now_ist().format("%Y").to_string().parse().unwrap_or(2026);
                let body = json!({ "userId": id.clone(), "leaveType": ty(), "year": year, "days": n().trim().parse::<f64>().unwrap_or(0.0), "kind": kind(), "note": opt(&note()) });
                spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/leave/adjust", body)).await.is_some() { note.set(String::new()); ondone.call(()); } });
            }, "Save" }
            ActStatus { act }
        }
    }
}

#[component]
fn DocForm(id: String, ondone: EventHandler<()>) -> Element {
    let mut kind = use_signal(|| "certificate".to_string());
    let mut title = use_signal(String::new);
    let mut until = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            select { value: "{kind}", onchange: move |e| kind.set(e.value()), for k in ["offer", "contract", "certificate", "registration", "identity", "insurance", "other"] { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), {human(k)} } } }
            input { class: "grow", placeholder: "Document", value: "{title}", oninput: move |e| title.set(e.value()) }
            label { "Until " input { r#type: "date", value: "{until}", oninput: move |e| until.set(e.value()) } }
            button { class: "btn btn-sm", disabled: act.busy() || title.read().trim().len() < 2, onclick: move |_| {
                let (id, body) = (id.clone(), json!({ "kind": kind(), "title": title(), "validUntil": opt(&until()) }));
                spawn(async move { if act.run(None, api::post(&format!("/v1/hr/people/{id}/documents"), body)).await.is_some() { title.set(String::new()); ondone.call(()); } });
            }, "Add" }
            ActStatus { act }
        }
    }
}

#[component]
fn SkillForm(id: String, ondone: EventHandler<()>) -> Element {
    let mut skill = use_signal(String::new);
    let mut level = use_signal(|| "3".to_string());
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            input { placeholder: "Skill", value: "{skill}", oninput: move |e| skill.set(e.value()) }
            select { value: "{level}", title: "1 learning … 5 teaches others; 0 removes the skill", onchange: move |e| level.set(e.value()), for l in ["0", "1", "2", "3", "4", "5"] { option { key: "{l}", value: "{l}", selected: level().to_string() == l.to_string(), "{l}" } } }
            button { class: "btn btn-sm", disabled: act.busy() || skill.read().trim().len() < 2, onclick: move |_| {
                let (id, body) = (id.clone(), json!({ "skill": skill(), "level": level().parse::<i64>().unwrap_or(3) }));
                spawn(async move { if act.run(None, api::post(&format!("/v1/hr/people/{id}/skills"), body)).await.is_some() { skill.set(String::new()); ondone.call(()); } });
            }, "Rate" }
            ActStatus { act }
        }
    }
}

#[component]
fn Leaving(id: String, e: Value, ondone: EventHandler<()>) -> Element {
    let mut last = use_signal(String::new);
    let mut reason = use_signal(String::new);
    let mut force = use_signal(|| false);
    let act = use_act();
    let status = e.str_("status");
    let (id1, id2, id3) = (id.clone(), id.clone(), id);
    rsx! {
        h4 { "Leaving " Info { text: "Recording the last day starts the notice period and sends the leaving steps to the sections concerned. Closing the record switches the person's login off; accounts then works out the final settlement in Payroll.".to_string() } }
        if status == "active" {
            div { class: "inline-form",
                label { "Last day " input { r#type: "date", value: "{last}", oninput: move |ev| last.set(ev.value()) } }
                input { class: "grow", placeholder: "Reason", value: "{reason}", oninput: move |ev| reason.set(ev.value()) }
                button { class: "btn btn-sm", disabled: act.busy() || last.read().is_empty() || reason.read().trim().len() < 3, onclick: move |_| {
                    let (id, body) = (id1.clone(), json!({ "lastDay": last(), "reason": reason() }));
                    spawn(async move { if act.run(Some("Recorded"), api::post(&format!("/v1/hr/people/{id}/exit"), body)).await.is_some() { ondone.call(()); } });
                }, "Record" }
                ActStatus { act }
            }
        } else if status == "notice" {
            p { "Last day " strong { {e.str_("lastDay")} } " · " {e.str_("exitReason")} }
            div { class: "actions",
                button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| {
                    let id = id2.clone();
                    spawn(async move { if act.run(Some("Withdrawn"), api::post(&format!("/v1/hr/people/{id}/exit/withdraw"), json!({}))).await.is_some() { ondone.call(()); } });
                }, "Withdraw" }
                label { class: "check", input { r#type: "checkbox", checked: force(), onchange: move |ev| force.set(ev.checked()) } " with open steps" }
                ConfirmButton { label: "Close record".to_string(), question: "Close the record and switch the login off?".to_string(), class: "btn btn-sm".to_string(), onconfirm: move |_| {
                    let (id, body) = (id3.clone(), json!({ "force": force() }));
                    spawn(async move { if act.run(Some("Closed"), api::post(&format!("/v1/hr/people/{id}/exit/complete"), body)).await.is_some() { ondone.call(()); } });
                } }
                ActStatus { act }
            }
        } else {
            p { class: "muted", "Left on " {e.str_("lastDay")} " · " {e.str_("exitReason")} }
        }
    }
}

// ---------------- Leave ----------------

#[component]
pub fn LeaveScreen() -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/leave".to_string());
    let mut view = use_signal(|| "mine");
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let hr = d.flag("canHr");
    let waiting = d.arr("toDecide");
    let seg = |k: &'static str, label: String| rsx! { button { class: if view() == k { "on" } else { "" }, onclick: move |_| view.set(k), {label} } };
    rsx! {
        div { class: "seg",
            {seg("mine", "Mine".into())}
            if !waiting.is_empty() || hr { {seg("decide", if waiting.is_empty() { "Decide".to_string() } else { format!("Decide {}", waiting.len()) })} }
            if hr { {seg("all", "Everyone".into())} {seg("setup", "Set-up".into())} }
        }
        if view() == "mine" {
            div { class: "card",
                h3 { "My leave " Info { text: "Days are counted on your working days only: rostered days off, hospital holidays and Sundays are left out. The days you ask for are held until the request is decided.".to_string() } }
                if !d.flag("hasRecord") { div { class: "alert alert-info", "You have no staff record yet, so leave cannot be counted. Ask the HR office to open it." } }
                div { class: "actions", for b in d.arr("balances").iter().filter(|b| b.num("allowed").unwrap_or(0.0) != 0.0 || !b.flag("needsBalance")) {
                    span { key: "{b.str_(\"code\")}", class: "stat-chip", title: b.str_("name"),
                        if b.flag("needsBalance") { {format!("{} {} left of {}", b.str_("code"), days(b.num("left").unwrap_or(0.0)), days(b.num("allowed").unwrap_or(0.0)))} } else { {format!("{} · no limit", b.str_("code"))} } }
                } }
                ApplyForm { types: d.arr("types"), people: vec![], ondone: move |_| tick += 1 }
                RequestTable { rows: d.arr("mine"), mine: true, ondone: move |_| tick += 1 }
            }
            div { class: "two-col",
                div { class: "card", h3 { "Holidays " span { class: "small muted", {d.int("year").to_string()} } }
                    if d.arr("holidays").is_empty() { p { class: "muted", "None entered yet." } }
                    ul { class: "small", for h in d.arr("holidays").iter() { li { key: "{h.str_(\"day\")}", strong { {h.str_("day")} } " · " {h.str_("name")} } } } }
                if !d.arr("blocks").is_empty() {
                    div { class: "card", h3 { "Busy dates " Info { text: "On these dates leave goes through the HR office.".to_string() } }
                        ul { class: "small", for b in d.arr("blocks").iter() { li { key: "{b.str_(\"id\")}", {format!("{} to {} · {}", b.str_("fromDay"), b.str_("toDay"), b.str_("reason"))} } } } }
                }
            }
        }
        if view() == "decide" {
            div { class: "card", h3 { "To decide" }
                if waiting.is_empty() { p { class: "muted", "Nothing is waiting." } }
                RequestTable { rows: waiting.clone(), mine: false, ondone: move |_| tick += 1 }
            }
        }
        if view() == "all" { LeaveEveryone { types: d.arr("types") } }
        if view() == "setup" { LeaveSetup { d: d.clone(), ondone: move |_| tick += 1 } }
    }
}

#[component]
fn ApplyForm(types: Vec<Value>, people: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut ty = use_signal(|| "CL".to_string());
    let mut from = use_signal(String::new);
    let mut to = use_signal(String::new);
    let mut half = use_signal(|| false);
    let mut reason = use_signal(String::new);
    let mut who = use_signal(String::new);
    let act = use_act();
    let need_who = !people.is_empty();
    rsx! {
        div { class: "inline-form",
            if need_who { select { value: "{who}", onchange: move |e| who.set(e.value()), option { value: "", "Who" } for p in people.iter() { option { key: "{p.str_(\"userId\")}", value: p.str_("userId"), selected: who().to_string() == p.str_("userId"), {p.str_("name")} } } } }
            select { value: "{ty}", onchange: move |e| ty.set(e.value()), for t in types.iter().filter(|t| t.flag("active")) { option { key: "{t.str_(\"code\")}", value: t.str_("code"), selected: ty().to_string() == t.str_("code"), {t.str_("name")} } } }
            label { "From " input { r#type: "date", value: "{from}", oninput: move |e| { let v = e.value(); if to.read().is_empty() || *to.read() < v { to.set(v.clone()); } from.set(v); } } }
            label { "To " input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) } }
            label { class: "check", input { r#type: "checkbox", checked: half(), disabled: from() != to(), onchange: move |e| half.set(e.checked()) } " half day" }
            input { class: "grow", placeholder: "Reason", value: "{reason}", oninput: move |e| reason.set(e.value()) }
            button { class: "btn btn-primary btn-sm", disabled: act.busy() || from.read().is_empty() || to.read().is_empty() || (need_who && who.read().is_empty()), onclick: move |_| {
                let body = json!({ "leaveType": ty(), "fromDay": from(), "toDay": to(), "halfDay": half() && from() == to(), "reason": opt(&reason()), "userId": opt(&who()) });
                spawn(async move {
                    if let Some(r) = act.run(None, api::post("/v1/hr/leave/requests", body)).await {
                        let mut ok = act.ok;
                        ok.set(Some(format!("Asked for {} day(s)", days(r.num("days").unwrap_or(0.0)))));
                        from.set(String::new()); to.set(String::new()); reason.set(String::new());
                        ondone.call(());
                    }
                });
            }, if need_who { "Enter" } else { "Ask" } }
            ActStatus { act }
        }
    }
}

#[component]
fn RequestTable(rows: Vec<Value>, mine: bool, ondone: EventHandler<()>) -> Element {
    if rows.is_empty() {
        return rsx! {};
    }
    rsx! {
        table { class: "table dense",
            thead { tr { if !mine { th { "Who" } } th { "Leave" } th { "Dates" } th { class: "r", "Days" } th { "Reason" } th { "Status" } th {} } }
            tbody {
                for r in rows.iter() {
                    { let id = r.str_("id"); let st = r.str_("status"); rsx! {
                        tr { key: "{id}",
                            if !mine { td { strong { {r.str_("name")} } } }
                            td { {r.str_("typeName")} }
                            td { {r.str_("fromDay")} if r.str_("toDay") != r.str_("fromDay") { " → " {r.str_("toDay")} } if r.flag("halfDay") { " (half)" } }
                            td { class: "r", {days(r.num("days").unwrap_or(0.0))} }
                            td { class: "small", {r.str_("reason")} if let Some(n) = r.ostr("decisionNote") { div { class: "muted", {n} } } }
                            td { Status { s: st.clone() } }
                            td {
                                if !mine && st == "pending" { Decide { path: format!("/v1/hr/leave/requests/{id}/decide"), ondone: move |_| ondone.call(()) } }
                                if mine && (st == "pending" || st == "approved") { PostButton { label: "Cancel".to_string(), path: format!("/v1/hr/leave/requests/{id}/cancel"), confirm: "Cancel this leave?".to_string(), ondone: move |_| ondone.call(()) } }
                            }
                        }
                    } }
                }
            }
        }
    }
}

#[component]
fn LeaveEveryone(types: Vec<Value>) -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/leave/balances".to_string());
    let act = use_act();
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let year = d.int("year");
    let cols: Vec<Value> = types.iter().filter(|t| t.flag("active") && t.flag("needsBalance")).cloned().collect();
    let give = move |y: i64| spawn(async move {
        if let Some(r) = act.run(None, api::post("/v1/hr/leave/allocate", json!({ "year": y }))).await {
            let mut ok = act.ok;
            ok.set(Some(format!("{} entries for {} people", r.int("entries"), r.int("people"))));
            tick += 1;
        }
    });
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Everyone's leave " span { class: "small muted", "{year}" } " " Info { text: "Days left / days allowed. Each person gets the year's allowance by themselves the first time it is needed; the buttons give it to everyone at once and carry forward last year's unused earned leave.".to_string() } }
                div { class: "actions",
                    button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| { give(year); }, "Give {year}" }
                    button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| { give(year + 1); }, {format!("Give {}", year + 1)} }
                    ActStatus { act }
                }
            }
            h4 { "Enter for someone" }
            ApplyForm { types: types.clone(), people: d.arr("people"), ondone: move |_| tick += 1 }
            table { class: "table dense",
                thead { tr { th { "Name" } for t in cols.iter() { th { key: "{t.str_(\"code\")}", class: "r", title: t.str_("name"), {t.str_("code")} } } } }
                tbody {
                    for p in d.arr("people").iter() {
                        tr { key: "{p.str_(\"userId\")}",
                            td { {p.str_("name")} }
                            for t in cols.iter() {
                                { let b = &p["types"][t.str_("code")]; rsx! { td { key: "{t.str_(\"code\")}", class: "r", {format!("{} / {}", days(b.num("left").unwrap_or(0.0)), days(b.num("allowed").unwrap_or(0.0)))} } } }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn LeaveSetup(d: Value, ondone: EventHandler<()>) -> Element {
    let mut code = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut per_year = use_signal(|| "0".to_string());
    let mut carry = use_signal(|| "0".to_string());
    let mut at_once = use_signal(String::new);
    let mut paid = use_signal(|| true);
    let mut needs = use_signal(|| true);
    let mut cash = use_signal(|| false);
    let mut active = use_signal(|| true);
    let mut hday = use_signal(String::new);
    let mut hname = use_signal(String::new);
    let mut bfrom = use_signal(String::new);
    let mut bto = use_signal(String::new);
    let mut breason = use_signal(String::new);
    let act = use_act();
    let num = |s: Signal<String>| s.read().trim().parse::<f64>().ok();
    rsx! {
        div { class: "card",
            h3 { "Leave types " Info { text: "The allowances shown at the start are examples. Change them to the hospital's own rules: click a type to load it into the form, change it and save.".to_string() } }
            div { class: "inline-form",
                input { placeholder: "Code", size: 5, value: "{code}", oninput: move |e| code.set(e.value().to_uppercase()) }
                input { placeholder: "Name", value: "{name}", oninput: move |e| name.set(e.value()) }
                label { "Days a year " input { size: 4, value: "{per_year}", oninput: move |e| per_year.set(e.value()) } }
                label { title: "Unused days that move to the next year", "Carry " input { size: 4, value: "{carry}", oninput: move |e| carry.set(e.value()) } }
                label { title: "Most days in one request (empty = no limit)", "At once " input { size: 4, value: "{at_once}", oninput: move |e| at_once.set(e.value()) } }
                label { class: "check", input { r#type: "checkbox", checked: paid(), onchange: move |e| paid.set(e.checked()) } " paid" }
                label { class: "check", title: "Needs days in the balance", input { r#type: "checkbox", checked: needs(), onchange: move |e| needs.set(e.checked()) } " balance" }
                label { class: "check", title: "Unused days can be paid out", input { r#type: "checkbox", checked: cash(), onchange: move |e| cash.set(e.checked()) } " pay out" }
                label { class: "check", input { r#type: "checkbox", checked: active(), onchange: move |e| active.set(e.checked()) } " in use" }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || code.read().len() < 2 || name.read().trim().len() < 3, onclick: move |_| {
                    let body = json!({ "code": code(), "name": name(), "daysPerYear": num(per_year).unwrap_or(0.0), "paid": paid(), "needsBalance": needs(), "carryMax": num(carry).unwrap_or(0.0),
                        "encashable": cash(), "maxAtOnce": num(at_once), "active": active() });
                    spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/leave/types", body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            }
            table { class: "table dense",
                thead { tr { th { "Code" } th { "Name" } th { class: "r", "A year" } th { class: "r", "Carry" } th { class: "r", "At once" } th { "Rules" } } }
                tbody {
                    for t in d.arr("types").iter() {
                        { let tv = t.clone(); rsx! {
                            tr { key: "{t.str_(\"code\")}", style: "cursor:pointer", onclick: move |_| {
                                    code.set(tv.str_("code")); name.set(tv.str_("name")); per_year.set(days(tv.num("daysPerYear").unwrap_or(0.0))); carry.set(days(tv.num("carryMax").unwrap_or(0.0)));
                                    at_once.set(tv.num("maxAtOnce").map(days).unwrap_or_default()); paid.set(tv.flag("paid")); needs.set(tv.flag("needsBalance")); cash.set(tv.flag("encashable")); active.set(tv.flag("active"));
                                },
                                td { strong { {t.str_("code")} } } td { {t.str_("name")} if !t.flag("active") { " " span { class: "badge badge-muted", "not used" } } }
                                td { class: "r", {days(t.num("daysPerYear").unwrap_or(0.0))} } td { class: "r", {days(t.num("carryMax").unwrap_or(0.0))} } td { class: "r", {t.num("maxAtOnce").map(days).unwrap_or_default()} }
                                td { class: "small", {[(!t.flag("paid")).then_some("unpaid"), (!t.flag("needsBalance")).then_some("no balance needed"), t.flag("encashable").then_some("can be paid out")].into_iter().flatten().collect::<Vec<_>>().join(" · ")} }
                            }
                        } }
                    }
                }
            }
        }
        div { class: "two-col",
            div { class: "card",
                h3 { "Holidays" }
                div { class: "inline-form",
                    input { r#type: "date", value: "{hday}", oninput: move |e| hday.set(e.value()) }
                    input { class: "grow", placeholder: "Holiday", value: "{hname}", oninput: move |e| hname.set(e.value()) }
                    button { class: "btn btn-sm", disabled: hday.read().is_empty() || hname.read().trim().len() < 2, onclick: move |_| {
                        let body = json!({ "day": hday(), "name": hname() });
                        spawn(async move { if api::post("/v1/hr/holidays", body).await.is_ok() { hname.set(String::new()); ondone.call(()); } });
                    }, "Add" }
                }
                ul { class: "small", for h in d.arr("holidays").iter() {
                    li { key: "{h.str_(\"day\")}", strong { {h.str_("day")} } " · " {h.str_("name")} " "
                        PostButton { label: "Remove".to_string(), path: "/v1/hr/holidays/remove".to_string(), body: json!({ "day": h.str_("day") }), ondone: move |_| ondone.call(()) } }
                } }
            }
            div { class: "card",
                h3 { "Busy dates " Info { text: "Dates when leave is granted only by the HR office — festival rush, audits, accreditation visits.".to_string() } }
                div { class: "inline-form",
                    input { r#type: "date", value: "{bfrom}", oninput: move |e| bfrom.set(e.value()) }
                    input { r#type: "date", value: "{bto}", oninput: move |e| bto.set(e.value()) }
                    input { class: "grow", placeholder: "Why", value: "{breason}", oninput: move |e| breason.set(e.value()) }
                    button { class: "btn btn-sm", disabled: bfrom.read().is_empty() || bto.read().is_empty() || breason.read().trim().len() < 3, onclick: move |_| {
                        let body = json!({ "fromDay": bfrom(), "toDay": bto(), "reason": breason() });
                        spawn(async move { if api::post("/v1/hr/leave/blocks", body).await.is_ok() { breason.set(String::new()); ondone.call(()); } });
                    }, "Add" }
                }
                ul { class: "small", for b in d.arr("blocks").iter() {
                    li { key: "{b.str_(\"id\")}", {format!("{} to {} · {} ", b.str_("fromDay"), b.str_("toDay"), b.str_("reason"))}
                        PostButton { label: "Remove".to_string(), path: format!("/v1/hr/leave/blocks/{}/remove", b.str_("id")), ondone: move |_| ondone.call(()) } }
                } }
            }
        }
    }
}

// ---------------- Attendance ----------------

const CODES: &[(&str, &str)] = &[("P", "present"), ("D", "on duty"), ("H", "half day"), ("A", "absent"), ("L", "leave"), ("U", "unpaid leave"), ("HL", "half day + half leave"),
    ("HU", "half day + half unpaid"), ("O", "day off"), ("F", "holiday"), ("N", "no mark")];

#[component]
pub fn AttendanceScreen() -> Element {
    let mut month = use_signal(|| api::now_ist().format("%Y-%m").to_string());
    let (data, mut tick) = use_page(move || format!("/v1/hr/attendance?month={}", month()));
    let mut view = use_signal(|| "sheet");
    let mut pick = use_signal(|| None::<(String, String, String)>);
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let hr = d.flag("canHr");
    let n = d.int("days") as usize;
    let today = d.str_("today");
    let waiting = d.arr("toDecide");
    let mut step = move |by: i32| {
        if let Some((first, _)) = mohan_core::hr::month_bounds(&month()) {
            let next = if by > 0 { first + chrono::Duration::days(32) } else { first - chrono::Duration::days(1) };
            month.set(mohan_core::hr::month_of(next));
        }
    };
    let seg = |k: &'static str, label: String| rsx! { button { class: if view() == k { "on" } else { "" }, onclick: move |_| view.set(k), {label} } };
    rsx! {
        div { class: "seg", {seg("sheet", "Sheet".into())} {seg("requests", if waiting.is_empty() { "Requests".to_string() } else { format!("Requests {}", waiting.len()) })} {seg("shifts", "Shifts".into())} }
        if view() == "sheet" {
            div { class: "card",
                div { class: "card-head",
                    h3 { "Attendance " Info { text: "Nobody fills this in day by day. Approved leave, the roster, holidays and work travel appear by themselves; check-ins add the present marks; the HR office can set any day by hand (click a cell). Payroll reads this sheet.".to_string() } }
                    div { class: "actions", button { class: "btn btn-sm", onclick: move |_| step(-1), "◀" } strong { {d.str_("month")} } button { class: "btn btn-sm", onclick: move |_| step(1), "▶" } }
                }
                if let Some((uid, name, day)) = pick() { MarkForm { key: "{uid}{day}", uid, name, day, ondone: move |_| { pick.set(None); tick += 1; } } }
                div { style: "overflow-x:auto",
                    table { class: "table dense att",
                        thead { tr { th { "Name" } for i in 1..=n { th { key: "{i}", class: "day", "{i}" } } th { class: "r", title: "Days present", "P" } th { class: "r", title: "Days of leave", "L" } th { class: "r", title: "Days without pay", "No pay" } th { class: "r", title: "Days late", "Late" } } }
                        tbody {
                            for p in d.arr("people").iter() {
                                { let t = &p["totals"]; rsx! {
                                    tr { key: "{p.str_(\"userId\")}",
                                        td { style: "white-space:nowrap", {p.str_("name")} }
                                        for (i, c) in p.arr("codes").iter().enumerate() {
                                            { let code = c.as_str().unwrap_or("").to_string();
                                              let day = format!("{}-{:02}", d.str_("month"), i + 1);
                                              let (uid, name, d2) = (p.str_("userId"), p.str_("name"), day.clone());
                                              let tip = CODES.iter().find(|(k, _)| *k == code).map(|(_, v)| *v).unwrap_or("");
                                              rsx! { td { key: "{i}", class: format!("day c-{code}{}", if day == today { " today" } else { "" }), title: "{tip}",
                                                  onclick: move |_| if hr && d2 <= today_of() { pick.set(Some((uid.clone(), name.clone(), d2.clone()))) },
                                                  {if code == "-" { "".to_string() } else { code.clone() }} } } }
                                        }
                                        td { class: "r", {days(t.num("present").unwrap_or(0.0))} } td { class: "r", {days(t.num("leave").unwrap_or(0.0))} }
                                        td { class: "r", if t.num("unpaid").unwrap_or(0.0) > 0.0 { strong { class: "text-danger", {days(t.num("unpaid").unwrap_or(0.0))} } } }
                                        td { class: "r", {p.int("lateDays").to_string()} }
                                    }
                                } }
                            }
                        }
                    }
                }
                p { class: "small muted", {CODES.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(" · ")}
                    if !d.flag("unmarkedAbsent") { " — days with no mark are paid." } else { " — days with no mark count as absent." } }
            }
        }
        if view() == "requests" { Corrections { d: d.clone(), ondone: move |_| tick += 1 } }
        if view() == "shifts" { Shifts {} }
    }
}

fn today_of() -> String {
    api::now_ist().format("%Y-%m-%d").to_string()
}

#[component]
fn MarkForm(uid: String, name: String, day: String, ondone: EventHandler<()>) -> Element {
    let mut status = use_signal(|| "present".to_string());
    let mut note = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form edit-details",
            strong { "{name} · {day}" }
            select { value: "{status}", onchange: move |e| status.set(e.value()), for s in ["present", "half_day", "absent", "on_duty", "clear"] { option { key: "{s}", value: "{s}", selected: status().to_string() == s.to_string(), {human(s)} } } }
            input { class: "grow", placeholder: "Note", value: "{note}", oninput: move |e| note.set(e.value()) }
            button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                let body = json!({ "userId": uid.clone(), "day": day.clone(), "status": status(), "note": opt(&note()) });
                spawn(async move { if act.run(None, api::post("/v1/hr/attendance/mark", body)).await.is_some() { ondone.call(()); } });
            }, "Mark" }
            button { class: "btn btn-sm", onclick: move |_| ondone.call(()), "Cancel" }
            ActStatus { act }
        }
    }
}

#[component]
fn Corrections(d: Value, ondone: EventHandler<()>) -> Element {
    let mut day = use_signal(String::new);
    let mut wanted = use_signal(|| "present".to_string());
    let mut reason = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Put a day right " Info { text: "Forgot to check in, or worked somewhere else? Ask for the day to be marked. Your supervisor or the HR office decides.".to_string() } }
            div { class: "inline-form",
                input { r#type: "date", value: "{day}", oninput: move |e| day.set(e.value()) }
                select { value: "{wanted}", onchange: move |e| wanted.set(e.value()), for s in ["present", "half_day", "on_duty"] { option { key: "{s}", value: "{s}", selected: wanted().to_string() == s.to_string(), {human(s)} } } }
                input { class: "grow", placeholder: "Reason", value: "{reason}", oninput: move |e| reason.set(e.value()) }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || day.read().is_empty() || reason.read().trim().len() < 3, onclick: move |_| {
                    let body = json!({ "day": day(), "wanted": wanted(), "reason": reason() });
                    spawn(async move { if act.run(Some("Asked"), api::post("/v1/hr/attendance/requests", body)).await.is_some() { reason.set(String::new()); ondone.call(()); } });
                }, "Ask" }
                ActStatus { act }
            }
            for (title, rows, decide) in [("To decide", d.arr("toDecide"), true), ("Mine", d.arr("mine"), false)] {
                if !rows.is_empty() {
                    h4 { "{title}" }
                    table { class: "table dense", tbody {
                        for r in rows.iter() {
                            tr { key: "{r.str_(\"id\")}",
                                if decide { td { strong { {r.str_("name")} } } }
                                td { {r.str_("day")} } td { {human(&r.str_("wanted"))} } td { class: "small", {r.str_("reason")} } td { Status { s: r.str_("status") } }
                                td { if decide { Decide { path: format!("/v1/hr/attendance/requests/{}/decide", r.str_("id")), ondone: move |_| ondone.call(()) } } }
                            }
                        }
                    } }
                }
            }
        }
    }
}

#[component]
fn Shifts() -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/shifts".to_string());
    let mut day = use_signal(String::new);
    let mut shift = use_signal(|| "off".to_string());
    let mut reason = use_signal(String::new);
    let act = use_act();
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let hr = d.flag("canHr");
    rsx! {
        div { class: "two-col",
            div { class: "card",
                h3 { "Change a shift " Info { text: "Ask for a different shift or a day off on a coming day. When it is approved the roster changes by itself.".to_string() } }
                div { class: "inline-form",
                    input { r#type: "date", value: "{day}", oninput: move |e| day.set(e.value()) }
                    select { value: "{shift}", onchange: move |e| shift.set(e.value()), for s in ["morning", "evening", "night", "on_call", "off"] { option { key: "{s}", value: "{s}", selected: shift().to_string() == s.to_string(), {human(s)} } } }
                    input { class: "grow", placeholder: "Reason", value: "{reason}", oninput: move |e| reason.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy() || day.read().is_empty() || reason.read().trim().len() < 3, onclick: move |_| {
                        let body = json!({ "day": day(), "shift": shift(), "reason": reason() });
                        spawn(async move { if act.run(Some("Asked"), api::post("/v1/hr/shifts/requests", body)).await.is_some() { reason.set(String::new()); tick += 1; } });
                    }, "Ask" }
                    ActStatus { act }
                }
                for (title, rows, decide) in [("To decide", d.arr("toDecide"), true), ("Mine", d.arr("mine"), false)] {
                    if !rows.is_empty() {
                        h4 { "{title}" }
                        table { class: "table dense", tbody {
                            for r in rows.iter() {
                                tr { key: "{r.str_(\"id\")}",
                                    if decide { td { strong { {r.str_("name")} } } }
                                    td { {r.str_("day")} } td { {r.ostr("rostered").map(|x| format!("{} → ", human(&x))).unwrap_or_default()} strong { {human(&r.str_("shift"))} } }
                                    td { class: "small", {r.str_("reason")} } td { Status { s: r.str_("status") } }
                                    td { if decide { Decide { path: format!("/v1/hr/shifts/requests/{}/decide", r.str_("id")), ondone: move |_| tick += 1 } } }
                                }
                            }
                        } }
                    }
                }
            }
            div { class: "card",
                h3 { "Shift hours " Info { text: "The hours each shift runs. Lateness, half days and overtime are worked out against them at check-in and check-out.".to_string() } }
                table { class: "table dense",
                    thead { tr { th { "Shift" } th { "Starts" } th { "Ends" } th { title: "Minutes allowed before someone counts as late", "Grace" } th {} } }
                    tbody { for t in d.arr("times").iter() { ShiftTimeRow { key: "{t.str_(\"shift\")}", t: t.clone(), hr, ondone: move |_| tick += 1 } } }
                }
            }
        }
    }
}

#[component]
fn ShiftTimeRow(t: Value, hr: bool, ondone: EventHandler<()>) -> Element {
    let mut starts = use_signal({ let v = t.str_("starts"); move || v });
    let mut ends = use_signal({ let v = t.str_("ends"); move || v });
    let mut grace = use_signal({ let v = t.int("graceMin").to_string(); move || v });
    let act = use_act();
    let shift = t.str_("shift");
    rsx! {
        tr {
            td { strong { {human(&shift)} } if t.flag("isDefault") { " " span { class: "badge badge-muted", "default" } } }
            td { input { r#type: "time", disabled: !hr, value: "{starts}", oninput: move |e| starts.set(e.value()) } }
            td { input { r#type: "time", disabled: !hr, value: "{ends}", oninput: move |e| ends.set(e.value()) } }
            td { input { size: 3, disabled: !hr, value: "{grace}", oninput: move |e| grace.set(e.value()) } }
            td { if hr {
                button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| {
                    let body = json!({ "shift": shift.clone(), "starts": starts(), "ends": ends(), "graceMin": grace().trim().parse::<i64>().unwrap_or(10) });
                    spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/shifts/times", body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            } }
        }
    }
}
