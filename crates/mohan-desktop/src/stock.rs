//! Stores and pharmacy stock (features modelled on OpenMRS stock management): stock on hand by batch and
//! expiry (Adm4c), reorder list (Adm4b), issue to a section and reported drug reactions (Adm4d).
use crate::api::{self, J, human, short_time};
use crate::app::{Ctx, Route};
use crate::med1::common::{ActStatus, ConfirmButton, NumField, ReasonButton, use_act};
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::{Value, json};

fn use_stock(tick: Signal<u64>) -> Signal<Option<Value>> {
    let mut data = use_signal(|| None::<Value>);
    let _load = use_resource(move || async move {
        let _ = tick();
        if let Ok(r) = api::get("/v1/stock").await {
            data.set(Some(r));
        }
    });
    data
}

#[component]
pub fn StockScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let mut tick = use_signal(|| 0u64);
    let data = use_stock(tick);
    let mut filter = use_signal(String::new);
    let mut ledger = use_signal(|| None::<(String, Vec<Value>)>);
    let manage = ctx.has("Adm4c:stock.manage");
    let act = use_act();
    let Some(d) = data() else { return rsx! {} };
    let f = filter.read().to_lowercase();
    let items: Vec<Value> = d.arr("items").into_iter().filter(|i| f.is_empty() || i.str_("name").to_lowercase().contains(&f) || i.str_("code").to_lowercase().contains(&f)).collect();
    let low = d.arr("items").iter().filter(|i| i.flag("low")).count();
    let expiring = d.arr("items").iter().filter(|i| i.flag("expiringSoon")).count();
    let today = d.str_("today");
    rsx! {
        div { class: "card stat-row",
            div { class: "stat", strong { {d.arr("items").len().to_string()} } span { "Items" } }
            div { class: "stat", strong { class: if low > 0 { "text-danger" } else { "" }, "{low}" } span { "Low stock" } }
            div { class: "stat", strong { "{expiring}" } span { "Expire in 90 days" } }
        }
        if manage { ReceiveForm { items: d.arr("items"), ondone: move |_| tick += 1 } }
        div { class: "card",
            div { class: "card-head", h3 { "Stock" } input { r#type: "search", placeholder: "Filter", value: "{filter}", oninput: move |e| filter.set(e.value()) } ActStatus { act } }
            table { class: "table dense",
                thead { tr { th { "Item" } th { class: "r", "On hand" } th { class: "r", "Reorder at" } th { "Batches (expiry)" } th { class: "r", "Price" } th {} } }
                tbody {
                    for i in items.iter() {
                        {
                            let iid = i.str_("id");
                            let (i2, name) = (iid.clone(), i.str_("name"));
                            rsx! {
                                tr { key: "{iid}", class: if i.flag("low") { "row-warn" } else { "" },
                                    td { strong { {format!("{} {}", i.str_("name"), i.str_("strength"))} } div { class: "small muted", {format!("{} · {}", i.str_("code"), human(&i.str_("itemType")))} } }
                                    td { class: "r", strong { {format!("{} {}", i.num("onHand").unwrap_or(0.0), i.str_("baseUnit"))} } if i.flag("low") { " " span { class: "badge badge-bad", "low" } } }
                                    td { class: "r", {i.num("reorderLevel").map(|r| r.to_string()).unwrap_or_default()} }
                                    td { class: "small",
                                        for b in i.arr("batches") {
                                            {
                                                let bid = b.str_("id");
                                                let exp = b.str_("expiryDate");
                                                let expired = !exp.is_empty() && exp < today;
                                                let (b2, b3) = (bid.clone(), bid.clone());
                                                rsx! {
                                                    div { key: "{bid}", class: if expired { "text-danger" } else { "" },
                                                        {format!("{} · {} · {}", b.str_("batchNo"), if exp.is_empty() { "no expiry".to_string() } else { exp.clone() }, b.num("qty").unwrap_or(0.0))}
                                                        if manage {
                                                            " " ReasonButton { label: "Count", class: "link small", placeholder: "counted qty; reason", min: 3, onsubmit: move |t: String| {
                                                                let (n, why) = t.split_once(';').map(|(a, b)| (a.trim().parse::<f64>().ok(), b.trim().to_string())).unwrap_or((t.trim().parse::<f64>().ok(), "stock-take".into()));
                                                                let bid = b2.clone();
                                                                spawn(async move {
                                                                    let Some(n) = n else { act.fail("Write: counted qty; reason"); return };
                                                                    if let Some(r) = act.run(None, api::post("/v1/stock/adjust", json!({ "batchId": bid, "countedQty": n, "reason": if why.len() < 3 { "stock-take".to_string() } else { why } }))).await {
                                                                        let mut ok = act.ok; ok.set(Some(format!("Counted · difference {}", r["difference"]))); tick += 1;
                                                                    }
                                                                });
                                                            } }
                                                            if expired { " " ConfirmButton { label: "Write off", class: "link small", question: "Write off this expired batch?",
                                                                onconfirm: move |_| { let bid = b3.clone(); spawn(async move { if act.run(Some("Written off"), api::post("/v1/stock/expire", json!({ "batchId": bid }))).await.is_some() { tick += 1; } }); } } }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    td { class: "r", {i.ostr("pricePaise").map(|_| rupees(i.int("pricePaise"))).unwrap_or_default()}
                                        if manage {
                                            {
                                                let i3 = iid.clone();
                                                rsx! { " " ReasonButton { label: "₹", class: "link small", placeholder: "Selling price ₹ per unit", min: 1, onsubmit: move |t: String| { let id = i3.clone(); spawn(async move {
                                                    let Ok(x) = t.trim().parse::<f64>() else { act.fail("Enter a number"); return };
                                                    if act.run(Some("Price set"), api::post(&format!("/v1/stock/items/{id}/price"), json!({ "price": x }))).await.is_some() { tick += 1; } }); } } }
                                            }
                                        }
                                    }
                                    td { button { class: "link small", onclick: move |_| { let (id, name) = (i2.clone(), name.clone()); spawn(async move {
                                        if let Ok(r) = api::get(&format!("/v1/stock/items/{id}/ledger")).await { ledger.set(Some((name, r.arr("entries")))); } }); }, "History" } }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some((name, entries)) = ledger() {
            div { class: "card",
                div { class: "card-head", h3 { {format!("History · {name}")} } button { class: "btn btn-sm", onclick: move |_| ledger.set(None), "Close" } }
                table { class: "table dense",
                    thead { tr { th { "When" } th { "What" } th { "Batch" } th { class: "r", "Qty" } th { "Details" } th { "By" } } }
                    tbody {
                        for e in entries.iter() {
                            tr { key: "{e.str_(\"id\")}",
                                td { class: "small", {short_time(e.ostr("at").as_deref())} } td { {human(&e.str_("kind"))} } td { {e.str_("batchNo")} }
                                td { class: "r", {e.num("qty").unwrap_or(0.0).to_string()} }
                                td { class: "small", {[e.ostr("unitCode").map(|u| format!("to {}", crate::placement::unit_name(&ctx, &u))), e.ostr("orderNo"), e.ostr("supplier"), e.ostr("reason")].into_iter().flatten().collect::<Vec<_>>().join(" · ")} }
                                td { class: "small", {e.str_("by")} }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ReceiveForm(items: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut item = use_signal(String::new);
    let mut batch = use_signal(String::new);
    let mut expiry = use_signal(String::new);
    let mut qty = use_signal(|| None::<f64>);
    let mut cost = use_signal(|| None::<f64>);
    let mut supplier = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Receive" }
            div { class: "inline-form",
                select { class: "grow", value: "{item}", onchange: move |e| item.set(e.value()),
                    option { value: "", "Item…" }
                    for i in items.iter() { option { key: "{i.str_(\"id\")}", value: i.str_("id"), {format!("{} {} ({})", i.str_("name"), i.str_("strength"), i.str_("code"))} } }
                }
                input { placeholder: "Batch no.", size: 10, value: "{batch}", oninput: move |e| batch.set(e.value()) }
                label { "Expiry " input { r#type: "date", value: "{expiry}", oninput: move |e| expiry.set(e.value()) } }
                NumField { label: "Qty", value: qty(), onchange: move |x| qty.set(x), min: 0.01 }
                NumField { label: "Cost ₹", value: cost(), onchange: move |x| cost.set(x), min: 0.0 }
                input { placeholder: "Supplier", value: "{supplier}", oninput: move |e| supplier.set(e.value()) }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || item.read().is_empty() || batch.read().trim().is_empty() || qty().is_none(), onclick: move |_| {
                    let body = json!({ "itemId": item(), "batchNo": batch.read().trim(), "expiryDate": if expiry.read().is_empty() { Value::Null } else { json!(expiry()) },
                        "qty": qty(), "unitCost": cost(), "supplier": if supplier.read().trim().is_empty() { Value::Null } else { json!(supplier.read().trim()) } });
                    spawn(async move { if act.run(Some("Received"), api::post("/v1/stock/receive", body)).await.is_some() { batch.set(String::new()); qty.set(None); ondone.call(()); } });
                }, "Receive" }
                ActStatus { act }
            }
        }
    }
}

/// Adm4b: what to buy — items at or below their reorder level, with a suggested quantity.
#[component]
pub fn ReorderScreen() -> Element {
    let mut items = use_signal(|| None::<Vec<Value>>);
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/stock/reorder").await {
                items.set(Some(r.arr("items")));
            }
        });
    });
    let Some(list) = items() else { return rsx! {} };
    let csv: String = std::iter::once("code,item,on_hand,reorder_level,used_30_days,suggested\n".to_string())
        .chain(list.iter().map(|i| format!("{},{},{},{},{},{}\n", i.str_("code"), i.str_("name").replace(',', " "), i.num("onHand").unwrap_or(0.0),
            i.num("reorderLevel").unwrap_or(0.0), i.num("used30d").unwrap_or(0.0), i.num("suggested").unwrap_or(0.0))))
        .collect();
    let act = use_act();
    rsx! {
        div { class: "card",
            div { class: "card-head", h3 { "To order " span { class: "badge", {list.len().to_string()} } }
                button { class: "btn btn-sm", disabled: list.is_empty(), onclick: move |_| { let csv = csv.clone(); spawn(async move {
                    match crate::platform::save_text_file("Save purchase list", "purchase-list.csv", &csv).await {
                        Ok(Some(p)) => { let mut ok = act.ok; ok.set(Some(format!("Saved {p}"))); }
                        Ok(None) => {}
                        Err(e) => act.fail(e),
                    } }); }, "Save list (CSV)" }
                ActStatus { act }
            }
            if list.is_empty() { p { class: "muted", "Nothing below its reorder level" } }
            table { class: "table dense",
                thead { tr { th { "Item" } th { class: "r", "On hand" } th { class: "r", "Reorder at" } th { class: "r", "Used (30 days)" } th { class: "r", "Suggested" } } }
                tbody {
                    for i in list.iter() {
                        tr { key: "{i.str_(\"id\")}",
                            td { strong { {i.str_("name")} } span { class: "muted small", {format!(" {}", i.str_("code"))} } }
                            td { class: "r", {format!("{} {}", i.num("onHand").unwrap_or(0.0), i.str_("baseUnit"))} }
                            td { class: "r", {i.num("reorderLevel").unwrap_or(0.0).to_string()} }
                            td { class: "r", {i.num("used30d").unwrap_or(0.0).to_string()} }
                            td { class: "r", strong { {i.num("suggested").unwrap_or(0.0).to_string()} } }
                        }
                    }
                }
            }
        }
    }
}

/// Adm4d: issue stock to a section.
#[component]
pub fn IssueForm() -> Element {
    let ctx = use_context::<Ctx>();
    let tick = use_signal(|| 0u64);
    let data = use_stock(tick);
    let mut item = use_signal(String::new);
    let mut qty = use_signal(|| None::<f64>);
    let mut unit = use_signal(String::new);
    let act = use_act();
    let Some(d) = data() else { return rsx! {} };
    rsx! {
        div { class: "card",
            h3 { "Issue to a section" }
            div { class: "inline-form",
                select { class: "grow", value: "{item}", onchange: move |e| item.set(e.value()),
                    option { value: "", "Item…" }
                    for i in d.arr("items") { option { key: "{i.str_(\"id\")}", value: i.str_("id"), {format!("{} {} — {} in stock", i.str_("name"), i.str_("strength"), i.num("onHand").unwrap_or(0.0))} } }
                }
                NumField { label: "Qty", value: qty(), onchange: move |x| qty.set(x), min: 0.01 }
                select { value: "{unit}", onchange: move |e| unit.set(e.value()),
                    option { value: "", "To section…" }
                    for s in ctx.all_subs() { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: unit().to_string() == s.str_("code"), {s.str_("name")} } }
                }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || item.read().is_empty() || unit.read().is_empty() || qty().is_none(), onclick: move |_| {
                    let body = json!({ "itemId": item(), "qty": qty(), "unitCode": unit() });
                    let mut tick = tick;
                    spawn(async move {
                        if let Some(r) = act.run(None, api::post("/v1/stock/issue", body)).await {
                            let b: Vec<String> = r.arr("batches").iter().map(|b| format!("{} × {}", b.str_("batchNo"), b.num("qty").unwrap_or(0.0))).collect();
                            let mut ok = act.ok; ok.set(Some(format!("Issued from {}", b.join(", "))));
                            qty.set(None);
                            tick += 1;
                        }
                    });
                }, "Issue" }
                ActStatus { act }
            }
        }
    }
}

/// Drug reactions reported anywhere in the hospital (pharmacovigilance).
#[component]
pub fn ReactionsList() -> Element {
    let ctx = use_context::<Ctx>();
    let mut rows = use_signal(Vec::<Value>::new);
    use_hook(move || {
        spawn(async move {
            if let Ok(r) = api::get("/v1/reactions").await {
                rows.set(r.arr("reactions"));
            }
        });
    });
    rsx! {
        div { class: "card",
            h3 { "Drug reactions " span { class: "badge", {rows.read().len().to_string()} } }
            if rows.read().is_empty() { p { class: "muted", "None reported" } }
            for r in rows.read().iter() {
                {
                    let pid = r.str_("patientId");
                    rsx! {
                        div { key: "{r.str_(\"id\")}", class: "hist small",
                            span { class: "badge badge-warn", {human(&r.str_("severity"))} } " " strong { {r.str_("drug")} } {format!(" — {} · ", r.str_("reaction"))}
                            button { class: "link", onclick: move |_| ctx.go(Route::Patient(pid.clone())), {r.str_("patientLabel")} }
                            span { class: "muted", {format!(" · {} · {} · {}", human(&r.str_("outcome")), short_time(r.ostr("reportedAt").as_deref()), r.str_("reportedBy"))} }
                        }
                    }
                }
            }
        }
    }
}
