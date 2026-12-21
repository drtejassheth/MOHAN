//! Staff area: hiring (openings → applicants → offer → joined), appraisal and training.
//! Features modelled on Frappe HRMS; MOHAN's own code.
use crate::api::{self, J, human};
use crate::app::Ctx;
use crate::hr::{LoadError, PostButton, Status, opt, paise, use_page, when};
use crate::med1::common::{ActStatus, Info, ReasonButton, use_act};
use crate::placement::unit_name;
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::{Value, json};

const EMPLOYMENT: &[&str] = &["full_time", "part_time", "contract", "intern", "visiting"];

// ---------------- Hiring ----------------

#[component]
pub fn HiringScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let (data, mut tick) = use_page(|| "/v1/hr/hiring".to_string());
    let mut open = use_signal(|| None::<String>);
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let hr = d.flag("canHr");
    let reload = move |_: ()| tick += 1;
    let openings = d.arr("openings");
    let applicants = d.arr("applicants");
    rsx! {
        div { class: "card",
            h3 { "Openings " Info { text: "Posts the hospital is filling. Anyone on the staff can refer someone to an open post.".to_string() } }
            if hr { OpeningForm { ondone: reload } }
            if openings.is_empty() { p { class: "muted", "No open posts." } }
            else {
                table { class: "table dense",
                    thead { tr { th { "Post" } th { "Section" } th { "Type" } th { class: "r", "Posts" } th { class: "r", "Applied" } th { class: "r", "Joined" } th { "Status" } } }
                    tbody {
                        for o in openings.iter() {
                            { let id = o.str_("id"); rsx! {
                                tr { key: "{id}",
                                    td { strong { {o.str_("title")} } if let Some(c) = o.ostr("closesOn") { span { class: "small muted", " · until " {c} } } }
                                    td { {o.ostr("unitCode").map(|u| unit_name(&ctx, &u)).unwrap_or_default()} } td { {human(&o.str_("employmentType"))} }
                                    td { class: "r", {o.int("positions").to_string()} } td { class: "r", {o.int("applicants").to_string()} } td { class: "r", {o.int("joined").to_string()} }
                                    td { if hr {
                                            select { value: o.str_("status"), onchange: move |e| { let (id, v) = (id.clone(), e.value()); spawn(async move { if api::post(&format!("/v1/hr/openings/{id}/status"), json!({ "status": v })).await.is_ok() { tick += 1; } }); },
                                                for s in ["open", "on_hold", "closed"] { option { key: "{s}", value: "{s}", selected: o.str_("status") == s, {human(s)} } } }
                                        } else { Status { s: o.str_("status") } } }
                                }
                            } }
                        }
                    }
                }
            }
        }
        ApplicantForm { openings: openings.iter().filter(|o| o.str_("status") == "open").cloned().collect::<Vec<Value>>(), hr, ondone: reload }
        if let Some(id) = open() {
            if let Some(a) = applicants.iter().find(|a| a.str_("id") == id) {
                ApplicantCard { key: "{a}", a: a.clone(), staff: d.arr("staff"), structures: d.arr("structures"), roles_ok: d.flag("canGiveRoles"), onclose: move |_| open.set(None), ondone: reload }
            }
        }
        div { class: "card",
            h3 { if hr { "Applicants " } else { "My referrals " } span { class: "badge", {applicants.len().to_string()} } }
            if applicants.is_empty() { p { class: "muted", "None yet." } }
            else {
                table { class: "table dense",
                    thead { tr { th { "Name" } th { "Post" } th { "Stage" } th { "From" } th {} } }
                    tbody {
                        for a in applicants.iter() {
                            { let id = a.str_("id"); rsx! {
                                tr { key: "{id}",
                                    td { strong { {a.str_("name")} } if let Some(p) = a.ostr("phone") { span { class: "small muted", " · " {p} } } }
                                    td { {a.str_("opening")} } td { Status { s: a.str_("stage") } }
                                    td { class: "small", {human(&a.str_("source"))} if let Some(r) = a.ostr("referredBy") { " · " {r} } }
                                    td { if hr { button { class: "btn btn-sm", onclick: move |_| open.set(Some(id.clone())), "Open" } } }
                                }
                            } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn OpeningForm(ondone: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut title = use_signal(String::new);
    let mut unit = use_signal(String::new);
    let mut kind = use_signal(|| "full_time".to_string());
    let mut posts = use_signal(|| "1".to_string());
    let mut closes = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            input { class: "grow", placeholder: "Post", value: "{title}", oninput: move |e| title.set(e.value()) }
            select { value: "{unit}", onchange: move |e| unit.set(e.value()), option { value: "", "Any section" } for s in ctx.all_subs() { option { key: "{s.str_(\"code\")}", value: s.str_("code"), selected: unit().to_string() == s.str_("code"), {s.str_("name")} } } }
            select { value: "{kind}", onchange: move |e| kind.set(e.value()), for k in EMPLOYMENT { option { key: "{k}", value: "{k}", selected: kind().to_string() == k.to_string(), {human(k)} } } }
            label { "Posts " input { size: 3, value: "{posts}", oninput: move |e| posts.set(e.value()) } }
            label { "Until " input { r#type: "date", value: "{closes}", oninput: move |e| closes.set(e.value()) } }
            button { class: "btn btn-primary btn-sm", disabled: act.busy() || title.read().trim().len() < 3, onclick: move |_| {
                let body = json!({ "title": title(), "unitCode": opt(&unit()), "employmentType": kind(), "positions": posts().trim().parse::<i64>().unwrap_or(1), "closesOn": opt(&closes()) });
                spawn(async move { if act.run(Some("Opened"), api::post("/v1/hr/openings", body)).await.is_some() { title.set(String::new()); ondone.call(()); } });
            }, "Add post" }
            ActStatus { act }
        }
    }
}

#[component]
fn ApplicantForm(openings: Vec<Value>, hr: bool, ondone: EventHandler<()>) -> Element {
    let mut opening = use_signal(String::new);
    let mut name = use_signal(String::new);
    let mut phone = use_signal(String::new);
    let mut source = use_signal(|| "walk_in".to_string());
    let mut note = use_signal(String::new);
    let act = use_act();
    if openings.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "card",
            h3 { if hr { "New applicant" } else { "Refer someone" } }
            div { class: "inline-form",
                select { value: "{opening}", onchange: move |e| opening.set(e.value()), option { value: "", "Post" } for o in openings.iter() { option { key: "{o.str_(\"id\")}", value: o.str_("id"), selected: opening().to_string() == o.str_("id"), {o.str_("title")} } } }
                input { placeholder: "Name", value: "{name}", oninput: move |e| name.set(e.value()) }
                input { placeholder: "Phone", size: 12, value: "{phone}", oninput: move |e| phone.set(e.value()) }
                if hr { select { value: "{source}", onchange: move |e| source.set(e.value()), for s in ["walk_in", "referral", "portal", "agency", "campus", "other"] { option { key: "{s}", value: "{s}", selected: source().to_string() == s.to_string(), {human(s)} } } } }
                input { class: "grow", placeholder: "Note", value: "{note}", oninput: move |e| note.set(e.value()) }
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || opening.read().is_empty() || name.read().trim().len() < 2, onclick: move |_| {
                    let body = json!({ "openingId": opening(), "name": name(), "phone": opt(&phone()), "source": if hr { json!(source()) } else { Value::Null }, "note": opt(&note()) });
                    spawn(async move { if act.run(Some("Added"), api::post("/v1/hr/applicants", body)).await.is_some() { name.set(String::new()); phone.set(String::new()); note.set(String::new()); ondone.call(()); } });
                }, if hr { "Add" } else { "Refer" } }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn ApplicantCard(a: Value, staff: Vec<Value>, structures: Vec<Value>, roles_ok: bool, onclose: EventHandler<()>, ondone: EventHandler<()>) -> Element {
    let id = a.str_("id");
    let stage = a.str_("stage");
    let offer = a["offer"].clone();
    let live = !["joined", "rejected", "withdrawn"].contains(&stage.as_str());
    let accepted = offer.str_("status") == "accepted";
    let done = move |_: Value| ondone.call(());
    let id_r = id.clone();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { {a.str_("name")} " " span { class: "small muted", {a.str_("opening")} } " " Status { s: stage.clone() } }
                button { class: "btn btn-sm", onclick: move |_| onclose.call(()), "Close" }
            }
            p { class: "small", {[a.ostr("phone"), a.ostr("email"), a.ostr("note")].into_iter().flatten().collect::<Vec<_>>().join(" · ")} }
            if live {
                div { class: "actions",
                    if stage == "applied" { PostButton { label: "Shortlist".to_string(), path: format!("/v1/hr/applicants/{id}/stage"), body: json!({ "stage": "shortlisted" }), ondone: done } }
                    ReasonButton { label: "Reject".to_string(), placeholder: "Reason".to_string(), min: 3, onsubmit: move |note: String| {
                        let id = id_r.clone();
                        spawn(async move { if api::post(&format!("/v1/hr/applicants/{id}/stage"), json!({ "stage": "rejected", "note": note })).await.is_ok() { ondone.call(()); } });
                    } }
                    PostButton { label: "Withdrew".to_string(), path: format!("/v1/hr/applicants/{id}/stage"), body: json!({ "stage": "withdrawn" }), ondone: done }
                }
            }
            div { class: "two-col",
                div {
                    h4 { "Interviews" }
                    if live { InterviewPlan { id: id.clone(), staff: staff.clone(), ondone } }
                    ul { class: "small",
                        for i in a.arr("interviews") {
                            li { key: "{i.str_(\"id\")}", strong { {i.str_("round")} } " · " {when(i.ostr("at").as_deref())} " · " {i.str_("interviewer")}
                                if let Some(r) = i.ostr("result") { " " Status { s: r } {format!(" {}/5", i.int("rating"))} if let Some(f) = i.ostr("feedback") { div { class: "muted", {f} } } }
                                else { " " span { class: "badge badge-warn", "awaited" } } }
                        }
                    }
                }
                div {
                    h4 { "Offer " Info { text: "What the offer says becomes the staff record: when the person joins, the designation, joining date and salary are carried over and nothing is typed again.".to_string() } }
                    if offer.is_null() || ["declined", "withdrawn"].contains(&offer.str_("status").as_str()) {
                        if live { OfferForm { id: id.clone(), title: a.str_("opening"), structures: structures.clone(), ondone } }
                    }
                    if !offer.is_null() {
                        p { {offer.str_("designation")} " · " strong { {rupees(offer.int("monthlyBasic"))} } " basic · joins " {offer.str_("joinOn")} " " Status { s: offer.str_("status") } }
                        if let Some(t) = offer.ostr("terms") { p { class: "small muted", {t} } }
                        if offer.str_("status") == "sent" {
                            div { class: "actions",
                                for (s, l) in [("accepted", "Accepted"), ("declined", "Declined"), ("withdrawn", "Withdraw")] {
                                    PostButton { key: "{s}", label: l.to_string(), path: format!("/v1/hr/offers/{}/status", offer.str_("id")), body: json!({ "status": s }), ondone: done }
                                }
                            }
                        }
                    }
                    if accepted && stage != "joined" { JoinForm { id: id.clone(), name: a.str_("name"), roles_ok, ondone } }
                }
            }
        }
    }
}

#[component]
fn InterviewPlan(id: String, staff: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut round = use_signal(|| "Interview".to_string());
    let mut at = use_signal(String::new);
    let mut who = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            input { placeholder: "Round", size: 12, value: "{round}", oninput: move |e| round.set(e.value()) }
            input { r#type: "datetime-local", value: "{at}", oninput: move |e| at.set(e.value()) }
            select { value: "{who}", onchange: move |e| who.set(e.value()), option { value: "", "Interviewer" } for s in staff.iter() { option { key: "{s.str_(\"id\")}", value: s.str_("id"), selected: who().to_string() == s.str_("id"), {s.str_("name")} } } }
            button { class: "btn btn-sm", disabled: act.busy() || who.read().is_empty() || api::from_local_input(&at()).is_none(), onclick: move |_| {
                let (id, body) = (id.clone(), json!({ "round": round(), "at": api::from_local_input(&at()), "interviewerId": who() }));
                spawn(async move { if act.run(Some("Planned"), api::post(&format!("/v1/hr/applicants/{id}/interviews"), body)).await.is_some() { ondone.call(()); } });
            }, "Plan" }
            ActStatus { act }
        }
    }
}

#[component]
fn OfferForm(id: String, title: String, structures: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut designation = use_signal(move || title);
    let mut basic = use_signal(String::new);
    let mut structure = use_signal({ let v = structures.first().map(|s| s.str_("id")).unwrap_or_default(); move || v });
    let mut join_on = use_signal(String::new);
    let mut terms = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            input { placeholder: "Designation", value: "{designation}", oninput: move |e| designation.set(e.value()) }
            label { "Basic ₹ " input { size: 8, inputmode: "decimal", value: "{basic}", oninput: move |e| basic.set(e.value()) } }
            select { value: "{structure}", title: "Salary structure", onchange: move |e| structure.set(e.value()), option { value: "", "No structure" } for s in structures.iter() { option { key: "{s.str_(\"id\")}", value: s.str_("id"), selected: structure().to_string() == s.str_("id"), {s.str_("name")} } } }
            label { "Joins " input { r#type: "date", value: "{join_on}", oninput: move |e| join_on.set(e.value()) } }
            input { class: "grow", placeholder: "Terms", value: "{terms}", oninput: move |e| terms.set(e.value()) }
            button { class: "btn btn-primary btn-sm", disabled: act.busy() || designation.read().trim().len() < 2 || join_on.read().is_empty() || !paise(&basic()).is_some_and(|x| x > 0), onclick: move |_| {
                let (id, body) = (id.clone(), json!({ "designation": designation(), "monthlyBasic": paise(&basic()).unwrap_or(0), "structureId": opt(&structure()), "joinOn": join_on(), "terms": opt(&terms()) }));
                spawn(async move { if act.run(Some("Offer made"), api::post(&format!("/v1/hr/applicants/{id}/offer"), body)).await.is_some() { ondone.call(()); } });
            }, "Offer" }
            ActStatus { act }
        }
    }
}

#[component]
fn JoinForm(id: String, name: String, roles_ok: bool, ondone: EventHandler<()>) -> Element {
    let guess = name.to_lowercase().split_whitespace().take(2).collect::<Vec<_>>().join(".");
    let mut username = use_signal(move || guess);
    let mut cadre = use_signal(|| "nurse".to_string());
    let mut roles = use_signal(String::new);
    let act = use_act();
    rsx! {
        h4 { "Joined " Info { text: "One step makes the login, the staff record with its number, this year's leave, the salary from the offer and the joining checklist. The sections concerned get their tasks (IT: login and access, stores: uniform, training: induction …).".to_string() } }
        div { class: "inline-form",
            input { placeholder: "Username", value: "{username}", oninput: move |e| username.set(e.value()) }
            select { value: "{cadre}", onchange: move |e| cadre.set(e.value()), for c in ["doctor", "nurse", "technician", "pharmacist", "admin", "support", "other"] { option { key: "{c}", value: "{c}", selected: cadre().to_string() == c.to_string(), {human(c)} } } }
            if roles_ok { input { placeholder: "Roles", title: "Role codes to give now, separated by commas (for example: nurse). Leave empty and IT gets the task.", value: "{roles}", oninput: move |e| roles.set(e.value()) } }
            button { class: "btn btn-primary btn-sm", disabled: act.busy() || username.read().trim().len() < 3, onclick: move |_| {
                let list: Vec<String> = roles.read().split(',').map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect();
                let (id, body) = (id.clone(), json!({ "username": username().trim(), "cadre": cadre(), "roles": list }));
                spawn(async move {
                    if let Some(r) = act.run(None, api::post(&format!("/v1/hr/applicants/{id}/join"), body)).await {
                        let mut ok = act.ok;
                        ok.set(Some(format!("{} · {} steps sent", r.str_("employeeNo"), r.int("steps"))));
                        ondone.call(());
                    }
                });
            }, "Joined" }
            ActStatus { act }
        }
    }
}

// ---------------- Appraisal ----------------

#[component]
pub fn AppraisalScreen() -> Element {
    let mut cycle = use_signal(String::new);
    let (data, mut tick) = use_page(move || if cycle.read().is_empty() { "/v1/hr/appraisal".to_string() } else { format!("/v1/hr/appraisal?cycleId={}", cycle()) });
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let hr = d.flag("canHr");
    let cy = d["cycle"].clone();
    let cid = cy.str_("id");
    let open = cy.str_("status") == "open";
    let reload = move |_: ()| tick += 1;
    let mine = d["mine"].clone();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Appraisal " Info { text: "A review period. Each person sets goals with a weight, scores themselves, and their supervisor scores each goal; the final score is the weighted average of the supervisor's scores.".to_string() } }
                div { class: "inline-form",
                    if !d.arr("cycles").is_empty() {
                        select { value: "{cid}", onchange: move |e| cycle.set(e.value()),
                            for c in d.arr("cycles") { option { key: "{c.str_(\"id\")}", value: c.str_("id"), selected: c.str_("id") == cid, {format!("{} ({})", c.str_("name"), c.str_("status"))} } } }
                    }
                    if hr && open { PostButton { label: "Close period".to_string(), path: format!("/v1/hr/cycles/{cid}/close"), confirm: "Close this review period? Goals and scores can no longer change.".to_string(), ondone: move |_| tick += 1 } }
                }
            }
            if hr { CycleForm { ondone: reload } }
            if cy.is_null() { p { class: "muted", "No review period has been opened yet." } }
        }
        if !cy.is_null() {
            GoalsCard { key: "me{mine}", title: "My goals".to_string(), cycle_id: cid.clone(), user_id: String::new(), goals: mine.arr("goals"), review: mine["review"].clone(), own: true, open, ondone: reload }
            if !d.arr("feedback").is_empty() {
                div { class: "card", h3 { "Feedback for me " Info { text: "What colleagues wrote. Names are not shown.".to_string() } }
                    ul { class: "small", for (i, f) in d.arr("feedback").into_iter().enumerate() { li { key: "{i}", strong { {format!("{}/5", f.int("rating"))} } " — " {f.str_("comment")} } } } }
            }
            FeedbackForm { cycle_id: cid.clone(), colleagues: d.arr("colleagues") }
            for t in d.arr("team") {
                GoalsCard { key: "{t}", title: format!("{}{}", t.str_("name"), t.num("feedbackAvg").map(|a| format!(" · feedback {a}/5 from {}", t.int("feedbackCount"))).unwrap_or_default()),
                    cycle_id: cid.clone(), user_id: t.str_("userId"), goals: t.arr("goals"), review: t["review"].clone(), own: false, open, ondone: reload }
            }
        }
    }
}

#[component]
fn CycleForm(ondone: EventHandler<()>) -> Element {
    let mut name = use_signal(String::new);
    let mut from = use_signal(String::new);
    let mut to = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "inline-form",
            input { placeholder: "New period", value: "{name}", oninput: move |e| name.set(e.value()) }
            input { r#type: "date", value: "{from}", oninput: move |e| from.set(e.value()) }
            input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) }
            button { class: "btn btn-sm", disabled: act.busy() || name.read().trim().len() < 3 || from.read().is_empty() || to.read().is_empty(), onclick: move |_| {
                let body = json!({ "name": name(), "fromDay": from(), "toDay": to() });
                spawn(async move { if act.run(Some("Opened"), api::post("/v1/hr/cycles", body)).await.is_some() { name.set(String::new()); ondone.call(()); } });
            }, "Open" }
            ActStatus { act }
        }
    }
}

