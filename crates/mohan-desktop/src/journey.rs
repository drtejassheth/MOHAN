//! The journey menu: the patient's visit as eight steps in order (Arrive → … → Discharge), each step a page
//! with its work as tabs, plus the hospital's support areas. Every screen is the same one the department
//! pages use; this module only decides where it is reached from, in visit order.
use crate::api::{self, J};
use crate::app::{Ctx, Route};
use dioxus::prelude::*;
use mohan_core::records::rupees;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    Arrive,
    Emergency,
    Consult,
    Tests,
    Pharmacy,
    Ward,
    Billing,
    Discharge,
}

impl Step {
    pub const ALL: [Step; 8] = [Step::Arrive, Step::Emergency, Step::Consult, Step::Tests, Step::Pharmacy, Step::Ward, Step::Billing, Step::Discharge];
    pub fn num(self) -> usize {
        Step::ALL.iter().position(|s| *s == self).unwrap_or(0) + 1
    }
    pub fn name(self) -> &'static str {
        match self {
            Step::Arrive => "Arrive",
            Step::Emergency => "Emergency",
            Step::Consult => "Queue and consult",
            Step::Tests => "Tests",
            Step::Pharmacy => "Pharmacy",
            Step::Ward => "Ward and theatre",
            Step::Billing => "Billing",
            Step::Discharge => "Discharge",
        }
    }
    pub fn short(self) -> &'static str {
        match self {
            Step::Consult => "Consult",
            Step::Ward => "Ward",
            Step::Billing => "Bill",
            other => other.name(),
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Step::Arrive => "Register a new or returning patient; check in appointments.",
            Step::Emergency => "Triage, ED board, trauma, burns and cardiac arrest, then disposition.",
            Step::Consult => "Section queues: call the patient, then chart, orders and forms on the patient page.",
            Step::Tests => "Lab samples and results, imaging bookings and reports, blood bank, nutrition.",
            Step::Pharmacy => "Dispense prescriptions; drug-reaction reports.",
            Step::Ward => "Admission requests, beds, ward notes and the theatre list.",
            Step::Billing => "Bills, discounts, payer, payments and the price list.",
            Step::Discharge => "Patients ready to leave, follow-up and reminders.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Stores,
    Staff,
    It,
}

impl Area {
    pub const ALL: [Area; 3] = [Area::Stores, Area::Staff, Area::It];
    pub fn name(self) -> &'static str {
        match self {
            Area::Stores => "Stores",
            Area::Staff => "Staff",
            Area::It => "IT and audit",
        }
    }
}

/// Whether this user may open a section's patient list (its queue).
pub fn can_view_unit(ctx: &Ctx, code: &str) -> bool {
    ctx.has("Adm3c:task.read_all") || ctx.all_subs().iter().any(|s| s.str_("code") == code && s.flag("canView"))
}

fn sec(ctx: &Ctx, code: &str) -> (String, String) {
    (code.to_string(), crate::placement::unit_name(ctx, code))
}

