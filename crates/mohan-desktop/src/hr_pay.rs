//! Staff area: expense claims, advances and work travel (every staff member), and payroll (accounts, Adm2d).
//! Features modelled on Frappe HRMS; MOHAN's own code.
use crate::api::{self, J, human};
use crate::hr::{Decide, LoadError, PostButton, Status, days, opt, paise, use_page};
use crate::med1::common::{ActStatus, Info, ReasonButton, use_act};
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::{Value, json};

fn today() -> String {
    api::now_ist().format("%Y-%m-%d").to_string()
}

fn seg_button(mut view: Signal<&'static str>, key: &'static str, label: String) -> Element {
    rsx! { button { class: if view() == key { "on" } else { "" }, onclick: move |_| view.set(key), {label} } }
}

// ---------------- Claims ----------------

#[component]
pub fn ClaimsScreen() -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/claims".to_string());
    let view = use_signal(|| "mine");
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let (mine, wait, pay) = (d["mine"].clone(), d["toDecide"].clone(), d["toPay"].clone());
    let n_wait = wait.arr("claims").len() + wait.arr("advances").len() + wait.arr("travel").len();
    let n_pay = pay.arr("claims").len() + pay.arr("advances").len();
    let reload = move |_: ()| tick += 1;
    rsx! {
        div { class: "seg",
            {seg_button(view, "mine", "Mine".into())}
            if n_wait > 0 { {seg_button(view, "decide", format!("Decide {n_wait}"))} }
            if d.flag("canPay") { {seg_button(view, "pay", if n_pay > 0 { format!("Pay {n_pay}") } else { "Pay".to_string() })} }
        }
        if view() == "mine" {
            ClaimForm { types: d.arr("types"), advances: mine.arr("advances"), ondone: reload }
            div { class: "two-col",
                AdvanceForm { ondone: reload }
                TravelForm { ondone: reload }
            }
            div { class: "card",
                h3 { "My claims" }
                ClaimList { rows: mine.arr("claims"), mode: "mine", ondone: reload }
                AdvanceList { rows: mine.arr("advances"), mode: "mine", ondone: reload }
                TravelList { rows: mine.arr("travel"), decide: false, ondone: reload }
                if mine.arr("claims").is_empty() && mine.arr("advances").is_empty() && mine.arr("travel").is_empty() { p { class: "muted", "Nothing yet." } }
            }
        }
        if view() == "decide" {
            div { class: "card",
                h3 { "To decide " Info { text: "Requests from the people who report to you (the HR office sees everyone's). You can sanction less than was claimed on any line; say why.".to_string() } }
                if n_wait == 0 { p { class: "muted", "Nothing is waiting." } }
                ClaimList { rows: wait.arr("claims"), mode: "decide", ondone: reload }
                AdvanceList { rows: wait.arr("advances"), mode: "decide", ondone: reload }
                TravelList { rows: wait.arr("travel"), decide: true, ondone: reload }
            }
        }
        if view() == "pay" {
            div { class: "card",
                h3 { "To pay " Info { text: "Sanctioned claims and advances. A claim sent with salary is added to the person's next payslip by itself and closes when that payroll is paid.".to_string() } }
                if n_pay == 0 { p { class: "muted", "Nothing to pay." } }
                ClaimList { rows: pay.arr("claims"), mode: "pay", ondone: reload }
                AdvanceList { rows: pay.arr("advances"), mode: "pay", ondone: reload }
            }
        }
    }
}