const SCORES: &[&str] = &["", "1", "2", "3", "4", "5"];

#[component]
fn GoalsCard(title: String, cycle_id: String, user_id: String, goals: Vec<Value>, review: Value, own: bool, open: bool, ondone: EventHandler<()>) -> Element {
    let mut goal = use_signal(String::new);
    let mut area = use_signal(String::new);
    let mut weight = use_signal(|| "20".to_string());
    let mut comment = use_signal(String::new);
    let act = use_act();
    let status = review.ostr("status").unwrap_or_else(|| "open".into());
    let done_mine = own && status != "open";
    let done_all = status == "reviewed";
    let can_review = open && !done_all && (!own || !done_mine);
    let (cid1, cid2, uid1, uid2) = (cycle_id.clone(), cycle_id, user_id.clone(), user_id);
    rsx! {
        div { class: "card",
            h3 { "{title} " Status { s: status.clone() } if let Some(f) = review.num("finalScore") { " " span { class: "badge badge-ok", {format!("Score {f}/5")} } } }
            if goals.is_empty() { p { class: "muted", "No goals yet." } }
            else {
                table { class: "table dense",
                    thead { tr { th { "Goal" } th { class: "r", "Weight" } th { "Done %" } th { "Self" } th { "Supervisor" } th {} } }
                    tbody { for g in goals.iter() { GoalRow { key: "{g}", g: g.clone(), own, open: open && !done_all, ondone } } }
                }
            }
            if open && !done_all {
                div { class: "inline-form",
                    input { class: "grow", placeholder: "New goal", value: "{goal}", oninput: move |e| goal.set(e.value()) }
                    input { placeholder: "Area", size: 14, value: "{area}", oninput: move |e| area.set(e.value()) }
                    label { title: "How much this goal counts", "Weight " input { size: 3, value: "{weight}", oninput: move |e| weight.set(e.value()) } }
                    button { class: "btn btn-sm", disabled: act.busy() || goal.read().trim().len() < 3, onclick: move |_| {
                        let body = json!({ "cycleId": cid1.clone(), "userId": opt(&uid1), "title": goal(), "area": opt(&area()), "weight": weight().trim().parse::<f64>().unwrap_or(20.0) });
                        spawn(async move { if act.run(None, api::post("/v1/hr/goals", body)).await.is_some() { goal.set(String::new()); ondone.call(()); } });
                    }, "Add" }
                }
            }
            if let Some(c) = review.ostr("selfComment") { p { class: "small", strong { "Self: " } {c} } }
            if let Some(c) = review.ostr("managerComment") { p { class: "small", strong { "Supervisor: " } {c} } }
            if can_review && !goals.is_empty() {
                div { class: "inline-form",
                    input { class: "grow", placeholder: if own { "How the period went" } else { "Your review" }, value: "{comment}", oninput: move |e| comment.set(e.value()) }
                    button { class: "btn btn-primary btn-sm", disabled: act.busy() || comment.read().trim().len() < 3, onclick: move |_| {
                        let body = json!({ "cycleId": cid2.clone(), "userId": opt(&uid2), "comment": comment() });
                        spawn(async move { if act.run(Some("Saved"), api::post("/v1/hr/appraisals", body)).await.is_some() { ondone.call(()); } });
                    }, "Finish" }
                }
            }
            ActStatus { act }
        }
    }
}

