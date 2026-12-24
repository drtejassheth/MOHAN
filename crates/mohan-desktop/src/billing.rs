//! Billing (Adm2a) and payments (Adm2b): price list, bills with charges, discounts, payer, payments,
//! receipts and the day's collection. Features modelled on the OpenMRS billing module.
use crate::api::{self, J, human, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, ConfirmButton, Info, NumField, ReasonButton, use_act};
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::{Value, json};

/// The bill opened from a list or the patient page.
pub static OPEN_BILL: GlobalSignal<Option<String>> = Signal::global(|| None);

/// Show this bill when the Billing page opens (used by the patient page's Next button).
pub fn open_bill(id: String) {
    *OPEN_BILL.write() = Some(id);
}

#[component]
pub fn PatientBills(id: String) -> Element {
    let id_sig = use_signal(|| id.clone());
    let mut bills = use_signal(Vec::<Value>::new);
    let mut err = use_signal(|| None::<String>);
    let mut tick = use_signal(|| 0u64);
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get(&format!("/v1/patients/{}/bills", id_sig())).await {
            Ok(r) => bills.set(r.arr("bills")),
            Err(e) => err.set(Some(e.to_string())),
        }
    });
    let ctx = use_context::<Ctx>();
    let can_view_bill = ctx.has("Adm2a:bill.manage") || ctx.has("Adm2b:payment.take");
    rsx! {
        if let Some(e) = err() { div { class: "card notice", "{e}" } }
        div { class: "card",
            h3 { "Bills" }
            if bills.read().is_empty() { p { class: "muted", "No bills" } }
            BillTable { bills: bills.read().clone(), show_patient: false }
            if ctx.has("Adm2a:bill.manage") { AddCharge { patient_id: id.clone(), ondone: move |_| tick += 1 } }
        }
        if can_view_bill { Deposits { key: "dep{tick}", patient_id: id.clone(), ondone: move |_| tick += 1 } }
        if can_view_bill { if let Some(b) = OPEN_BILL() { BillView { key: "{b}{tick}", id: b, ondone: move |_| tick += 1 } } }
    }
}