/// The tabs of a step this user can work in (key, label). An empty list hides the step.
pub fn step_tabs(ctx: &Ctx, step: Step) -> Vec<(String, String)> {
    let mut t: Vec<(String, String)> = vec![];
    let mut add = |ok: bool, k: &str, l: &str| {
        if ok {
            t.push((k.to_string(), l.to_string()));
        }
    };
    match step {
        Step::Arrive => {
            add(ctx.has("Med1a:episode.register"), "new", "New arrival");
            add(ctx.has("Adm1a:appointment.manage") || ctx.has("Med1a:episode.register"), "appointments", "Appointments");
        }
        Step::Emergency => {
            if ctx.has("Med1a:board.view") {
                return ["Med1a", "Med1b", "Med1c", "Med1d"].iter().map(|c| sec(ctx, c)).collect();
            }
        }
        Step::Consult => return ["Med2a", "Med2b", "Med2c", "Med2d"].iter().filter(|c| can_view_unit(ctx, c)).map(|c| sec(ctx, c)).collect(),
        Step::Tests => {
            let mut v = vec![];
            if ctx.has("Med4a:lab.work") || can_view_unit(ctx, "Med4a") {
                v.push(sec(ctx, "Med4a"));
            }
            if ctx.has("Med4b:imaging.work") || can_view_unit(ctx, "Med4b") {
                v.push(sec(ctx, "Med4b"));
            }
            v.extend(["Med4c", "Med4d"].iter().filter(|c| can_view_unit(ctx, c)).map(|c| sec(ctx, c)));
            return v;
        }
        Step::Pharmacy => {
            add(ctx.has("Adm4d:dispense"), "dispense", "Prescriptions");
            add(ctx.has("Adm4d:dispense") || ctx.has("Med2a:chart.write"), "reactions", "Reactions");
        }
        Step::Ward => {
            return ["Med3a", "Med3b", "Med3c", "Med3d"]
                .iter()
                .filter(|c| can_view_unit(ctx, c) || (**c == "Med3b" && ctx.has("Med3b:theatre.schedule")))
                .map(|c| sec(ctx, c))
                .collect();
        }
        Step::Billing => {
            add(ctx.has("Adm2a:bill.manage"), "bills", "Bills");
            add(ctx.has("Adm2b:payment.take"), "payments", "Payments");
            add(ctx.has("Adm2a:bill.manage"), "prices", "Prices");
            add(can_view_unit(ctx, "Adm2c"), "insurance", "Insurance");
            add(can_view_unit(ctx, "Adm2d"), "accounts", "Accounts");
        }
        Step::Discharge => {
            // Those who send patients home or book their follow-up: doctors, nurses, front office, records.
            add(ctx.has("Adm1a:patient.read") && (ctx.has("Med2a:chart.write") || ctx.has("Adm1a:appointment.manage") || ctx.has("Adm1a:patient.edit")), "discharge", "Ready to leave");
            add(ctx.has("Adm1a:message.send"), "reminders", "Reminders");
        }
    }
    t
}

pub fn area_tabs(ctx: &Ctx, area: Area) -> Vec<(String, String)> {
    let mut t: Vec<(String, String)> = vec![];
    let mut add = |ok: bool, k: &str, l: &str| {
        if ok {
            t.push((k.to_string(), l.to_string()));
        }
    };
    match area {
        Area::Stores => {
            let read = ctx.has("Adm4a:item.read");
            add(ctx.has("Adm4c:stock.manage") || read || ctx.has("Adm4d:dispense"), "stock", "Stock");
            add(ctx.has("Adm4c:stock.manage") || read, "purchasing", "Purchasing");
            add(ctx.has("Adm4c:stock.manage"), "issue", "Issue");
            add(read, "items", "Item list");
        }
        Area::Staff => {
            let (hr, pay) = (ctx.has("Adm1c:hr.manage"), ctx.has("Adm2d:payroll.manage"));
            add(true, "me", "Me");
            add(hr || pay, "people", "People");
            add(true, "roster", "Roster");
            add(true, "leave", "Leave");
            add(true, "attendance", "Attendance");
            add(true, "claims", "Claims");
            add(pay, "payroll", "Payroll");
            add(true, "hiring", "Hiring");
            add(true, "appraisal", "Appraisal");
            add(true, "training", "Training");
        }
        Area::It => {
            add(true, "hospital", "Hospital");
            add(true, "access", "Access");
            add(ctx.has("Adm3b:fhir.export"), "integrations", "Integrations");
            add(ctx.has("Adm3c:outbox.read"), "support", "IT support");
            add(ctx.has("Adm3d:audit.read"), "audit", "Audit");
            add(can_view_unit(ctx, "Adm3a"), "licences", "Licences");
            add(ctx.has("Adm3a:hospital.manage") && !crate::platform::WEB, "backup", "Backup");
            add(!crate::platform::WEB, "updates", "Updates");
        }
    }
    t
}