#[component]
fn GoalRow(g: Value, own: bool, open: bool, ondone: EventHandler<()>) -> Element {
    let mut progress = use_signal({ let v = g.int("progress").to_string(); move || v });
    let score = |k: &str| g.num(k).map(|x| format!("{}", x as i64)).unwrap_or_default();
    let mut mine = use_signal({ let v = score("selfScore"); move || v });
    let mut theirs = use_signal({ let v = score("managerScore"); move || v });
    let act = use_act();
    let id = g.str_("id");
    let id2 = id.clone();
    rsx! {
        tr {
            td { strong { {g.str_("title")} } if let Some(a) = g.ostr("area") { span { class: "small muted", " · " {a} } } }
            td { class: "r", {format!("{}", g.num("weight").unwrap_or(0.0))} }
            td { if own && open { input { size: 3, value: "{progress}", oninput: move |e| progress.set(e.value()) } } else { {format!("{}", g.int("progress"))} } }
            td { if own && open { select { value: "{mine}", onchange: move |e| mine.set(e.value()), for s in SCORES { option { key: "{s}", value: "{s}", selected: *s == mine().as_str(), "{s}" } } } } else { {score("selfScore")} } }
            td { if !own && open { select { value: "{theirs}", onchange: move |e| theirs.set(e.value()), for s in SCORES { option { key: "{s}", value: "{s}", selected: *s == theirs().as_str(), "{s}" } } } } else { {score("managerScore")} } }
            td { if open {
                button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| {
                    let body = if own { json!({ "progress": progress().trim().parse::<i64>().ok(), "selfScore": mine().parse::<f64>().ok() }) } else { json!({ "managerScore": theirs().parse::<f64>().ok() }) };
                    let id = id.clone();
                    spawn(async move { if act.run(Some("Saved"), api::post(&format!("/v1/hr/goals/{id}"), body)).await.is_some() { ondone.call(()); } });
                }, "Save" }
                if own { PostButton { label: "Remove".to_string(), path: format!("/v1/hr/goals/{id2}/remove"), ondone: move |_| ondone.call(()) } }
                ActStatus { act }
            } }
        }
    }
}