#[component]
fn ClaimForm(types: Vec<Value>, advances: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let first_type = types.first().map(|t| t.str_("code")).unwrap_or_default();
    let blank = { let t = first_type.clone(); move || (today(), t.clone(), String::new(), String::new()) };
    let mut purpose = use_signal(String::new);
    let mut lines = use_signal({ let b = blank.clone(); move || vec![b()] });
    let mut advance = use_signal(String::new);
    let act = use_act();
    let open_adv: Vec<Value> = advances.into_iter().filter(|a| a.str_("status") == "paid" && a.int("settled") < a.int("amount")).collect();
    let total: i64 = lines.read().iter().filter_map(|l| paise(&l.3)).sum();
    let ready = purpose.read().trim().len() >= 3 && !lines.read().is_empty() && lines.read().iter().all(|l| !l.0.is_empty() && paise(&l.3).is_some_and(|p| p > 0));
    let n = lines.read().len();
    rsx! {
        div { class: "card",
            h3 { "New claim " Info { text: "List what you spent, one line for each bill. If you were given an advance for this, pick it: it is set off against the claim.".to_string() } }
            div { class: "inline-form",
                input { class: "grow", placeholder: "What for", value: "{purpose}", oninput: move |e| purpose.set(e.value()) }
                if !open_adv.is_empty() {
                    select { value: "{advance}", onchange: move |e| advance.set(e.value()),
                        option { value: "", "No advance" }
                        for a in open_adv.iter() { option { key: "{a.str_(\"id\")}", value: a.str_("id"), selected: advance().to_string() == a.str_("id"), {format!("Advance {} · {}", rupees(a.int("amount") - a.int("settled")), a.str_("purpose"))} } }
                    }
                }
            }
            for i in 0..n {
                { let l = lines.read()[i].clone(); rsx! {
                    div { key: "{i}", class: "inline-form",
                        input { r#type: "date", value: "{l.0}", oninput: move |e| lines.write()[i].0 = e.value() }
                        select { value: "{l.1}", onchange: move |e| lines.write()[i].1 = e.value(), for t in types.iter() { option { key: "{t.str_(\"code\")}", value: t.str_("code"), {t.str_("name")} } } }
                        input { class: "grow", placeholder: "Details", value: "{l.2}", oninput: move |e| lines.write()[i].2 = e.value() }
                        input { placeholder: "₹", size: 9, inputmode: "decimal", value: "{l.3}", oninput: move |e| lines.write()[i].3 = e.value() }
                        if n > 1 { button { class: "btn btn-sm", onclick: move |_| { lines.write().remove(i); }, "✕" } }
                    }
                } }
            }
            div { class: "actions",
                button { class: "btn btn-sm", onclick: { let b = blank.clone(); move |_| lines.write().push(b()) }, "Add line" }
                strong { {rupees(total)} }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || !ready, onclick: { let b = blank.clone(); move |_| {
                    let rows: Vec<Value> = lines.read().iter().map(|l| json!({ "day": l.0, "typeCode": l.1, "description": opt(&l.2), "amount": paise(&l.3).unwrap_or(0) })).collect();
                    let body = json!({ "purpose": purpose(), "lines": rows, "advanceId": opt(&advance()) });
                    let fresh = b();
                    spawn(async move {
                        if let Some(r) = act.run(None, api::post("/v1/hr/claims", body)).await {
                            let mut ok = act.ok;
                            ok.set(Some(format!("Claim {} sent", r.str_("claimNo"))));
                            purpose.set(String::new()); advance.set(String::new()); lines.set(vec![fresh]);
                            ondone.call(());
                        }
                    });
                } }, "Claim" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn AdvanceForm(ondone: EventHandler<()>) -> Element {
    let mut purpose = use_signal(String::new);
    let mut amount = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Advance " Info { text: "Money ahead of an expense or of salary. Once sanctioned, accounts pays it; it is then set off against a claim, returned, or taken back from your pay.".to_string() } }
            div { class: "inline-form",
                input { class: "grow", placeholder: "What for", value: "{purpose}", oninput: move |e| purpose.set(e.value()) }
                input { placeholder: "₹", size: 9, inputmode: "decimal", value: "{amount}", oninput: move |e| amount.set(e.value()) }
                button { class: "btn btn-sm", disabled: act.busy() || purpose.read().trim().len() < 3 || !paise(&amount()).is_some_and(|p| p > 0), onclick: move |_| {
                    let body = json!({ "purpose": purpose(), "amount": paise(&amount()).unwrap_or(0) });
                    spawn(async move { if act.run(Some("Asked"), api::post("/v1/hr/advances", body)).await.is_some() { purpose.set(String::new()); amount.set(String::new()); ondone.call(()); } });
                }, "Ask" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn TravelForm(ondone: EventHandler<()>) -> Element {
    let mut purpose = use_signal(String::new);
    let mut place = use_signal(String::new);
    let mut from = use_signal(String::new);
    let mut to = use_signal(String::new);
    let mut estimate = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Work travel " Info { text: "Ask before you go. Approved travel days show as 'on duty' on the attendance sheet without anyone marking them.".to_string() } }
            div { class: "inline-form",
                input { class: "grow", placeholder: "Purpose", value: "{purpose}", oninput: move |e| purpose.set(e.value()) }
                input { placeholder: "Place", value: "{place}", oninput: move |e| place.set(e.value()) }
                input { r#type: "date", value: "{from}", oninput: move |e| { let v = e.value(); if to.read().is_empty() || *to.read() < v { to.set(v.clone()); } from.set(v); } }
                input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) }
                input { placeholder: "₹", title: "Expected cost", size: 8, inputmode: "decimal", value: "{estimate}", oninput: move |e| estimate.set(e.value()) }
                button { class: "btn btn-sm", disabled: act.busy() || purpose.read().trim().len() < 3 || place.read().trim().len() < 2 || from.read().is_empty() || to.read().is_empty(), onclick: move |_| {
                    let body = json!({ "purpose": purpose(), "place": place(), "fromDay": from(), "toDay": to(), "estimate": paise(&estimate()).unwrap_or(0) });
                    spawn(async move { if act.run(Some("Asked"), api::post("/v1/hr/travel", body)).await.is_some() { purpose.set(String::new()); place.set(String::new()); ondone.call(()); } });
                }, "Ask" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn ClaimList(rows: Vec<Value>, mode: String, ondone: EventHandler<()>) -> Element {
    rsx! { for c in rows { ClaimCard { key: "{c.str_(\"id\")}", c, mode: mode.clone(), ondone } } }
}

#[component]
fn ClaimCard(c: Value, mode: String, ondone: EventHandler<()>) -> Element {
    let lines = c.arr("lines");
    // The amount to sanction on each line, as typed; starts at what was claimed.
    let mut sanction = use_signal({ let l = lines.clone(); move || l.iter().map(|x| format!("{}", x.int("amount") as f64 / 100.0)).collect::<Vec<String>>() });
    let act = use_act();
    let id = c.str_("id");
    let st = c.str_("status");
    let decide = mode == "decide";
    let cut = lines.iter().enumerate().any(|(i, l)| paise(&sanction.read()[i]) != Some(l.int("amount")));
    let approved: Vec<Value> = lines.iter().enumerate().map(|(i, l)| json!({ "lineId": l.str_("id"), "amount": paise(&sanction.read()[i]).unwrap_or(0).min(l.int("amount")) })).collect();
    let due = c.int("approvedTotal") - c.int("advanceUsed");
    let (id1, id2, id3, ap1, ap2) = (id.clone(), id.clone(), id.clone(), approved.clone(), approved);
    rsx! {
        div { class: "edit-details",
            p { strong { {c.str_("claimNo")} } " · " if mode != "mine" { {c.str_("name")} " · " } {c.str_("purpose")} " · " strong { {rupees(c.int("total"))} } " " Status { s: st.clone() }
                if st != "pending" && st != "rejected" { span { class: "small muted", " · sanctioned " {rupees(c.int("approvedTotal"))}
                    if c.int("advanceUsed") > 0 { " · advance set off " {rupees(c.int("advanceUsed"))} }
                    if let Some(v) = c.ostr("payVia") { " · " {if v == "salary" { format!("with salary {}", c.str_("payMonth")) } else { format!("by {v}") }} } } }
                if let Some(n) = c.ostr("decisionNote") { span { class: "small muted", " · " {n} } } }
            table { class: "table dense",
                tbody {
                    for (i, l) in lines.iter().enumerate() {
                        tr { key: "{l.str_(\"id\")}",
                            td { {l.str_("day")} } td { {l.str_("type")} } td { class: "small", {l.str_("description")} } td { class: "r", {rupees(l.int("amount"))} }
                            if decide { td { class: "r", "₹ " input { size: 8, inputmode: "decimal", title: "Amount to sanction", value: "{sanction.read()[i]}", oninput: move |e| sanction.write()[i] = e.value() } } }
                            else if st != "pending" && l.get("approved").is_some_and(|a| !a.is_null()) && l.int("approved") != l.int("amount") { td { class: "r small muted", "sanctioned " {rupees(l.int("approved"))} } }
                        }
                    }
                }
            }
            if decide {
                div { class: "actions",
                    if !cut {
                        button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                            let (id, body) = (id1.clone(), json!({ "approve": true, "approved": ap1.clone() }));
                            spawn(async move { if act.run(None, api::post(&format!("/v1/hr/claims/{id}/decide"), body)).await.is_some() { ondone.call(()); } });
                        }, "Approve" }
                    } else {
                        ReasonButton { label: "Approve less".to_string(), placeholder: "Why less".to_string(), min: 3, class: "btn btn-primary btn-sm".to_string(), onsubmit: move |note: String| {
                            let (id, body) = (id2.clone(), json!({ "approve": true, "note": note, "approved": ap2.clone() }));
                            spawn(async move { if act.run(None, api::post(&format!("/v1/hr/claims/{id}/decide"), body)).await.is_some() { ondone.call(()); } });
                        } }
                    }
                    ReasonButton { label: "Refuse".to_string(), placeholder: "Reason".to_string(), min: 3, onsubmit: move |note: String| {
                        let (id, body) = (id3.clone(), json!({ "approve": false, "note": note }));
                        spawn(async move { if act.run(None, api::post(&format!("/v1/hr/claims/{id}/decide"), body)).await.is_some() { ondone.call(()); } });
                    } }
                    ActStatus { act }
                }
            }
            if mode == "pay" {
                div { class: "actions",
                    span { "Due " strong { {rupees(due)} } }
                    if c.ostr("payVia").as_deref() == Some("salary") { span { class: "badge badge-warn", {format!("on {} payroll", c.str_("payMonth"))} } }
                    for (via, label) in [("salary", "With salary"), ("cash", "Cash"), ("bank", "Bank")] {
                        PostButton { key: "{via}", label: label.to_string(), path: format!("/v1/hr/claims/{id}/pay"), body: json!({ "via": via }), ondone: move |_| ondone.call(()) }
                    }
                }
            }
        }
    }
}

#[component]
fn AdvanceList(rows: Vec<Value>, mode: String, ondone: EventHandler<()>) -> Element {
    if rows.is_empty() {
        return rsx! {};
    }
    rsx! {
        h4 { "Advances" }
        table { class: "table dense", tbody {
            for a in rows {
                { let id = a.str_("id"); let st = a.str_("status"); let open = a.int("amount") - a.int("settled"); rsx! {
                    tr { key: "{id}",
                        if mode != "mine" { td { strong { {a.str_("name")} } } }
                        td { {a.str_("purpose")} } td { class: "r", {rupees(a.int("amount"))} } td { Status { s: st.clone() } }
                        td { class: "small muted", if st == "paid" { {format!("{} still open", rupees(open))} if a.flag("fromPay") { " · comes back from pay" } } }
                        td {
                            if mode == "decide" { Decide { path: format!("/v1/hr/advances/{id}/decide"), ondone: move |_| ondone.call(()) } }
                            if mode == "pay" && st == "approved" {
                                PostButton { label: "Pay".to_string(), path: format!("/v1/hr/advances/{id}/pay"), body: json!({ "fromPay": false }), ondone: move |_| ondone.call(()) }
                                span { title: "Pay it now and take it back from the next salary",
                                    PostButton { label: "Pay, recover".to_string(), path: format!("/v1/hr/advances/{id}/pay"), body: json!({ "fromPay": true }), ondone: move |_| ondone.call(()) } }
                            }
                            if mode == "pay" && st == "paid" { Returned { id: id.clone(), open, ondone: move |_| ondone.call(()) } }
                        }
                    }
                } }
            }
        } }
    }
}

#[component]
fn Returned(id: String, open: i64, ondone: EventHandler<()>) -> Element {
    let mut amount = use_signal(move || format!("{}", open as f64 / 100.0));
    let act = use_act();
    rsx! {
        span { class: "actions",
            "₹ " input { size: 8, inputmode: "decimal", title: "Money the person has handed back", value: "{amount}", oninput: move |e| amount.set(e.value()) }
            button { class: "btn btn-sm", disabled: act.busy() || !paise(&amount()).is_some_and(|p| p > 0 && p <= open), onclick: move |_| {
                let (id, body) = (id.clone(), json!({ "amount": paise(&amount()).unwrap_or(0) }));
                spawn(async move { if act.run(None, api::post(&format!("/v1/hr/advances/{id}/returned"), body)).await.is_some() { ondone.call(()); } });
            }, "Returned" }
            ActStatus { act }
        }
    }
}

#[component]
fn TravelList(rows: Vec<Value>, decide: bool, ondone: EventHandler<()>) -> Element {
    if rows.is_empty() {
        return rsx! {};
    }
    rsx! {
        h4 { "Travel" }
        table { class: "table dense", tbody {
            for t in rows {
                tr { key: "{t.str_(\"id\")}",
                    if decide { td { strong { {t.str_("name")} } } }
                    td { {t.str_("purpose")} } td { {t.str_("place")} } td { {t.str_("fromDay")} " → " {t.str_("toDay")} } td { class: "r", {rupees(t.int("estimate"))} } td { Status { s: t.str_("status") } }
                    td { if decide { Decide { path: format!("/v1/hr/travel/{}/decide", t.str_("id")), ondone: move |_| ondone.call(()) } } }
                }
            }
        } }
    }
}

// ---------------- Payslip ----------------

#[component]
pub fn Payslip(s: Value) -> Element {
    let lines = s.arr("lines");
    let of = |kind: &str| lines.iter().filter(|l| l.str_("kind") == kind).cloned().collect::<Vec<Value>>();
    let (earn, ded, emp) = (of("earning"), of("deduction"), of("employer"));
    let printable = s.clone();
    rsx! {
        div { class: "edit-details payslip",
            div { class: "card-head",
                h4 { {format!("Payslip · {} · {}", s.str_("name"), s.str_("month"))} }
                button { class: "btn btn-sm", onclick: move |_| crate::print::print_html(crate::print::render("payslip", &printable)), "🖨 Print" }
            }
            p { class: "small muted", {[s.ostr("employeeNo"), s.ostr("designation")].into_iter().flatten().collect::<Vec<_>>().join(" · ")}
                {format!(" · paid for {} of {} days", days(s.num("paidDays").unwrap_or(0.0)), days(s.num("monthDays").unwrap_or(0.0)))} }
            div { class: "two-col",
                table { class: "table dense",
                    thead { tr { th { "Earnings" } th { class: "r", "₹" } } }
                    tbody { for l in earn { tr { key: "{l.str_(\"code\")}", td { {l.str_("name")} } td { class: "r", {rupees(l.int("amount"))} } } }
                        tr { td { strong { "Gross" } } td { class: "r", strong { {rupees(s.int("gross"))} } } } }
                }
                table { class: "table dense",
                    thead { tr { th { "Deductions" } th { class: "r", "₹" } } }
                    tbody { for l in ded { tr { key: "{l.str_(\"code\")}", td { {l.str_("name")} } td { class: "r", {rupees(l.int("amount"))} } } }
                        tr { td { strong { "Total" } } td { class: "r", strong { {rupees(s.int("deductions"))} } } } }
                }
            }
            p { "Net pay " strong { style: "font-size:18px", {rupees(s.int("net"))} } }
            if !emp.is_empty() { p { class: "small muted", "Paid by the hospital on top: " {emp.iter().map(|l| format!("{} {}", l.str_("name"), rupees(l.int("amount")))).collect::<Vec<_>>().join(" · ")} } }
            for n in s.arr("notes") { p { class: "small muted", {n.as_str().unwrap_or_default().to_string()} } }
        }
    }
}

// ---------------- Payroll (accounts) ----------------

#[component]
pub fn PayrollScreen() -> Element {
    let view = use_signal(|| "runs");
    rsx! {
        div { class: "seg", {seg_button(view, "runs", "Months".into())} {seg_button(view, "setup", "Set-up".into())} {seg_button(view, "leaving", "Leaving".into())} }
        if view() == "runs" { Runs {} }
        if view() == "setup" { PaySetup {} }
        if view() == "leaving" { Settlements {} }
    }
}

#[component]
fn Runs() -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/payroll/runs".to_string());
    let mut month = use_signal(|| api::now_ist().format("%Y-%m").to_string());
    let mut open = use_signal(|| None::<String>);
    let act = use_act();
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Payroll " Info { text: "Work out a month: every person's pay follows from their salary, the attendance sheet (days without pay), claims sent with salary, extra lines and advances to take back. It stays a draft — work it out again as often as needed — until you approve it. Staff see their payslip once it is approved.".to_string() } }
                div { class: "inline-form",
                    input { r#type: "month", value: "{month}", oninput: move |e| month.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                        let body = json!({ "month": month() });
                        spawn(async move {
                            if let Some(r) = act.run(None, api::post("/v1/hr/payroll/runs", body)).await {
                                let mut ok = act.ok;
                                ok.set(Some(format!("{} payslips", r.int("people"))));
                                open.set(Some(r.str_("id")));
                                tick += 1;
                            }
                        });
                    }, "Work out" }
                    ActStatus { act }
                }
            }
            if d.arr("runs").is_empty() { p { class: "muted", "No month has been worked out yet." } }
            else {
                table { class: "table dense",
                    thead { tr { th { "Month" } th { class: "r", "People" } th { class: "r", "Gross" } th { class: "r", "Deductions" } th { class: "r", "Net" } th { class: "r", title: "Paid by the hospital on top", "Employer" } th { "Status" } th {} } }
                    tbody {
                        for r in d.arr("runs") {
                            { let id = r.str_("id"); rsx! {
                                tr { key: "{id}",
                                    td { strong { {r.str_("month")} } } td { class: "r", {r.int("people").to_string()} } td { class: "r", {rupees(r.int("gross"))} } td { class: "r", {rupees(r.int("deductions"))} }
                                    td { class: "r", strong { {rupees(r.int("net"))} } } td { class: "r", {rupees(r.int("employer"))} } td { Status { s: r.str_("status") } }
                                    td { button { class: "btn btn-sm", onclick: move |_| open.set(Some(id.clone())), "Open" } }
                                }
                            } }
                        }
                    }
                }
            }
        }
        if let Some(id) = open() { RunCard { key: "{id}{tick}", id, onchange: move |_| tick += 1 } }
    }
}

#[component]
fn RunCard(id: String, onchange: EventHandler<()>) -> Element {
    let rid = use_signal({ let id = id.clone(); move || id });
    let (data, mut tick) = use_page(move || format!("/v1/hr/payroll/runs/{}", rid()));
    let mut slip = use_signal(|| None::<Value>);
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let run = d["run"].clone();
    let st = run.str_("status");
    let step = move |_: Value| { tick += 1; onchange.call(()); };
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { {format!("Payroll {}", run.str_("month"))} " " Status { s: st.clone() } }
                div { class: "actions",
                    if st == "draft" {
                        PostButton { label: "Work out again".to_string(), path: "/v1/hr/payroll/runs".to_string(), body: json!({ "month": run.str_("month") }), ondone: step }
                        PostButton { label: "Approve".to_string(), path: format!("/v1/hr/payroll/runs/{id}/approve"), class: "btn btn-primary btn-sm".to_string(), confirm: "Approve this payroll? Staff will see their payslips.".to_string(), ondone: step }
                    }
                    if st == "approved" {
                        PostButton { label: "Reopen".to_string(), path: format!("/v1/hr/payroll/runs/{id}/reopen"), ondone: step }
                        PostButton { label: "Mark paid".to_string(), path: format!("/v1/hr/payroll/runs/{id}/pay"), class: "btn btn-primary btn-sm".to_string(), confirm: "Salaries have been paid?".to_string(), ondone: step }
                    }
                }
            }
            for n in run.arr("notes") { div { key: "{n.str_(\"name\")}", class: "alert alert-info", strong { {n.str_("name")} } " — " {n.str_("reason")} } }
            if let Some(s) = slip() { Payslip { s } }
            table { class: "table dense",
                thead { tr { th { "Name" } th { class: "r", "Days paid" } th { class: "r", "Gross" } th { class: "r", "Deductions" } th { class: "r", "Net" } th { "Paid by" } th {} } }
                tbody {
                    for s in d.arr("payslips") {
                        { let sv = s.clone(); rsx! {
                            tr { key: "{s.str_(\"id\")}",
                                td { strong { {s.str_("name")} } span { class: "small muted", " " {s.str_("employeeNo")} } }
                                td { class: "r", {days(s.num("paidDays").unwrap_or(0.0))} if s.num("unpaidDays").unwrap_or(0.0) > 0.0 { span { class: "small text-danger", {format!(" (−{})", days(s.num("unpaidDays").unwrap_or(0.0)))} } } }
                                td { class: "r", {rupees(s.int("gross"))} } td { class: "r", {rupees(s.int("deductions"))} } td { class: "r", strong { {rupees(s.int("net"))} } }
                                td { class: "small", {human(&s.str_("payMode"))} if let Some(b) = s.ostr("bankAccount") { " · " {b} } }
                                td { button { class: "btn btn-sm", onclick: move |_| slip.set(Some(sv.clone())), "Payslip" } }
                            }
                        } }
                    }
                }
            }
        }
    }
}