/// Department sections that are worked from a journey step or a hospital area open there.
pub fn route_for_section(code: &str) -> Option<Route> {
    let s = |st: Step, k: &str| Some(Route::Step(st, k.to_string()));
    let a = |ar: Area, k: &str| Some(Route::Area(ar, k.to_string()));
    match code {
        c if c.starts_with("Med1") => s(Step::Emergency, c),
        c if c.starts_with("Med2") => s(Step::Consult, c),
        c if c.starts_with("Med3") => s(Step::Ward, c),
        c if c.starts_with("Med4") => s(Step::Tests, c),
        "Adm1a" => s(Step::Arrive, "new"),
        "Adm2a" => s(Step::Billing, "bills"),
        "Adm2b" => s(Step::Billing, "payments"),
        "Adm2c" => s(Step::Billing, "insurance"),
        "Adm2d" => s(Step::Billing, "accounts"),
        "Adm4d" => s(Step::Pharmacy, "dispense"),
        "Adm4a" => a(Area::Stores, "items"),
        "Adm4b" => a(Area::Stores, "purchasing"),
        "Adm4c" => a(Area::Stores, "stock"),
        "Adm1c" => a(Area::Staff, "roster"),
        "Adm3a" => a(Area::It, "access"),
        "Adm3b" => a(Area::It, "integrations"),
        "Adm3c" => a(Area::It, "support"),
        "Adm3d" => a(Area::It, "audit"),
        _ => None,
    }
}

/// The step a patient placed in a section is in.
pub fn step_for_unit(code: &str) -> Step {
    match &code[..code.len().min(4)] {
        "Med1" => Step::Emergency,
        "Med3" => Step::Ward,
        "Med4" => Step::Tests,
        _ => Step::Consult,
    }
}

/// Where a role starts its day; None (My work) for several different roles or the development master.
pub fn opening_route(ctx: &Ctx) -> Option<Route> {
    let roles: Vec<String> = ctx.me.read().as_ref().map(|m| m.arr("roles").iter().filter_map(|r| r.as_str().map(String::from)).collect()).unwrap_or_default();
    let target = |r: &str| -> Option<Route> {
        let st = |s: Step, k: &str| Some(Route::Step(s, k.to_string()));
        match r {
            "front_office" => st(Step::Arrive, "new"),
            "doctor" | "nurse" => st(Step::Consult, "Med2a"),
            "lab_tech" => st(Step::Tests, "Med4a"),
            "radiographer" => st(Step::Tests, "Med4b"),
            "blood_bank" => st(Step::Tests, "Med4c"),
            "pharmacist" => st(Step::Pharmacy, "dispense"),
            "cashier" => st(Step::Billing, "payments"),
            "storekeeper" => Some(Route::Area(Area::Stores, "stock".into())),
            "hr_officer" => Some(Route::Area(Area::Staff, "people".into())),
            "accountant" => Some(Route::Area(Area::Staff, "payroll".into())),
            "sysadmin" => Some(Route::Area(Area::It, "access".into())),
            "auditor" => Some(Route::Reports),
            "clinical_governance" => Some(Route::Forms),
            "mrd" => Some(Route::Sub("Adm1b".into())),
            "housekeeping_supervisor" => Some(Route::Sub("Mnt3a".into())),
            "maintenance" => Some(Route::Sub("Mnt1a".into())),
            "educator" => Some(Route::Sub("Edu1a".into())),
            "quality_officer" => Some(Route::Sub("Adm1d".into())),
            "insurance_desk" => st(Step::Billing, "insurance"),
            "dietitian" => st(Step::Tests, "Med4d"),
            _ => None,
        }
    };
    let targets: Vec<Option<Route>> = roles.iter().map(|r| target(r)).collect();
    match targets.first() {
        Some(Some(first)) if targets.iter().all(|t| t.as_ref() == Some(first)) => Some(first.clone()),
        _ => None,
    }
}

/// The eight steps in a row; the current one highlighted, the ones this user works in clickable.
#[component]
pub fn StepStrip(current: Option<Step>) -> Element {
    let ctx = use_context::<Ctx>();
    rsx! {
        nav { class: "step-strip", aria_label: "Patient journey",
            for s in Step::ALL {
                {
                    let tabs = step_tabs(&ctx, s);
                    let first = tabs.first().map(|t| t.0.clone());
                    let on = current == Some(s);
                    rsx! {
                        button { key: "{s.num()}", class: if on { "on" } else if first.is_none() { "dim" } else { "" }, disabled: first.is_none(), aria_current: if on { "step" } else { "false" },
                            title: s.blurb(),
                            onclick: move |_| if let Some(k) = first.clone() { ctx.go(Route::Step(s, k)) },
                            span { class: "sn", "{s.num()}" } {s.short()}
                        }
                    }
                }
            }
        }
    }
}