#[component]
fn FeedbackForm(cycle_id: String, colleagues: Vec<Value>) -> Element {
    let mut who = use_signal(String::new);
    let mut rating = use_signal(|| "4".to_string());
    let mut text = use_signal(String::new);
    let act = use_act();
    rsx! {
        div { class: "card",
            h3 { "Feedback " Info { text: "A few words about a colleague's work. They see the rating and the words, not your name.".to_string() } }
            div { class: "inline-form",
                select { value: "{who}", onchange: move |e| who.set(e.value()), option { value: "", "About" } for c in colleagues.iter() { option { key: "{c.str_(\"id\")}", value: c.str_("id"), selected: who().to_string() == c.str_("id"), {c.str_("name")} } } }
                select { value: "{rating}", onchange: move |e| rating.set(e.value()), for r in ["1", "2", "3", "4", "5"] { option { key: "{r}", value: "{r}", selected: r == rating().as_str(), "{r}" } } }
                input { class: "grow", placeholder: "What you saw", value: "{text}", oninput: move |e| text.set(e.value()) }
                button { class: "btn btn-sm", disabled: act.busy() || who.read().is_empty() || text.read().trim().len() < 3, onclick: move |_| {
                    let body = json!({ "aboutId": who(), "cycleId": cycle_id.clone(), "rating": rating().parse::<i64>().unwrap_or(4), "comment": text() });
                    spawn(async move { if act.run(Some("Sent"), api::post("/v1/hr/feedback", body)).await.is_some() { text.set(String::new()); } });
                }, "Send" }
                ActStatus { act }
            }
        }
    }
}