#[component]
fn PaySetup() -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/payroll/setup".to_string());
    let mut editing = use_signal(|| None::<Value>);
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let reload = move |_: ()| tick += 1;
    let structures = d.arr("structures");
    rsx! {
        div { class: "card",
            h3 { "Salaries " Info { text: "Each person's monthly basic pay and the salary structure that adds the allowances and deductions. A new entry takes effect from its date; the old one stays for the months before.".to_string() } }
            if let Some(p) = editing() { SalaryForm { key: "{p.str_(\"userId\")}", p, structures: structures.clone(), ondone: move |_| { editing.set(None); tick += 1; } } }
            table { class: "table dense",
                thead { tr { th { "Name" } th { "Structure" } th { class: "r", "Basic" } th { "From" } th { title: "Declared as exempt from income tax this year", "Tax declared" } th {} } }
                tbody {
                    for p in d.arr("staff") {
                        { let pv = p.clone(); let has = p.get("declared").is_some_and(|x| !x.is_null()); rsx! {
                            tr { key: "{p.str_(\"userId\")}",
                                td { strong { {p.str_("name")} } span { class: "small muted", " " {p.str_("employeeNo")} } if p.str_("status") == "notice" { " " span { class: "badge badge-warn", "leaving" } } }
                                td { {p.ostr("structure").unwrap_or_else(|| "—".into())} }
                                td { class: "r", if p.get("basic").is_some_and(|x| !x.is_null()) { {rupees(p.int("basic"))} } else { span { class: "badge badge-warn", "not set" } } }
                                td { {p.str_("fromDay")} }
                                td { if has { {rupees(p.int("declared"))} " "
                                        if p.flag("verified") { span { class: "badge badge-ok", "checked" } }
                                        else { PostButton { label: "Verify".to_string(), path: "/v1/hr/tax/declaration/verify".to_string(), body: json!({ "userId": p.str_("userId"), "fy": d.str_("fy") }), ondone: move |_| tick += 1 } } } }
                                td { button { class: "btn btn-sm", onclick: move |_| editing.set(Some(pv.clone())), "Set" } }
                            }
                        } }
                    }
                }
            }
        }
        ExtrasCard { staff: d.arr("staff"), extras: d.arr("extras"), ondone: reload }
        div { class: "two-col",
            ComponentsCard { components: d.arr("components"), ondone: reload }
            StructuresCard { components: d.arr("components"), structures: structures.clone(), ondone: reload }
        }
        div { class: "two-col",
            RulesCard { key: "{d[\"settings\"]}", s: d["settings"].clone(), ondone: reload }
            SlabsCard { key: "{d.arr(\"slabs\").len()}", fy: d.str_("fy"), slabs: d.arr("slabs"), ondone: reload }
        }
    }
}

