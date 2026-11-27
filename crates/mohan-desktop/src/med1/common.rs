//! Shared widgets for the Medical-ring screens.
use crate::api::{ApiResult, J, human};
use dioxus::prelude::*;
use serde_json::Value;
use std::future::Future;

#[component]
pub fn TriagePill(cat: Option<String>) -> Element {
    match cat {
        None => rsx! { span { class: "tri tri-none", "NOT TRIAGED" } },
        Some(c) => rsx! { span { class: "tri tri-{c.to_lowercase()}", "{c}" } },
    }
}

/// A small ⓘ that shows longer help on hover or keyboard focus, keeping screens to short labels.
#[component]
pub fn Info(text: String) -> Element {
    rsx! { span { class: "info", tabindex: "0", role: "note", aria_label: "{text}", "data-tip": "{text}", "i" } }
}

/// Protocol approval state as a short badge; the source and full meaning are in the hover tip.
#[component]
pub fn ContentBadge(status: Option<String>, label: Option<String>) -> Element {
    let (cls, short, long) = match status.as_deref().unwrap_or("unknown") {
        "approved" => ("ok", "Approved", "Protocol approved"),
        "in_review" => ("warn", "Unapproved", "Protocol pending clinical-governance approval — verify against source before acting"),
        "not_configured" => ("bad", "Not configured", "No approved protocol configured"),
        "retired" => ("bad", "Retired", "Protocol retired — do not use"),
        _ => ("warn", "Unknown", "Protocol status unknown"),
    };
    let tip = match label { Some(l) => format!("{l}: {long}"), None => long.to_string() };
    rsx! {
        span { class: "content-badge cb-{cls}", role: "note", tabindex: "0", aria_label: "{tip}", "data-tip": "{tip}", "{short}" }
    }
}

/// Approval state of a content version, from an episode bundle's `content` list.
pub fn status_of(b: &Value, code: &str, version: &str) -> Option<String> {
    b.arr("content").into_iter().find(|c| c.str_("code") == code && c.str_("version") == version).map(|c| c.str_("status"))
}

#[component]
pub fn PatientBanner(b: Value) -> Element {
    let p = &b["patient"];
    let e = &b["episode"];
    let mtp_active = b.arr("mtp").iter().any(|m| m["deactivatedAt"].is_null());
    let code_active = b.arr("codes").iter().any(|c| c.str_("status") == "active");
    let age = match p.num("ageYears") {
        Some(a) => format!("{}{} y", if p.flag("ageIsEstimate") { "~" } else { "" }, a),
        None => "age unknown".into(),
    };
    rsx! {
        div { class: "pt-banner", aria_label: "Patient banner",
            div { class: "pt-main",
                span { class: "pt-name", {p.str_("label")} }
                if p.flag("provisional") { span { class: "badge badge-warn", title: "Identity not yet verified", "PROVISIONAL ID" } }
                span { class: "pt-meta", "UHID " strong { class: "code", {p.str_("uhid")} } }
                span { class: "pt-meta", {format!("{}, {age}", p.str_("sex"))} }
                if let Some(w) = e.num("weightKg") { span { class: "pt-meta", {format!("{}{} kg", if e.flag("weightIsEstimate") { "~" } else { "" }, w)} } }
                span { class: "pt-meta", {e.str_("episodeNo")} }
            }
            div { class: "pt-flags",
                TriagePill { cat: e.ostr("triageCategory") }
                span { class: "badge", {format!("{} · {}", e.str_("area").to_uppercase(), human(&e.str_("status")))} }
                if e.flag("mlc") { span { class: "badge badge-bad", "MLC" } }
                if mtp_active { span { class: "badge badge-bad blink", "MTP ACTIVE" } }
                if code_active { span { class: "badge badge-bad blink", "CODE IN PROGRESS" } }
            }
        }
    }
}

/// Uniform pending / saved / failed state for an action.
#[derive(Clone, Copy, PartialEq)]
pub struct Act {
    pub busy: Signal<bool>,
    pub ok: Signal<Option<String>>,
    pub err: Signal<Option<String>>,
}

pub fn use_act() -> Act {
    Act { busy: use_signal(|| false), ok: use_signal(|| None), err: use_signal(|| None) }
}