// ---------------- Training ----------------

#[component]
pub fn TrainingScreen() -> Element {
    let (data, mut tick) = use_page(|| "/v1/hr/training".to_string());
    let mut open = use_signal(|| None::<String>);
    let Some(d) = data() else { return rsx! {} };
    if d.get("loadError").is_some() {
        return rsx! { LoadError { d } };
    }
    let hr = d.flag("canHr");
    let sessions = d.arr("sessions");
    let reload = move |_: ()| tick += 1;
    rsx! {
        if hr { TrainingForm { staff: d.arr("staff"), ondone: reload } }
        if let Some(id) = open() {
            if let Some(t) = sessions.iter().find(|t| t.str_("id") == id) { ResultsCard { key: "{t}", t: t.clone(), onclose: move |_| open.set(None), ondone: reload } }
        }
        div { class: "card",
            h3 { if hr { "Training " } else { "My training " } Info { text: "Induction, mandatory courses, drills and skill sessions. Attendance and results are kept for each person; those who attended can rate the session.".to_string() } }
            if sessions.is_empty() { p { class: "muted", "None yet." } }
            else {
                table { class: "table dense",
                    thead { tr { th { "Session" } th { "When" } th { "Hours" } th { "Status" } if hr { th { class: "r", "Came" } th { class: "r", "Rating" } } else { th { "Mine" } } th {} } }
                    tbody {
                        for t in sessions.iter() {
                            { let id = t.str_("id"); let mine = t["mine"].clone(); rsx! {
                                tr { key: "{id}",
                                    td { strong { {t.str_("title")} } span { class: "small muted", " · " {human(&t.str_("kind"))} if let Some(x) = t.ostr("trainer") { " · " {x} } if let Some(p) = t.ostr("place") { " · " {p} } } }
                                    td { {when(t.ostr("startsAt").as_deref())} } td { {format!("{}", t.num("hours").unwrap_or(0.0))} } td { Status { s: t.str_("status") } }
                                    if hr {
                                        td { class: "r", {format!("{} / {}", t.int("attended"), t.int("invited"))} } td { class: "r", {t.num("rating").map(|r| format!("{r}/5")).unwrap_or_default()} }
                                        td { button { class: "btn btn-sm", onclick: move |_| open.set(Some(id.clone())), "Open" } }
                                    } else {
                                        td { if !mine.is_null() { Status { s: mine.str_("status") } if let Some(r) = mine.ostr("result") { " " Status { s: r } } } }
                                        td { if mine.str_("status") == "attended" && mine["rating"].is_null() { RateForm { id: id.clone(), ondone: reload } } }
                                    }
                                }
                            } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn TrainingForm(staff: Vec<Value>, ondone: EventHandler<()>) -> Element {
    let mut title = use_signal(String::new);
    let mut kind = use_signal(|| "mandatory".to_string());
    let mut trainer = use_signal(String::new);
    let mut at = use_signal(String::new);
    let mut hours = use_signal(|| "1".to_string());
    let mut place = use_signal(String::new);
    let mut picked = use_signal(Vec::<String>::new);
    let act = use_act();
    let all: Vec<String> = staff.iter().map(|s| s.str_("id")).collect();
    rsx! {
        div { class: "card",
            h3 { "New session" }
            div { class: "inline-form",
                input { class: "grow", placeholder: "Title", value: "{title}", oninput: move |e| title.set(e.value()) }
                select { value: "{kind}", onchange: move |e| kind.set(e.value()), for k in ["induction", "mandatory", "cme", "skill", "drill", "other"] { option { key: "{k}", value: "{k}", selected: k == kind().as_str(), {human(k)} } } }
                input { placeholder: "Trainer", value: "{trainer}", oninput: move |e| trainer.set(e.value()) }
                input { r#type: "datetime-local", value: "{at}", oninput: move |e| at.set(e.value()) }
                label { "Hours " input { size: 3, value: "{hours}", oninput: move |e| hours.set(e.value()) } }
                input { placeholder: "Place", value: "{place}", oninput: move |e| place.set(e.value()) }
            }
            details {
                summary { {format!("Who · {} chosen", picked.read().len())} }
                div { class: "actions",
                    button { class: "btn btn-sm", onclick: move |_| picked.set(all.clone()), "Everyone" }
                    button { class: "btn btn-sm", onclick: move |_| picked.set(vec![]), "Nobody" }
                    for s in staff.iter() {
                        { let id = s.str_("id"); let on = picked.read().contains(&id); rsx! {
                            label { key: "{id}", class: "stat-chip", input { r#type: "checkbox", checked: on, onchange: move |e| { let mut p = picked.write(); p.retain(|x| x != &id); if e.checked() { p.push(id.clone()); } } } " " {s.str_("name")} }
                        } }
                    }
                }
            }
            div { class: "actions",
                button { class: "btn btn-primary btn-sm", disabled: act.busy() || title.read().trim().len() < 3 || api::from_local_input(&at()).is_none(), onclick: move |_| {
                    let body = json!({ "title": title(), "kind": kind(), "trainer": opt(&trainer()), "startsAt": api::from_local_input(&at()), "hours": hours().trim().parse::<f64>().unwrap_or(1.0),
                        "place": opt(&place()), "attendeeIds": picked() });
                    spawn(async move { if act.run(Some("Planned"), api::post("/v1/hr/training", body)).await.is_some() { title.set(String::new()); picked.set(vec![]); ondone.call(()); } });
                }, "Plan" }
                ActStatus { act }
            }
        }
    }
}

#[component]
fn ResultsCard(t: Value, onclose: EventHandler<()>, ondone: EventHandler<()>) -> Element {
    let people = t.arr("attendees");
    // (status, result, score) for each invited person, as chosen on the screen.
    let mut marks = use_signal({ let p = people.clone(); move || p.iter().map(|a| {
        let st = a.str_("status");
        (if st == "invited" { "attended".to_string() } else { st }, a.str_("result"), a.num("score").map(|x| format!("{x}")).unwrap_or_default())
    }).collect::<Vec<(String, String, String)>>() });
    let act = use_act();
    let id = t.str_("id");
    let planned = t.str_("status") == "planned";
    let id2 = id.clone();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { {t.str_("title")} " " Status { s: t.str_("status") } }
                button { class: "btn btn-sm", onclick: move |_| onclose.call(()), "Close" }
            }
            table { class: "table dense",
                thead { tr { th { "Name" } th { "Came" } th { "Result" } th { "Score" } th { "Their rating" } } }
                tbody {
                    for (i, a) in people.iter().enumerate() {
                        { let m = marks.read()[i].clone(); rsx! {
                            tr { key: "{a.str_(\"userId\")}",
                                td { {a.str_("name")} }
                                td { if planned { select { value: "{m.0}", onchange: move |e| marks.write()[i].0 = e.value(), for s in ["attended", "absent"] { option { key: "{s}", value: "{s}", selected: s == m.0, {human(s)} } } } } else { Status { s: a.str_("status") } } }
                                td { if planned { select { value: "{m.1}", onchange: move |e| marks.write()[i].1 = e.value(), for s in ["", "pass", "fail"] { option { key: "{s}", value: "{s}", selected: s == m.1, {human(s)} } } } } else { {human(&a.str_("result"))} } }
                                td { if planned { input { size: 4, value: "{m.2}", oninput: move |e| marks.write()[i].2 = e.value() } } else { {m.2.clone()} } }
                                td { class: "small", {a.num("rating").map(|r| format!("{r}/5")).unwrap_or_default()} if let Some(c) = a.ostr("comment") { " · " {c} } }
                            }
                        } }
                    }
                }
            }
            if planned {
                div { class: "actions",
                    button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| {
                        let results: Vec<Value> = people.iter().zip(marks.read().iter()).map(|(a, m)| json!({ "userId": a.str_("userId"), "status": m.0,
                            "result": if m.0 == "attended" { opt(&m.1) } else { Value::Null }, "score": if m.0 == "attended" { json!(m.2.trim().parse::<f64>().ok()) } else { Value::Null } })).collect();
                        let (id, body) = (id.clone(), json!({ "status": "done", "results": results }));
                        spawn(async move { if act.run(Some("Saved"), api::post(&format!("/v1/hr/training/{id}/results"), body)).await.is_some() { ondone.call(()); } });
                    }, "Finish" }
                    PostButton { label: "Cancel session".to_string(), path: format!("/v1/hr/training/{id2}/results"), body: json!({ "status": "cancelled", "results": [] }), confirm: "Cancel this session?".to_string(), ondone: move |_| ondone.call(()) }
                    ActStatus { act }
                }
            }
        }
    }
}

#[component]
fn RateForm(id: String, ondone: EventHandler<()>) -> Element {
    let mut rating = use_signal(|| "4".to_string());
    let act = use_act();
    rsx! {
        span { class: "actions",
            select { value: "{rating}", title: "How useful was it?", onchange: move |e| rating.set(e.value()), for r in ["1", "2", "3", "4", "5"] { option { key: "{r}", value: "{r}", selected: r == rating().as_str(), "{r}" } } }
            button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| {
                let (id, body) = (id.clone(), json!({ "rating": rating().parse::<i64>().unwrap_or(4) }));
                spawn(async move { if act.run(None, api::post(&format!("/v1/hr/training/{id}/feedback"), body)).await.is_some() { ondone.call(()); } });
            }, "Rate" }
            ActStatus { act }
        }
    }
}