#[component]
fn SalaryForm(p: Value, structures: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut structure = use_signal({ let v = p.ostr("structureId").or_else(|| structures.iter().find(|s| s.flag("active")).map(|s| s.str_("id"))).unwrap_or_default(); move || v });
    let mut basic = use_signal({ let v = if p.get("basic").is_some_and(|x| !x.is_null()) { format!("{}", p.int("basic") / 100) } else { String::new() }; move || v });
    let mut from = use_signal(today);
    let act = use_act();
    let uid = p.str_("userId");
    rsx! {
        div { class: "inline-form edit-details",
            strong { {p.str_("name")} }
            select { value: "{structure}", onchange: move |e| structure.set(e.value()), for s in structures.iter().filter(|s| s.flag("active")) { option { key: "{s.str_(\"id\")}", value: s.str_("id"), selected: structure().to_string() == s.str_("id"), {s.str_("name")} } } }
            label { "Basic ₹ " input { size: 9, inputmode: "decimal", value: "{basic}", oninput: move |e| basic.set(e.value()) } }
            label { "From " input { r#type: "date", value: "{from}", oninput: move |e| from.set(e.value()) } }
            button { class: "btn btn-primary btn-sm", disabled: act.busy() || structure.read().is_empty() || !paise(&basic()).is_some_and(|x| x > 0), onclick: move |_| {
                let body = json!({ "userId": uid.clone(), "structureId": structure(), "basic": paise(&basic()).unwrap_or(0), "fromDay": from() });
                spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/payroll/assign", body)).await.is_some() { ondone.call(()); } });
            }, "Save" }
            button { class: "btn btn-sm", onclick: move |_| ondone.call(()), "Cancel" }
            ActStatus { act }
        }
    }
}

#[component]
fn ExtrasCard(staff: Vec<Value>, extras: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut who = use_signal(String::new);
    let mut month = use_signal(|| api::now_ist().format("%Y-%m").to_string());
    let mut label = use_signal(String::new);
    let mut kind = use_signal(|| "earning".to_string());
    let mut amount = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "One-off lines " Info { text: "A bonus, an incentive, arrears or a one-time deduction for one person in one month. It appears on that month's payslip.".to_string() } }
            div { class: "inline-form",
                select { value: "{who}", onchange: move |e| who.set(e.value()), option { value: "", "Who" } for p in staff.iter() { option { key: "{p.str_(\"userId\")}", value: p.str_("userId"), selected: who().to_string() == p.str_("userId"), {p.str_("name")} } } }
                input { r#type: "month", value: "{month}", oninput: move |e| month.set(e.value()) }
                input { class: "grow", placeholder: "Bonus, arrears …", value: "{label}", oninput: move |e| label.set(e.value()) }
                select { value: "{kind}", onchange: move |e| kind.set(e.value()), option { value: "earning", "Add" } option { value: "deduction", "Deduct" } }
                input { placeholder: "₹", size: 9, inputmode: "decimal", value: "{amount}", oninput: move |e| amount.set(e.value()) }
                button { class: "btn btn-sm", disabled: act.busy() || who.read().is_empty() || label.read().trim().len() < 2 || !paise(&amount()).is_some_and(|x| x > 0), onclick: move |_| {
                    let body = json!({ "userId": who(), "month": month(), "label": label(), "kind": kind(), "amount": paise(&amount()).unwrap_or(0) });
                    spawn(async move { if act.run(Some("Added"), api::post("/v1/hr/payroll/extras", body)).await.is_some() { label.set(String::new()); amount.set(String::new()); ondone.call(()); } });
                }, "Add" }
                ActStatus { act }
            }
            if !extras.is_empty() {
                table { class: "table dense", tbody {
                    for x in extras {
                        tr { key: "{x.str_(\"id\")}", td { {x.str_("month")} } td { {x.str_("name")} } td { {x.str_("label")} }
                            td { class: "r", {format!("{}{}", if x.str_("kind") == "deduction" { "− " } else { "" }, rupees(x.int("amount")))} }
                            td { PostButton { label: "Remove".to_string(), path: format!("/v1/hr/payroll/extras/{}/remove", x.str_("id")), ondone: move |_| ondone.call(()) } } }
                    }
                } }
            }
        }
    }
}