fn tab_bar(ctx: Ctx, tabs: &[(String, String)], active: &str, go: impl Fn(String) -> Route + Copy + 'static) -> Element {
    rsx! {
        if tabs.len() > 1 {
            div { class: "tabs section-tabs", role: "tablist",
                for (k, l) in tabs.iter().cloned() {
                    button { key: "{k}", role: "tab", aria_selected: k == active, class: if k == active { "on" } else { "" }, onclick: move |_| ctx.go(go(k.clone())), "{l}" }
                }
            }
        }
    }
}

#[component]
pub fn StepPage(step: Step, tab: String) -> Element {
    let ctx = use_context::<Ctx>();
    let tabs = step_tabs(&ctx, step);
    let active = tabs.iter().find(|t| t.0 == tab).or(tabs.first()).map(|t| t.0.clone()).unwrap_or_default();
    let has = |p: &str| ctx.has(p);
    rsx! {
        section {
            StepStrip { current: Some(step) }
            div { class: "page-head step-head",
                span { class: "step-num", "{step.num()}" }
                div { h1 { {step.name()} } p { class: "muted", {step.blurb()} } }
            }
            {tab_bar(ctx, &tabs, &active, move |k| Route::Step(step, k))}
            if tabs.is_empty() { div { class: "card notice", "No access" } }
            div { key: "{active}", class: "tab-body",
            match (step, active.as_str()) {
                (_, "") => rsx! {},
                (Step::Arrive, "new") => rsx! { crate::med1::arrival::ArrivalForm {} },
                (Step::Arrive, _) => rsx! { crate::appointments::AppointmentsPage {} },
                (Step::Emergency, c) => rsx! {
                    crate::med1::board::EdBoard { key: "{c}", can_register: false, unit: if c == "Med1a" { None } else { Some(c.to_string()) } }
                    if c == "Med1b" { crate::med1::reference::TraumaReference {} }
                    if c == "Med1d" { crate::med1::reference::CodesHome { can_run: has("Med1d:code.run") } }
                },
                (Step::Consult, c) => rsx! {
                    if has("Med2a:chart.write") { crate::admin::SectionTodos { code: c.to_string() } }
                    crate::placement::UnitPatients { code: c.to_string(), can_register: false }
                    if c == "Med2a" && has("Med2a:radha.read") { crate::radha::RadhaRecords { can_import: has("Med2a:radha.import") } }
                    crate::registers::Registers { sections: vec![c.to_string()] }
                },
                (Step::Tests, c) => rsx! {
                    if c == "Med4a" && has("Med4a:lab.work") { crate::orders::LabWorklist {} }
                    if c == "Med4b" && has("Med4b:imaging.work") { crate::orders::ImagingWorklist {} }
                    if c == "Med4c" { crate::screens::TaskQueue { key: "q{c}", code: c.to_string(), can_work: has("Med4c:queue.work") } }
                    if can_view_unit(&ctx, c) {
                        if c == "Med4a" || c == "Med4b" {
                            details { class: "card walkin",
                                summary { strong { "Walk-in patients" } span { class: "muted small", " · patients sent straight to this section" } }
                                crate::placement::UnitPatients { key: "w{c}", code: c.to_string(), can_register: false }
                            }
                        } else {
                            crate::placement::UnitPatients { code: c.to_string(), can_register: false }
                        }
                    }
                    crate::registers::Registers { sections: vec![c.to_string()] }
                },
                (Step::Pharmacy, "dispense") => rsx! { crate::rx::RxPharmacy {} crate::orders::PharmacyQueue {} },
                (Step::Pharmacy, _) => rsx! { crate::stock::ReactionsList {} },
                (Step::Ward, c) => rsx! {
                    if c == "Med3b" { crate::theatre::TheatreList {} }
                    if has("Med2a:chart.write") { crate::admin::SectionTodos { code: c.to_string() } }
                    if can_view_unit(&ctx, c) { crate::wards::WardView { code: c.to_string() } }
                    crate::registers::Registers { sections: vec![c.to_string()] }
                },
                (Step::Billing, "prices") => rsx! { crate::billing::PriceList {} },
                (Step::Billing, "insurance") => rsx! {
                    crate::registers::Registers { sections: vec!["Adm2c".to_string()] }
                    crate::screens::TaskQueue { code: "Adm2c".to_string(), can_work: has("Adm2c:queue.work") }
                },
                (Step::Billing, "accounts") => rsx! {
                    crate::registers::Registers { sections: vec!["Adm2d".to_string()] }
                    crate::screens::TaskQueue { code: "Adm2d".to_string(), can_work: has("Adm2d:queue.work") }
                },
                (Step::Billing, t) => rsx! { crate::billing::BillsScreen { key: "{t}", payments: t == "payments" } },
                (Step::Discharge, "reminders") => rsx! { crate::admin::RemindersScreen {} },
                (Step::Discharge, _) => rsx! { crate::patients::ActiveVisits { discharge: true } },
            }
            }
        }
    }
}