impl Act {
    pub fn busy(&self) -> bool {
        *self.busy.read()
    }
    /// Run a request; on success show `ok_msg` (if any) and return the body.
    pub async fn run(self, ok_msg: Option<&str>, fut: impl Future<Output = ApiResult>) -> Option<Value> {
        let (mut busy, mut ok, mut err) = (self.busy, self.ok, self.err);
        busy.set(true);
        ok.set(None);
        err.set(None);
        let r = fut.await;
        busy.set(false);
        match r {
            Ok(v) => {
                ok.set(ok_msg.map(String::from));
                Some(v)
            }
            Err(e) => {
                err.set(Some(e.to_string()));
                None
            }
        }
    }
    pub fn fail(self, msg: impl Into<String>) {
        let mut err = self.err;
        err.set(Some(msg.into()));
    }
}

#[component]
pub fn ActStatus(act: Act) -> Element {
    rsx! {
        if (act.busy)() { span { class: "save save-pending", role: "status", "Saving… (not yet confirmed)" } }
        if let Some(m) = (act.ok)() { span { class: "save save-ok", role: "status", "✓ {m}" } }
        if let Some(m) = (act.err)() { span { class: "save save-fail", role: "alert", "✕ Not saved: {m}" } }
    }
}

/// Number input that keeps "empty" distinct from zero (missing is never assumed normal).
#[component]
pub fn NumField(
    label: String,
    value: Option<f64>,
    onchange: EventHandler<Option<f64>>,
    #[props(default)] unit: Option<String>,
    #[props(default)] min: Option<f64>,
    #[props(default)] max: Option<f64>,
    #[props(default)] step: Option<String>,
) -> Element {
    let v = value.map(|x| if x.fract() == 0.0 { format!("{}", x as i64) } else { x.to_string() }).unwrap_or_default();
    rsx! {
        label { class: "num", "{label}"
            span { class: "num-wrap",
                input {
                    r#type: "number", inputmode: "decimal", value: "{v}",
                    min: min.map(|m| m.to_string()), max: max.map(|m| m.to_string()), step: step.unwrap_or_else(|| "any".into()),
                    oninput: move |e| {
                        let s = e.value();
                        onchange.call(if s.trim().is_empty() { None } else { s.trim().parse::<f64>().ok() });
                    }
                }
                if let Some(u) = unit { span { class: "unit", "{u}" } }
            }
        }
    }
}

/// A button that asks for confirmation in place (no blocking dialogs).
#[component]
pub fn ConfirmButton(label: String, question: String, onconfirm: EventHandler<()>, #[props(default)] class: Option<String>, #[props(default)] disabled: bool) -> Element {
    let mut asking = use_signal(|| false);
    let cls = class.unwrap_or_else(|| "btn".into());
    if asking() {
        rsx! {
            span { class: "confirm-row",
                span { class: "small strong", "{question}" }
                button { class: "{cls}", onclick: move |_| { asking.set(false); onconfirm.call(()); }, "Yes, confirm" }
                button { class: "btn", onclick: move |_| asking.set(false), "Cancel" }
            }
        }
    } else {
        rsx! { button { class: "{cls}", disabled: disabled, onclick: move |_| asking.set(true), "{label}" } }
    }
}

/// A button that opens an inline reason box (replaces `prompt()`), then calls back with the reason.
#[component]
pub fn ReasonButton(label: String, placeholder: String, #[props(default = 5)] min: usize, onsubmit: EventHandler<String>, #[props(default)] class: Option<String>) -> Element {
    let mut open = use_signal(|| false);
    let mut text = use_signal(String::new);
    let cls = class.unwrap_or_else(|| "btn btn-sm".into());
    if open() {
        let ok = text.read().trim().chars().count() >= min;
        rsx! {
            span { class: "confirm-row",
                input { placeholder: "{placeholder}", value: "{text}", oninput: move |e| text.set(e.value()) }
                button { class: "{cls}", disabled: !ok, onclick: move |_| { let t = text.read().trim().to_string(); open.set(false); text.set(String::new()); onsubmit.call(t); }, "OK" }
                button { class: "btn btn-sm", onclick: move |_| open.set(false), "Cancel" }
            }
        }
    } else {
        rsx! { button { class: "{cls}", onclick: move |_| open.set(true), "{label}" } }
    }
}