fn component_rule(c: &Value) -> String {
    let v = c.num("value").unwrap_or(0.0);
    let mut s = match c.str_("calc").as_str() {
        "pct_basic" => format!("{v}% of basic"),
        "pct_gross" => format!("{v}% of gross"),
        _ => rupees(v as i64),
    };
    if c.get("cap").is_some_and(|x| !x.is_null()) {
        s.push_str(&format!(", at most {}", rupees(c.int("cap"))));
    }
    if c.get("grossLimit").is_some_and(|x| !x.is_null()) {
        s.push_str(&format!(", if gross is up to {}", rupees(c.int("grossLimit"))));
    }
    s
}

#[component]
fn ComponentsCard(components: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut code = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut kind = use_signal(|| "earning".to_string());
    let mut calc = use_signal(|| "fixed".to_string());
    let mut value = use_signal(String::new);
    let mut cap = use_signal(String::new);
    let mut limit = use_signal(String::new);
    let mut taxable = use_signal(|| true);
    let mut active = use_signal(|| true);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Pay parts " Info { text: "The allowances and deductions a salary is built from. The rates shown at the start are examples — check them against the hospital's own rules and the law in force. Click a row to change it.".to_string() } }
            table { class: "table dense",
                tbody {
                    for c in components {
                        { let cv = c.clone(); rsx! {
                            tr { key: "{c.str_(\"code\")}", style: "cursor:pointer", onclick: move |_| {
                                    let fixed = cv.str_("calc") == "fixed";
                                    code.set(cv.str_("code")); name.set(cv.str_("name")); kind.set(cv.str_("kind")); calc.set(cv.str_("calc"));
                                    value.set(if fixed { format!("{}", cv.num("value").unwrap_or(0.0) / 100.0) } else { format!("{}", cv.num("value").unwrap_or(0.0)) });
                                    cap.set(if cv["cap"].is_null() { String::new() } else { format!("{}", cv.int("cap") / 100) });
                                    limit.set(if cv["grossLimit"].is_null() { String::new() } else { format!("{}", cv.int("grossLimit") / 100) });
                                    taxable.set(cv.flag("taxable")); active.set(cv.flag("active"));
                                },
                                td { strong { {c.str_("code")} } } td { {c.str_("name")} if !c.flag("active") { " " span { class: "badge badge-muted", "not used" } } }
                                td { span { class: if c.str_("kind") == "earning" { "badge badge-ok" } else { "badge badge-muted" }, {human(&c.str_("kind"))} } }
                                td { class: "small", {component_rule(&c)} }
                            }
                        } }
                    }
                }
            }
            div { class: "inline-form",
                input { placeholder: "Code", size: 6, value: "{code}", oninput: move |e| code.set(e.value().to_uppercase()) }
                input { placeholder: "Name", value: "{name}", oninput: move |e| name.set(e.value()) }
                select { value: "{kind}", title: "Employer: paid by the hospital on top of the salary", onchange: move |e| kind.set(e.value()), for k in ["earning", "deduction", "employer"] { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), {human(k)} } } }
                select { value: "{calc}", onchange: move |e| calc.set(e.value()), option { value: "fixed", "₹ a month" } option { value: "pct_basic", "% of basic" } option { value: "pct_gross", "% of gross" } }
                input { size: 7, placeholder: "Value", inputmode: "decimal", value: "{value}", oninput: move |e| value.set(e.value()) }
                input { size: 7, placeholder: "At most ₹", title: "The most it can come to in a month (optional)", value: "{cap}", oninput: move |e| cap.set(e.value()) }
                input { size: 9, placeholder: "Gross up to ₹", title: "Applies only when full-month gross pay is at most this (optional)", value: "{limit}", oninput: move |e| limit.set(e.value()) }
                label { class: "check", input { r#type: "checkbox", checked: taxable(), onchange: move |e| taxable.set(e.checked()) } " taxable" }
                label { class: "check", input { r#type: "checkbox", checked: active(), onchange: move |e| active.set(e.checked()) } " in use" }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || code.read().len() < 2 || name.read().trim().len() < 2 || value.read().trim().parse::<f64>().is_err(), onclick: move |_| {
                    let v = value().trim().parse::<f64>().unwrap_or(0.0);
                    let body = json!({ "code": code(), "name": name(), "kind": kind(), "calc": calc(), "value": if calc() == "fixed" { (v * 100.0).round() } else { v },
                        "cap": if cap.read().trim().is_empty() { Value::Null } else { json!(paise(&cap())) }, "grossLimit": if limit.read().trim().is_empty() { Value::Null } else { json!(paise(&limit())) },
                        "taxable": taxable(), "active": active() });
                    spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/payroll/components", body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn StructuresCard(components: Vec<Value>, structures: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut id = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut picked = use_signal(Vec::<String>::new);
    let mut active = use_signal(|| true);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Structures " Info { text: "A salary structure is a set of pay parts given together — one for each kind of post. Click one to change it, or type a new name to make another.".to_string() } }
            ul { class: "small",
                for s in structures {
                    { let sv = s.clone(); rsx! {
                        li { key: "{s.str_(\"id\")}", style: "cursor:pointer", onclick: move |_| {
                                id.set(sv.str_("id")); name.set(sv.str_("name")); active.set(sv.flag("active"));
                                picked.set(sv.arr("lines").iter().map(|l| l.str_("code")).collect());
                            },
                            strong { {s.str_("name")} } if !s.flag("active") { " " span { class: "badge badge-muted", "not used" } }
                            " — " {s.arr("lines").iter().map(|l| l.str_("code")).collect::<Vec<_>>().join(", ")}
                        }
                    } }
                }
            }
            div { class: "inline-form",
                input { placeholder: "Name", value: "{name}", oninput: move |e| name.set(e.value()) }
                label { class: "check", input { r#type: "checkbox", checked: active(), onchange: move |e| active.set(e.checked()) } " in use" }
                if !id.read().is_empty() { button { class: "btn btn-sm", onclick: move |_| { id.set(String::new()); name.set(String::new()); picked.set(vec![]); }, "New" } }
            }
            div { class: "actions",
                for c in components.iter().filter(|c| c.flag("active")) {
                    { let code = c.str_("code"); let on = picked.read().contains(&code); let c2 = code.clone(); rsx! {
                        label { key: "{code}", class: "stat-chip", title: component_rule(c),
                            input { r#type: "checkbox", checked: on, onchange: move |e| { let mut p = picked.write(); p.retain(|x| x != &c2); if e.checked() { p.push(c2.clone()); } } }
                            " " {code.clone()}
                        }
                    } }
                }
            }
            div { class: "actions",
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || name.read().trim().len() < 3 || picked.read().is_empty(), onclick: move |_| {
                    let lines: Vec<Value> = picked.read().iter().map(|c| json!({ "code": c })).collect();
                    let body = json!({ "id": opt(&id()), "name": name(), "lines": lines, "active": active() });
                    spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/payroll/structures", body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn RulesCard(s: Value, ondone: EventHandler<()>) -> Element {
    let mut tax = use_signal({ let v = s.flag("deductTax"); move || v });
    let mut std_ded = use_signal({ let v = format!("{}", s.int("standardDeduction") / 100); move || v });
    let mut cess = use_signal({ let v = format!("{}", s.num("cessPct").unwrap_or(0.0)); move || v });
    let mut overtime = use_signal({ let v = format!("{}", s.num("overtimeTimes").unwrap_or(0.0)); move || v });
    let mut g_years = use_signal({ let v = s.int("gratuityMinYears").to_string(); move || v });
    let mut g_days = use_signal({ let v = format!("{}", s.num("gratuityDaysPerYear").unwrap_or(15.0)); move || v });
    let mut unmarked = use_signal({ let v = s.flag("unmarkedAbsent"); move || v });
    let act = use_act();
    let f = |x: Signal<String>| x.read().trim().parse::<f64>().unwrap_or(0.0);
    rsx! {
        div { class: "card",
            h3 { "Rules" }
            div { class: "form-fields",
                label { class: "form-field", span { input { r#type: "checkbox", checked: tax(), onchange: move |e| tax.set(e.checked()) } " Deduct income tax " Info { text: "Monthly tax is worked out from the year's bands on the right, after the standard deduction and each person's checked declaration.".to_string() } } }
                label { class: "form-field", "Standard deduction ₹ a year" input { value: "{std_ded}", oninput: move |e| std_ded.set(e.value()) } }
                label { class: "form-field", "Cess on tax %" input { value: "{cess}", oninput: move |e| cess.set(e.value()) } }
                label { class: "form-field", span { "Overtime rate × " Info { text: "Overtime hours from check-in and check-out are paid at this many times the hourly basic. 0 = overtime is not paid through payroll.".to_string() } } input { value: "{overtime}", oninput: move |e| overtime.set(e.value()) } }
                label { class: "form-field", "Gratuity after years" input { value: "{g_years}", oninput: move |e| g_years.set(e.value()) } }
                label { class: "form-field", "Gratuity days a year" input { value: "{g_days}", oninput: move |e| g_days.set(e.value()) } }
                label { class: "form-field", span { input { r#type: "checkbox", checked: unmarked(), onchange: move |e| unmarked.set(e.checked()) } " No mark = absent " Info { text: "Off: a working day with no attendance mark is paid. On: it counts as a day without pay — only switch this on once everyone checks in every day.".to_string() } } }
            }
            div { class: "actions",
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                    let body = json!({ "deductTax": tax(), "standardDeduction": paise(&std_ded()).unwrap_or(0), "cessPct": f(cess), "overtimeTimes": f(overtime),
                        "gratuityMinYears": g_years().trim().parse::<u32>().unwrap_or(5), "gratuityDaysPerYear": f(g_days), "unmarkedAbsent": unmarked() });
                    spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/payroll/settings", body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn SlabsCard(fy: String, slabs: Vec<Value>, ondone: EventHandler<()>) -> Element {
    // (from ₹ a year, rate %): each band runs up to the start of the next; the last has no upper end.
    let mut rows = use_signal({ let s = slabs.clone(); move || s.iter().map(|x| (format!("{}", x.int("from") / 100), format!("{}", x.num("rate").unwrap_or(0.0)))).collect::<Vec<(String, String)>>() });
    let act = use_act();
    let n = rows.read().len();
    rsx! {
        div { class: "card",
            h3 { "Tax bands " span { class: "small muted", "{fy}" } " " Info { text: "The income-tax bands for the year, as the law sets them: where each band starts (taxable income a year) and its rate. None are filled in for you; until they are, no income tax is deducted.".to_string() } }
            for i in 0..n {
                { let r = rows.read()[i].clone(); rsx! {
                    div { key: "{i}", class: "inline-form",
                        label { "From ₹ " input { size: 10, inputmode: "decimal", value: "{r.0}", oninput: move |e| rows.write()[i].0 = e.value() } }
                        label { "Rate % " input { size: 4, inputmode: "decimal", value: "{r.1}", oninput: move |e| rows.write()[i].1 = e.value() } }
                        button { class: "btn btn-sm", onclick: move |_| { rows.write().remove(i); }, "✕" }
                    }
                } }
            }
            div { class: "actions",
                button { class: "btn btn-sm", onclick: move |_| rows.write().push((String::new(), String::new())), "Add band" }
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                    let list = rows.read().clone();
                    let starts: Vec<i64> = list.iter().map(|r| paise(&r.0).unwrap_or(0)).collect();
                    let slabs: Vec<Value> = list.iter().enumerate().map(|(i, r)| json!({ "from": starts[i], "to": starts.get(i + 1), "rate": r.1.trim().parse::<f64>().unwrap_or(0.0) })).collect();
                    let body = json!({ "fy": fy.clone(), "slabs": slabs });
                    spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/payroll/slabs", body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn Settlements() -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/settlements".to_string());
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let reload = move |_: Value| tick += 1;
    rsx! {
        div { class: "card",
            h3 { "Final settlement " Info { text: "What is owed to someone who is leaving, worked out from what MOHAN already knows: pay for the last month if payroll has not covered it, unused leave that can be paid out, gratuity, open claims, and advances not yet accounted for.".to_string() } }
            if d.arr("leaving").is_empty() && d.arr("settlements").is_empty() { p { class: "muted", "Nobody is leaving." } }
            for p in d.arr("leaving") {
                div { key: "{p.str_(\"userId\")}", class: "actions",
                    strong { {p.str_("name")} } span { class: "muted", "last day " {p.str_("lastDay")} }
                    PostButton { label: "Work out".to_string(), path: format!("/v1/hr/people/{}/settlement", p.str_("userId")), class: "btn btn-primary btn-sm".to_string(), ondone: reload }
                }
            }
            for s in d.arr("settlements") {
                { let (id, st) = (s.str_("id"), s.str_("status")); rsx! {
                    div { key: "{id}", class: "edit-details",
                        p { strong { {s.str_("name")} } span { class: "small muted", " " {s.str_("employeeNo")} " · last day " {s.str_("lastDay")} } " " Status { s: st.clone() } }
                        table { class: "table dense", tbody {
                            for l in s.arr("lines") { tr { key: "{l.str_(\"code\")}", td { {l.str_("name")} } td { class: "r", {format!("{}{}", if l.str_("kind") == "deduction" { "− " } else { "" }, rupees(l.int("amount")))} } } }
                            tr { td { strong { if s.int("net") < 0 { "To recover" } else { "To pay" } } } td { class: "r", strong { {rupees(s.int("net").abs())} } } }
                        } }
                        div { class: "actions",
                            if st == "draft" {
                                PostButton { label: "Work out again".to_string(), path: format!("/v1/hr/people/{}/settlement", s.str_("userId")), ondone: reload }
                                PostButton { label: "Approve".to_string(), path: format!("/v1/hr/settlements/{id}/approve"), class: "btn btn-primary btn-sm".to_string(), ondone: reload }
                            }
                            if st == "approved" { PostButton { label: "Mark paid".to_string(), path: format!("/v1/hr/settlements/{id}/pay"), class: "btn btn-primary btn-sm".to_string(), confirm: "The settlement has been paid?".to_string(), ondone: reload } }
                        }
                    }
                } }
            }
        }
    }
}