#[component]
pub fn AreaPage(area: Area, tab: String) -> Element {
    let ctx = use_context::<Ctx>();
    let tabs = area_tabs(&ctx, area);
    let active = tabs.iter().find(|t| t.0 == tab).or(tabs.first()).map(|t| t.0.clone()).unwrap_or_default();
    let has = |p: &str| ctx.has(p);
    rsx! {
        section {
            div { class: "page-head", div { h1 { {area.name()} } } }
            {tab_bar(ctx, &tabs, &active, move |k| Route::Area(area, k))}
            div { key: "{active}", class: "tab-body",
            match (area, active.as_str()) {
                (_, "") => rsx! { div { class: "card notice", "No access" } },
                (Area::Stores, "stock") => rsx! { crate::stock::StockScreen {} },
                (Area::Stores, "purchasing") => rsx! { crate::stock::ReorderScreen {} crate::registers::Registers { sections: vec!["Adm4b".to_string()] } },
                (Area::Stores, "issue") => rsx! { crate::stock::IssueForm {} },
                (Area::Stores, _) => rsx! { crate::screens::ItemsScreen { can_create: has("Adm4a:item.create") } },
                (Area::Staff, "people") => rsx! { crate::hr::PeopleScreen {} },
                (Area::Staff, "roster") => rsx! { crate::admin::StaffScreen {} },
                (Area::Staff, "leave") => rsx! { crate::hr::LeaveScreen {} },
                (Area::Staff, "attendance") => rsx! { crate::hr::AttendanceScreen {} },
                (Area::Staff, "claims") => rsx! { crate::hr_pay::ClaimsScreen {} },
                (Area::Staff, "payroll") => rsx! { crate::hr_pay::PayrollScreen {} },
                (Area::Staff, "hiring") => rsx! { crate::hr_talent::HiringScreen {} },
                (Area::Staff, "appraisal") => rsx! { crate::hr_talent::AppraisalScreen {} },
                (Area::Staff, "training") => rsx! { crate::hr_talent::TrainingScreen {} },
                (Area::Staff, _) => rsx! { crate::hr::MeScreen {} },
                (Area::It, "hospital") => rsx! { crate::hospital::HospitalScreen {} },
                (Area::It, "licences") => rsx! { crate::registers::Registers { sections: vec!["Adm3a".to_string()] } },
        (Area::It, "backup") => rsx! { crate::setup::BackupScreen {} },
                (Area::It, "integrations") => rsx! { crate::admin::IntegrationsScreen {} },
                (Area::It, "support") => rsx! { crate::screens::OutboxScreen {} },
                (Area::It, "audit") => rsx! { crate::screens::AuditScreen {} },
                (Area::It, "updates") => rsx! { crate::platform::UpdatesScreen {} },
                (Area::It, _) => rsx! {
                    if has("Adm3a:user.manage") { crate::admin::UsersScreen {} }
                    crate::screens::BreakGlassScreen {}
                    crate::screens::ChartLookup {}
                },
            }
            }
        }
    }
}