#[component]
fn BillTable(bills: Vec<Value>, show_patient: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let can_open = ctx.has("Adm2a:bill.manage") || ctx.has("Adm2b:payment.take");
    rsx! {
        if !bills.is_empty() {
            table { class: "table board",
                thead { tr { th { "Bill" } if show_patient { th { "Patient" } } th { "Status" } th { class: "r", "Total" } th { class: "r", "Paid" } th { class: "r", "Due" } } }
                tbody {
                    for b in bills.iter() {
                        {
                            let id = b.str_("id");
                            let pid = b.str_("patientId");
                            rsx! {
                                tr { key: "{id}", class: if can_open { "clickable" } else { "" }, onclick: move |_| if can_open { *OPEN_BILL.write() = Some(id.clone()) },
                                    td { strong { {b.str_("billNo")} } div { class: "small muted", {short_time(b.ostr("createdAt").as_deref())} } }
                                    if show_patient { td { button { class: "link", onclick: move |e| { e.stop_propagation(); ctx.go(Route::Patient(pid.clone())); }, {b.str_("patientLabel")} } div { class: "small muted", {b.str_("uhid")} } } }
                                    td { span { class: if b.str_("status") == "open" { "badge badge-warn" } else if b.str_("status") == "void" { "badge badge-muted" } else { "badge badge-ok" }, {b.str_("status")} }
                                        if b.str_("payer") != "self" { " " span { class: "badge", {b.str_("payer")} } } }
                                    td { class: "r", {rupees(b.int("net"))} }
                                    td { class: "r", {rupees(b.int("paid"))} }
                                    td { class: "r", strong { class: if b.int("balance") > 0 { "text-danger" } else { "" }, {rupees(b.int("balance"))} } }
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
fn AddCharge(patient_id: String, ondone: EventHandler<()>) -> Element {
    let mut services = use_signal(Vec::<Value>::new);
    let mut sid = use_signal(String::new);
    let mut desc = use_signal(String::new);
    let mut price = use_signal(|| None::<f64>);
    let mut qty = use_signal(|| Some(1.0));
    let mut tax = use_signal(|| None::<f64>);
    // Tax is asked for only where the hospital has given its GSTIN (IT → Hospital).
    let taxed = crate::print::HOSPITAL.read().ostr("gstin").is_some_and(|g| g.trim().len() > 8);
    let act = use_act();
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/services").await {
                services.set(r.arr("services").into_iter().filter(|s| s.flag("active")).collect());
            }
        });
    });
    let add = move |_| {
        let mut body = json!({ "qty": qty().unwrap_or(1.0) });
        if sid.read().is_empty() {
            body["description"] = json!(desc.read().trim());
            body["price"] = json!(price());
            if let Some(t) = tax().filter(|t| *t > 0.0) { body["taxPct"] = json!(t); }
        } else {
            body["serviceId"] = json!(sid());
        }
        let pid = patient_id.clone();
        spawn(async move {
            if act.run(Some("Charged"), api::post(&format!("/v1/patients/{pid}/charges"), body)).await.is_some() {
                desc.set(String::new());
                price.set(None);
                ondone.call(());
            }
        });
    };
    rsx! {
        div { class: "inline-form",
            select { value: "{sid}", onchange: move |e| sid.set(e.value()),
                option { value: "", "Other charge…" }
                for s in services.read().iter() { option { key: "{s.str_(\"id\")}", value: s.str_("id"), selected: sid().to_string() == s.str_("id"), {format!("{} — {}", s.str_("name"), rupees(s.int("pricePaise")))} } }
            }
            if sid.read().is_empty() {
                input { class: "grow", placeholder: "Description", value: "{desc}", oninput: move |e| desc.set(e.value()) }
                NumField { label: "₹", value: price(), onchange: move |x| price.set(x), min: 0.0 }
                if taxed { NumField { label: "Tax %", value: tax(), onchange: move |x| tax.set(x), min: 0.0 } }
            }
            NumField { label: "Qty", value: qty(), onchange: move |x| qty.set(x), min: 0.01 }
            button { class: "btn btn-sm", disabled: act.busy() || (sid.read().is_empty() && (desc.read().trim().len() < 2 || price().is_none())), onclick: add, "+ Charge" }
            ActStatus { act }
        }
    }
}

#[component]
fn BillView(id: String, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let id_sig = use_signal(|| id.clone());
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut amount = use_signal(|| None::<f64>);
    let mut mode = use_signal(|| "cash".to_string());
    let mut reference = use_signal(String::new);
    let mut payer = use_signal(String::new);
    let mut payer_ref = use_signal(String::new);
    let mut deposit = use_signal(|| 0i64);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/bills/{}", id_sig())).await {
            if let Ok(dep) = api::get(&format!("/v1/patients/{}/deposits", r["bill"].str_("patientId"))).await {
                deposit.set(dep.int("balance"));
            }
            amount.set(Some(r["bill"].int("balance").max(0) as f64 / 100.0));
            payer.set(r["bill"].str_("payer"));
            payer_ref.set(r["bill"].str_("payerRef"));
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let b = d["bill"].clone();
    let manage = ctx.has("Adm2a:bill.manage") && b.str_("status") == "open";
    let take = ctx.has("Adm2b:payment.take") && b.str_("status") != "void";
    let done = move || {
        tick += 1;
        ondone.call(());
    };
    let done2 = done.clone();
    let (i1, i2, i3, i4) = (id.clone(), id.clone(), id.clone(), id.clone());
    let print_data = d.clone();
    rsx! {
        div { class: "card bill-view",
            div { class: "card-head",
                h3 { {format!("Bill {} · {}", b.str_("billNo"), b.str_("patientLabel"))} }
                div { class: "actions",
                    crate::print::PrintButton { kind: "bill".to_string(), data: print_data }
                    button { class: "btn btn-sm", onclick: move |_| *OPEN_BILL.write() = None, "Close" }
                }
            }
            table { class: "table dense",
                thead { tr { th { "Item" } th { class: "r", "Qty" } th { class: "r", "Rate" } th { class: "r", "Amount" } th { class: "r", "Discount" } th {} } }
                tbody {
                    for l in d.arr("lines") {
                        {
                            let lid = l.str_("id");
                            let lid2 = lid.clone();
                            let removed = !l["removedAt"].is_null();
                            rsx! {
                                tr { key: "{lid}", class: if removed { "row-dim" } else { "" }, title: format!("{} · {}", human(&l.str_("source")), l.str_("addedBy")),
                                    td { {l.str_("description")} if l.int("taxPaise") > 0 && !removed { span { class: "small muted", {format!(" + {}% tax {}", l.num("taxPct").unwrap_or(0.0), rupees(l.int("taxPaise")))} } } if removed { span { class: "small muted", {format!(" (removed: {})", l.str_("removedReason"))} } } }
                                    td { class: "r", {l.num("qty").unwrap_or(1.0).to_string()} }
                                    td { class: "r", {rupees(l.int("unitPaise"))} }
                                    td { class: "r", {rupees(l.int("amount"))} }
                                    td { class: "r", if l.int("discountPaise") > 0 { span { title: l.str_("discountReason"), {rupees(l.int("discountPaise"))} } } }
                                    td {
                                        if manage && !removed {
                                            ReasonButton { label: "Discount", placeholder: "amount; reason (e.g. 100; senior citizen)", min: 4, onsubmit: move |t: String| {
                                                let (amt, why) = t.split_once(';').map(|(a, b)| (a.trim().parse::<f64>().ok(), b.trim().to_string())).unwrap_or((None, String::new()));
                                                let lid = lid.clone();
                                                let mut d = done.clone();
                                                spawn(async move {
                                                    let Some(a) = amt else { act.fail("Write: amount; reason"); return };
                                                    if act.run(Some("Discount given"), api::post(&format!("/v1/bill-lines/{lid}/discount"), json!({ "amount": a, "reason": why }))).await.is_some() { d(); }
                                                });
                                            } }
                                            ReasonButton { label: "Remove", placeholder: "Why remove?", min: 3, onsubmit: move |r: String| { let lid = lid2.clone(); let mut d = done.clone(); spawn(async move {
                                                if act.run(Some("Removed"), api::post(&format!("/v1/bill-lines/{lid}/remove"), json!({ "reason": r }))).await.is_some() { d(); } }); } }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                tfoot {
                    tr { th { colspan: 3, class: "r", "Total" } th { class: "r", {rupees(b.int("gross"))} } th { class: "r", {rupees(b.int("discount"))} } th {} }
                    if b.int("tax") > 0 { tr { th { colspan: 3, class: "r", "Tax" } th { class: "r", {rupees(b.int("tax"))} } th {} th {} } }
                    tr { th { colspan: 3, class: "r", "Net · paid" } th { class: "r", {rupees(b.int("net"))} } th { class: "r", {rupees(b.int("paid"))} } th {} }
                    tr { th { colspan: 3, class: "r", "Due" } th { class: "r", strong { {rupees(b.int("balance"))} } } th {} th {} }
                }
            }
            if !d.arr("payments").is_empty() {
                h4 { "Payments" }
                for y in d.arr("payments") {
                    div { key: "{y.str_(\"id\")}", class: "hist small",
                        strong { {y.str_("receiptNo")} } {format!(" · {} · {} · {}{} · {} ", rupees(y.int("amountPaise")), y.str_("mode"), short_time(y.ostr("takenAt").as_deref()),
                            y.ostr("reference").map(|r| format!(" · {r}")).unwrap_or_default(), y.str_("takenBy"))}
                        crate::print::PrintButton { kind: "receipt".to_string(), data: json!({ "bill": d["bill"].clone(), "payment": y.clone() }), label: "Receipt".to_string() }
                    }
                }
            }
            if manage {
                div { class: "inline-form",
                    select { value: "{payer}", onchange: move |e| payer.set(e.value()), for p in ["self", "insurance", "scheme", "free"] { option { key: "{p}", value: "{p}", selected: payer().to_string() == p.to_string(), {match p { "self" => "Self pay", "insurance" => "Insurance", "scheme" => "Govt scheme (e.g. PM-JAY)", _ => "Free" }} } } }
                    if payer() == "insurance" || payer() == "scheme" { input { placeholder: "Policy / card no.", value: "{payer_ref}", oninput: move |e| payer_ref.set(e.value()) } }
                    button { class: "btn btn-sm", onclick: move |_| { let id = i1.clone(); let mut d = done2.clone(); let body = json!({ "payer": payer(), "payerRef": payer_ref() }); spawn(async move {
                        if act.run(Some("Payer saved"), api::post(&format!("/v1/bills/{id}/payer"), body)).await.is_some() { d(); } }); }, "Set payer" }
                    ConfirmButton { label: "Make final", class: "btn btn-sm", question: "No more charges on this bill?", onconfirm: move |_| { let id = i2.clone(); let mut d = done.clone(); spawn(async move {
                        if act.run(Some("Final"), api::post(&format!("/v1/bills/{id}/finalize"), json!({}))).await.is_some() { d(); } }); } }
                    ReasonButton { label: "Cancel bill", placeholder: "Reason", min: 5, onsubmit: move |r: String| { let id = i3.clone(); let mut d = done.clone(); spawn(async move {
                        if act.run(Some("Cancelled"), api::post(&format!("/v1/bills/{id}/void"), json!({ "reason": r }))).await.is_some() { d(); } }); } }
                }
            }
            if take {
                div { class: "inline-form pay-row",
                    NumField { label: "Amount ₹", value: amount(), onchange: move |x| amount.set(x), min: 0.0 }
                    div { class: "seg", for m in ["cash", "upi", "card", "insurance", "deposit", "refund"].into_iter().filter(|m| *m != "deposit" || deposit() > 0) { button { key: "{m}", class: if mode() == m { "on" } else { "" }, onclick: move |_| mode.set(m.to_string()), {m.to_uppercase()} } } }
                    if mode() == "deposit" { span { class: "small muted", {format!("{} left in the deposit", rupees(deposit()))} } }
                    else if mode() != "cash" { input { placeholder: "Transaction / claim no.", value: "{reference}", oninput: move |e| reference.set(e.value()) } }
                    button { class: "btn btn-primary", disabled: amount().is_none_or(|a| a <= 0.0) || act.busy(), onclick: move |_| {
                        let id = i4.clone();
                        let mut d = done.clone();
                        let mut body = json!({ "amount": amount(), "mode": mode() });
                        if !reference.read().trim().is_empty() && mode() != "deposit" { body["reference"] = json!(reference.read().trim()); }
                        spawn(async move {
                            if let Some(r) = act.run(None, api::post(&format!("/v1/bills/{id}/payments"), body)).await {
                                let mut ok = act.ok;
                                ok.set(Some(format!("Receipt {} · due now {}", r.str_("receiptNo"), rupees(r.int("balance")))));
                                reference.set(String::new());
                                d();
                            }
                        });
                    }, if mode() == "refund" { "Refund" } else { "Take payment" } }
                }
            }
            ActStatus { act }
        }
    }
}

/// Adm2a / Adm2b: bills list (open, due, all) and the open bill.
#[component]
pub fn BillsScreen(payments: bool) -> Element {
    let mut status = use_signal(move || if payments { "due".to_string() } else { "open".to_string() });
    let mut q = use_signal(String::new);
    let mut bills = use_signal(Vec::<Value>::new);
    let mut summary = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let ctx = use_context::<Ctx>();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get(&format!("/v1/bills?status={}&q={}", status(), crate::patients::encode(&q()))).await {
            bills.set(r.arr("bills"));
        }
        if payments && ctx.has("Adm2b:payment.take") {
            if let Ok(r) = api::get("/v1/payments/summary").await {
                summary.set(Some(r));
            }
        }
    });
    rsx! {
        if let Some(s) = summary() {
            div { class: "card stat-row",
                div { class: "stat", strong { {rupees(s.int("total"))} } span { "Collected today" } }
                for m in s.arr("byMode") { div { key: "{m.str_(\"mode\")}", class: "stat", strong { {rupees(m.int("total"))} } span { {format!("{} ({})", if m.str_("mode") == "deposit" { "FROM DEPOSIT".to_string() } else { m.str_("mode").to_uppercase() }, m.int("count"))} } } }
                if s.int("depositsTotal") != 0 { div { class: "stat", title: "Deposits taken today, less deposits given back", strong { {rupees(s.int("depositsTotal"))} } span { "DEPOSITS" } } }
            }
        }
        div { class: "card",
            div { class: "card-head",
                h3 { if payments { "Payments due" } else { "Bills" } }
                div { class: "inline-form",
                    input { r#type: "search", placeholder: "Bill no., UHID or name", value: "{q}", oninput: move |e| q.set(e.value()) }
                    div { class: "seg", for (k, l) in [("open", "Open"), ("due", "Due"), ("final", "Final"), ("all", "All")] {
                        button { key: "{k}", class: if status() == k { "on" } else { "" }, onclick: move |_| status.set(k.to_string()), "{l}" } } }
                }
            }
            if bills.read().is_empty() { p { class: "muted", "No bills" } }
            BillTable { bills: bills.read().clone(), show_patient: true }
        }
        if let Some(b) = OPEN_BILL() { BillView { key: "{b}", id: b, ondone: move |_| tick += 1 } }
    }
}

/// Adm2a: services and prices (visit fees charged automatically show their section).
#[component]
pub fn PriceList() -> Element {
    let ctx = use_context::<Ctx>();
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut code = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut cat = use_signal(String::new);
    let mut price = use_signal(|| None::<f64>);
    let mut auto = use_signal(String::new);
    let mut tax = use_signal(|| None::<f64>);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/services").await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let manage = ctx.has("Adm2a:bill.manage");
    rsx! {
        div { class: "card",
            h3 { "Prices" }
            table { class: "table dense",
                thead { tr { th { "Code" } th { "Service" } th { "Group" } th { class: "r", "Price" } th { class: "r", "Tax % " Info { text: "GST charged on top of the price. Most treatment is exempt: leave it at 0 unless your accountant says the service is taxed.".to_string() } } th { "Charged automatically" } th {} } }
                tbody {
                    for s in d.arr("services") {
                        {
                            let sid = s.str_("id");
                            let active = s.flag("active");
                            let (p, au) = (s.int("pricePaise") as f64 / 100.0, s.ostr("autoUnitCode"));
                            rsx! {
                                tr { key: "{sid}", class: if active { "" } else { "row-dim" },
                                    td { class: "code", {s.str_("code")} } td { {s.str_("name")} } td { {s.str_("category")} } td { class: "r", {rupees(s.int("pricePaise"))} }
                                    td { class: "r", {s.num("taxPct").filter(|t| *t > 0.0).map(|t| t.to_string()).unwrap_or_default()} }
                                    td { {au.as_ref().map(|u| format!("on arrival in {}", crate::placement::unit_name(&ctx, u))).unwrap_or_default()} }
                                    td { if manage {
                                        ReasonButton { label: "Price", placeholder: "New price in ₹", min: 1, onsubmit: move |t: String| { let sid = sid.clone(); let au = au.clone(); spawn(async move {
                                            let Ok(x) = t.trim().parse::<f64>() else { act.fail("Enter a number"); return };
                                            if act.run(Some("Price changed"), api::post(&format!("/v1/services/{sid}"), json!({ "price": x, "active": active, "autoUnitCode": au }))).await.is_some() { tick += 1; }
                                        }); } }
                                        {
                                            let (sid3, au3) = (s.str_("id"), s.ostr("autoUnitCode"));
                                            rsx! { ReasonButton { label: "Tax", placeholder: "Tax percent (0 for none)", min: 1, onsubmit: move |t: String| { let sid = sid3.clone(); let au = au3.clone(); spawn(async move {
                                                let Ok(x) = t.trim().trim_end_matches('%').parse::<f64>() else { act.fail("Enter a number"); return };
                                                if act.run(Some("Tax changed"), api::post(&format!("/v1/services/{sid}"), json!({ "price": p, "active": active, "autoUnitCode": au, "taxPct": x }))).await.is_some() { tick += 1; }
                                            }); } } }
                                        }
                                        {
                                            let sid2 = s.str_("id");
                                            let au2 = s.ostr("autoUnitCode");
                                            rsx! { button { class: "link small", onclick: move |_| { let sid = sid2.clone(); let au = au2.clone(); spawn(async move {
                                                if act.run(None, api::post(&format!("/v1/services/{sid}"), json!({ "price": p, "active": !active, "autoUnitCode": au }))).await.is_some() { tick += 1; } }); },
                                                if active { "Stop" } else { "Use" } } }
                                        }
                                    } }
                                }
                            }
                        }
                    }
                }
            }
            if manage {
                div { class: "inline-form",
                    input { placeholder: "CODE", size: 10, value: "{code}", oninput: move |e| code.set(e.value().to_uppercase()) }
                    input { class: "grow", placeholder: "Service", value: "{name}", oninput: move |e| name.set(e.value()) }
                    input { placeholder: "Group", size: 12, value: "{cat}", oninput: move |e| cat.set(e.value()) }
                    NumField { label: "₹", value: price(), onchange: move |x| price.set(x), min: 0.0 }
                    NumField { label: "Tax %", value: tax(), onchange: move |x| tax.set(x), min: 0.0 }
                    select { value: "{auto}", onchange: move |e| auto.set(e.value()),
                        option { value: "", "Not automatic" }
                        for s in ctx.all_subs().into_iter().filter(|s| s.str_("code").starts_with("Med")) { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: auto().to_string() == s.str_("code"), {format!("Auto on arrival: {}", s.str_("name"))} } }
                    }
                    button { class: "btn btn-sm", disabled: act.busy() || name.read().trim().len() < 2 || price().is_none(), onclick: move |_| {
                        let body = json!({ "code": code(), "name": name(), "category": if cat.read().trim().is_empty() { "Other".to_string() } else { cat() }, "price": price(), "taxPct": tax().unwrap_or(0.0),
                            "autoUnitCode": if auto.read().is_empty() { Value::Null } else { json!(auto()) } });
                        spawn(async move { if act.run(Some("Added"), api::post("/v1/services", body)).await.is_some() { code.set(String::new()); name.set(String::new()); price.set(None); tax.set(None); tick += 1; } });
                    }, "+ Service" }
                }
            }
            ActStatus { act }
            h4 { "Tests and scans" }
            div { class: "price-chips",
                for o in d.arr("orderables") { span { key: "{o.str_(\"code\")}", class: "badge", {format!("{} {}", o.str_("name"), rupees(o.int("pricePaise")))} } }
            }
        }
    }
}

/// Deposits (advances): money taken before the bill is ready. It pays bills later; what is left is given back.
#[component]
fn Deposits(patient_id: String, ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let pid = use_signal(|| patient_id.clone());
    let mut data = use_signal(|| None::<Value>);
    let mut amount = use_signal(|| None::<f64>);
    let mut mode = use_signal(|| "cash".to_string());
    let mut reference = use_signal(String::new);
    let mut note = use_signal(String::new);
    let mut open = use_signal(|| false);
    let act = use_act();
    let _load = use_resource(move || async move {
        if let Ok(r) = api::get(&format!("/v1/patients/{}/deposits", pid())).await {
            data.set(Some(r));
        }
    });
    let Some(d) = data() else { return rsx! {} };
    let can_take = ctx.has("Adm2b:payment.take");
    let entries = d.arr("entries");
    let (label, uhid) = (d.str_("patientLabel"), d.str_("uhid"));
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Deposit " Info { text: "An advance taken before the bill is ready. Use it to pay a bill (choose DEPOSIT when taking the payment); give back what is left.".to_string() } }
                span { class: if d.int("balance") > 0 { "badge badge-ok" } else { "badge badge-muted" }, {format!("{} left", rupees(d.int("balance")))} }
                ActStatus { act }
                if can_take && !open() { button { class: "btn btn-sm", onclick: move |_| open.set(true), "+ Deposit" } }
            }
            if open() {
                div { class: "inline-form pay-row",
                    NumField { label: "Amount ₹", value: amount(), onchange: move |x| amount.set(x), min: 0.0 }
                    div { class: "seg", for m in ["cash", "upi", "card", "refund"].into_iter().filter(|m| *m != "refund" || d.int("balance") > 0) { button { key: "{m}", class: if mode() == m { "on" } else { "" }, onclick: move |_| mode.set(m.to_string()), {if m == "refund" { "GIVE BACK".to_string() } else { m.to_uppercase() }} } } }
                    if mode() == "upi" || mode() == "card" { input { placeholder: "Transaction no.", value: "{reference}", oninput: move |e| reference.set(e.value()) } }
                    input { placeholder: "Note", value: "{note}", maxlength: 200, oninput: move |e| note.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy() || amount().is_none_or(|a| a <= 0.0), onclick: move |_| {
                        let mut body = json!({ "amount": amount(), "mode": mode() });
                        if !reference.read().trim().is_empty() && mode() != "cash" && mode() != "refund" { body["reference"] = json!(reference.read().trim()); }
                        if !note.read().trim().is_empty() { body["note"] = json!(note.read().trim()); }
                        spawn(async move {
                            if let Some(r) = act.run(None, api::post(&format!("/v1/patients/{}/deposits", pid()), body)).await {
                                crate::print::print_html(crate::print::render("deposit", &r));
                                ondone.call(());
                            }
                        });
                    }, if mode() == "refund" { "Give back, print" } else { "Take, print" } }
                    button { class: "btn btn-sm", onclick: move |_| open.set(false), "Close" }
                }
            }
            for e in entries.iter() {
                {
                    let mut page = e.clone();
                    page["patientLabel"] = json!(label.clone());
                    page["uhid"] = json!(uhid.clone());
                    rsx! {
                        div { key: "{e.str_(\"id\")}", class: "hist small",
                            strong { {e.str_("receiptNo")} } {format!(" · {} · {} · {}{}{} · {} ", rupees(e.int("amountPaise")), if e.str_("mode") == "refund" { "given back".to_string() } else { e.str_("mode") }, short_time(e.ostr("takenAt").as_deref()),
                                e.ostr("reference").map(|r| format!(" · {r}")).unwrap_or_default(), e.ostr("note").map(|r| format!(" · {r}")).unwrap_or_default(), e.str_("takenBy"))}
                            crate::print::PrintButton { kind: "deposit".to_string(), data: page, label: "Receipt".to_string() }
                        }
                    }
                }
            }
            for u in d.arr("used") {
                div { key: "{u.str_(\"receiptNo\")}", class: "hist small muted", {format!("{} used for bill {} · receipt {}", rupees(u.int("amountPaise")), u.str_("billNo"), u.str_("receiptNo"))} }
            }
        }
    }
}