/// Find patient: search, and everyone in the hospital now.
#[component]
pub fn FindPage() -> Element {
    let ctx = use_context::<Ctx>();
    rsx! {
        section {
            div { class: "page-head", div { h1 { "Find patient" } } }
            div { class: "card",
                crate::patients::PatientPicker { onpick: move |p: Value| ctx.go(Route::Patient(p.str_("id"))) }
                if crate::patients::UHID_TYPO() { p { class: "small text-danger", "This UHID has a typing mistake (check digit)" } }
            }
            h3 { class: "sub-title", "In hospital now" }
            crate::patients::ActiveVisits { discharge: false }
        }
    }
}

/// The ring catalogue: every department and section, including Maintenance and Education.
#[component]
pub fn DepartmentsPage() -> Element {
    let ctx = use_context::<Ctx>();
    let rings = ctx.rings.read().clone();
    rsx! {
        section {
            div { class: "page-head", div { h1 { "Departments" } p { class: "muted", "The hospital as four rings. Sections worked in the journey open there." } } }
            for r in rings.iter() { crate::screens::RingView { key: "{r.str_(\"code\")}", code: r.str_("code") } }
        }
    }
}

/// Where the patient is in the visit, and the one thing to do next.
#[component]
pub fn JourneyBar(detail: Value, ondone: EventHandler<()>, ontab: EventHandler<String>) -> Element {
    let ctx = use_context::<Ctx>();
    let p = detail["patient"].clone();
    let pid = p.str_("id");
    let pid_sig = use_signal(|| pid.clone());
    let mut orders = use_signal(|| None::<Vec<Value>>);
    let mut bills = use_signal(Vec::<Value>::new);
    let can_chart = ctx.has("Med2a:chart.read") || ctx.has("Med2a:chart.write");
    let _load = use_resource(move || async move {
        let id = pid_sig();
        if can_chart {
            if let Ok(r) = api::get(&format!("/v1/patients/{id}/orders")).await {
                orders.set(Some(r.arr("orders")));
            }
        }
        if let Ok(r) = api::get(&format!("/v1/patients/{id}/bills")).await {
            bills.set(r.arr("bills"));
        }
    });
    let visits = detail.arr("visits");
    let active = visits.iter().find(|v| v.str_("status") == "active").cloned();
    let unit = active.as_ref().map(|v| v.str_("unitCode"));
    let here = unit.as_deref().map(step_for_unit);
    let been: Vec<String> = active.as_ref().map(|v| v.arr("moves").iter().map(|m| m.str_("to")).collect()).unwrap_or_default();
    let visited = |pre: &str| been.iter().any(|u| u.starts_with(pre));
    let ords = orders().unwrap_or_default();
    let open = |kinds: &[&str]| ords.iter().filter(|o| kinds.contains(&o.str_("kind").as_str()) && matches!(o.str_("status").as_str(), "ordered" | "in_progress")).count();
    let closed = |kinds: &[&str]| ords.iter().any(|o| kinds.contains(&o.str_("kind").as_str()) && o.str_("status") == "completed");
    let (tests, meds) = (open(&["lab", "imaging"]), open(&["drug"]));
    let due: i64 = bills.read().iter().filter(|b| b.str_("status") != "void").map(|b| b.int("balance").max(0)).sum();
    let open_bill = bills.read().iter().find(|b| b.str_("status") != "void" && b.int("balance") > 0).map(|b| b.str_("id"));
    // Each step: (state, note). States: done, here, wait, skip.
    let state = |s: Step| -> (&'static str, String) {
        if active.is_none() {
            return if visits.is_empty() { ("skip", String::new()) } else { (if s == Step::Discharge { "done" } else { "skip" }, String::new()) };
        }
        match s {
            Step::Arrive => ("done", String::new()),
            Step::Emergency | Step::Consult | Step::Ward => {
                let pre = match s { Step::Emergency => "Med1", Step::Consult => "Med2", _ => "Med3" };
                if here == Some(s) { ("here", String::new()) } else if visited(pre) { ("done", String::new()) } else { ("skip", String::new()) }
            }
            Step::Tests => {
                if tests > 0 { ("wait", format!("{tests} waiting")) } else if here == Some(s) { ("here", String::new()) } else if closed(&["lab", "imaging"]) || visited("Med4") { ("done", String::new()) } else { ("skip", String::new()) }
            }
            Step::Pharmacy => if meds > 0 { ("wait", format!("{meds} to give")) } else if closed(&["drug"]) { ("done", String::new()) } else { ("skip", String::new()) },
            Step::Billing => if due > 0 { ("wait", rupees(due)) } else if !bills.read().is_empty() { ("done", String::new()) } else { ("skip", String::new()) },
            Step::Discharge => ("skip", String::new()),
        }
    };
    let can_register = ctx.has("Med1a:episode.register");
    let p2 = p.clone();
    rsx! {
        div { class: "journey-bar card",
            div { class: "stepbar",
                for s in Step::ALL {
                    {
                        let (st, note) = state(s);
                        rsx! {
                            span { key: "{s.num()}", class: "js js-{st}", title: s.blurb(),
                                if st == "done" { "✓ " } "{s.num()} {s.short()}"
                                if !note.is_empty() { small { " · {note}" } }
                            }
                        }
                    }
                }
            }
            div { class: "journey-next",
                {
                    if active.is_none() {
                        rsx! {
                            span { class: "muted small", "Next" }
                            if can_register {
                                button { class: "btn btn-primary btn-sm", onclick: move |_| { *crate::med1::arrival::ARRIVAL_PATIENT.write() = Some(p2.clone()); *crate::med1::arrival::ARRIVAL_UNIT.write() = None; ctx.go(Route::Step(Step::Arrive, "new".into())); }, "1 Arrive: new visit ▸" }
                            } else { span { "Not in hospital" } }
                        }
                    } else if let (Some(Step::Emergency), Some(ep)) = (here, active.as_ref().and_then(|v| v.ostr("edEpisodeId"))) {
                        rsx! { span { class: "muted small", "Now" } button { class: "btn btn-primary btn-sm", onclick: move |_| ctx.go(Route::Episode(ep.clone())), "2 Emergency: open record ▸" } }
                    } else {
                        let now = here.unwrap_or(Step::Consult);
                        let v = active.clone().unwrap_or_default();
                        let b = open_bill.clone();
                        let unit_code = v.str_("unitCode");
                        rsx! {
                            span { class: "muted small", "Now" }
                            if can_chart {
                                button { class: "btn btn-primary btn-sm", onclick: move |_| ontab.call("chart".to_string()), {format!("{} {}: chart ▸", now.num(), now.short())} }
                                if ctx.has("Med2a:order.place") { button { class: "btn btn-sm", onclick: move |_| ontab.call("orders".to_string()), "Order ▸" } }
                            } else {
                                button { class: "btn btn-sm", onclick: move |_| ctx.go(Route::Step(now, unit_code.clone())), {format!("{} {}", now.num(), now.short())} }
                            }
                            if tests > 0 || meds > 0 || due > 0 { span { class: "muted small", "Waiting" } }
                            if tests > 0 { button { class: "btn btn-sm js-wait", onclick: move |_| ctx.go(Route::Step(Step::Tests, "Med4a".into())), {format!("4 Tests: {tests}")} } }
                            if meds > 0 { button { class: "btn btn-sm js-wait", onclick: move |_| ctx.go(Route::Step(Step::Pharmacy, "dispense".into())), {format!("5 Pharmacy: {meds}")} } }
                            if due > 0 { button { class: "btn btn-sm js-wait", onclick: move |_| { if let Some(b) = b.clone() { crate::billing::open_bill(b); } ctx.go(Route::Step(Step::Billing, "payments".into())); }, {format!("7 Bill: {}", rupees(due))} } }
                            if ctx.has(&format!("{}:queue.work", v.str_("unitCode"))) {
                                span { class: "muted small", "Then" }
                                crate::placement::Discharge { visit_id: v.str_("id"), version: v.int("version"), ondone: move |_| ondone.call(()) }
                            }
                        }
                    }
                }
                if orders().is_none() && can_chart { span { class: "muted small", " (checking orders…)" } }
            }
        }
    }
}
