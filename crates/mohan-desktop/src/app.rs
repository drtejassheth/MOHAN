//! Application shell: sign-in, top bar, ring navigation and routing.
use crate::api::{self, J, STATUS, SESSION_ENDED, fmt_time, human};
use crate::icons::*;
use crate::med1::{code_runner::CodeRunner, episode::EpisodeView};
use crate::screens::{Home, RingView, SubdivisionView};
use dioxus::prelude::*;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Home,
    Ring(String),
    Sub(String),
    Episode(String),
    Code(String),
    Practice(String),
}

/// Shared application state, provided at the root.
#[derive(Clone, Copy, PartialEq)]
pub struct Ctx {
    pub me: Signal<Option<Value>>,
    pub rings: Signal<Vec<Value>>,
    pub route: Signal<Route>,
    pub theme: Signal<String>,
}

impl Ctx {
    pub fn has(&self, p: &str) -> bool {
        self.me.read().as_ref().is_some_and(|m| m.arr("permissions").iter().any(|x| x.as_str() == Some(p)))
    }
    pub fn go(&self, r: Route) {
        let mut route = self.route;
        route.set(r);
    }
    pub fn all_subs(&self) -> Vec<Value> {
        self.rings.read().iter().flat_map(|r| r.arr("divisions").into_iter().flat_map(|d| d.arr("subdivisions"))).collect()
    }
}

pub async fn refresh_me(ctx: Ctx) {
    let (m, c) = (api::get("/v1/me").await, api::get("/v1/catalog").await);
    if let (Ok(m), Ok(c)) = (m, c) {
        let (mut me, mut rings) = (ctx.me, ctx.rings);
        rings.set(c.arr("rings"));
        me.set(Some(m));
    }
}

fn settings_path() -> std::path::PathBuf {
    api::data_dir().join("settings.json")
}

fn read_theme() -> String {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["theme"].as_str().map(String::from))
        .filter(|t| t == "light")
        .unwrap_or_else(|| "dark".into())
}

pub const CSS: &str = include_str!("../assets/styles.css");

#[component]
pub fn App() -> Element {
    let ctx = use_context_provider(|| Ctx {
        me: Signal::new(None),
        rings: Signal::new(vec![]),
        route: Signal::new(Route::Home),
        theme: Signal::new(read_theme()),
    });

    // Theme lives on <html data-theme>, so the stylesheet's :root tokens switch.
    use_effect(move || {
        let t = ctx.theme.read().clone();
        let _ = std::fs::write(settings_path(), serde_json::json!({ "theme": t }).to_string());
        document::eval(&format!("document.documentElement.dataset.theme = '{t}';"));
    });

    // Connection status every 5 s.
    use_future(move || async move {
        loop {
            api::poll_health().await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });

    // Development walk-through (MOHAN_SMOKE_DIR); does nothing in normal use.
    use_hook(move || {
        if crate::smoke::enabled() {
            spawn(crate::smoke::run(ctx));
        }
    });

    // A 401 anywhere ends the session.
    use_effect(move || {
        if SESSION_ENDED.read().is_some() {
            let mut me = ctx.me;
            me.set(None);
        }
    });

    let signed_in = ctx.me.read().is_some();
    rsx! {
        style { {CSS} }
        div { class: "app", spellcheck: "false",
            div { class: "env-banner", role: "note", "DEVELOPMENT BUILD · SYNTHETIC DATA ONLY · DEV-LOCAL IDENTITY — NOT FOR PATIENT CARE" }
            if signed_in { Shell {} } else { Login {} }
        }
    }
}

#[component]
pub fn ThemeToggle() -> Element {
    let ctx = use_context::<Ctx>();
    let dark = *ctx.theme.read() == "dark";
    rsx! {
        button {
            class: "icon-btn",
            title: if dark { "Light theme" } else { "Dark theme" },
            aria_label: if dark { "Switch to light theme" } else { "Switch to dark theme" },
            onclick: move |_| {
                let mut t = ctx.theme;
                let next = if *t.read() == "dark" { "light" } else { "dark" };
                t.set(next.into());
            },
            if dark { SunIcon {} } else { MoonIcon {} }
        }
    }
}

#[component]
fn Clock() -> Element {
    let mut now = use_signal(api::now_ist);
    use_future(move || async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            now.set(api::now_ist());
        }
    });
    let n = now();
    rsx! {
        span { class: "clock",
            {n.format("%I:%M %P").to_string()}
            small { {n.format("%a, %-d %b").to_string()} }
        }
    }
}

fn initials(name: &str) -> String {
    name.split_whitespace().filter(|w| w.chars().next().is_some_and(|c| c.is_ascii_alphabetic())).take(2).filter_map(|w| w.chars().next()).map(|c| c.to_ascii_uppercase()).collect()
}

#[component]
pub fn StatusPill() -> Element {
    let s = STATUS.read().clone();
    if !s.checked {
        return rsx! { span { class: "pill pill-unknown", "◌ Checking server…" } };
    }
    if !s.connected {
        return rsx! {
            span { class: "pill pill-down", role: "status", title: s.error.clone().unwrap_or_default(),
                {format!("✕ DISCONNECTED · last OK {} · changes will NOT be saved", fmt_time(s.last_ok_at.as_deref()))}
            }
        };
    }
    let degraded = s.health["status"] == "degraded";
    let ob = &s.health["outbox"];
    let db = if s.health["database"]["kind"] == "embedded" { "dev DB" } else { "DB" };
    let sync = fmt_time(s.last_ok_at.as_deref()).rsplit(", ").next().unwrap_or("").to_string();
    let queue = if ob.is_object() {
        let dead = ob.int("deadLettered");
        format!(" · queue {}{}", ob.int("pending"), if dead > 0 { format!(" · {dead} FAILED") } else { String::new() })
    } else {
        String::new()
    };
    rsx! {
        span { class: if degraded { "pill pill-warn" } else { "pill pill-ok" }, role: "status",
            span { class: "pulse-dot", aria_hidden: "true" }
            {format!("{} · {db} · sync {sync}{queue}", if degraded { "Degraded" } else { "Online" })}
        }
    }
}

#[component]
fn Login() -> Element {
    let ctx = use_context::<Ctx>();
    let mut facilities = use_signal(Vec::<Value>::new);
    let mut facility = use_signal(String::new);
    let mut username = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let connected = STATUS.read().connected;

    use_effect(move || {
        if STATUS.read().connected && facilities.read().is_empty() {
            spawn(async move {
                if let Ok(r) = api::facilities().await {
                    let list = r.arr("facilities");
                    if facility.read().is_empty() {
                        if let Some(f) = list.first() {
                            facility.set(f.str_("code"));
                        }
                    }
                    facilities.set(list);
                }
            });
        }
    });

    let mut submit = move || {
        if busy() || username.read().is_empty() || password.read().is_empty() {
            return;
        }
        busy.set(true);
        err.set(None);
        spawn(async move {
            let r = api::login(&username(), &password(), &facility()).await;
            password.set(String::new());
            busy.set(false);
            match r {
                Ok(_) => refresh_me(ctx).await,
                Err(e) => err.set(Some(e.to_string())),
            }
        });
    };

    let notice = SESSION_ENDED.read().clone();
    rsx! {
        main { class: "login",
            div { class: "login-orbs", aria_hidden: "true", span {} span {} span {} }
            div { class: "login-theme", ThemeToggle {} }
            div { class: "card login-card",
                div { class: "login-brand",
                    LogoMark { size: 52 }
                    div { h1 { "MOHAN" } p { class: "muted", "Multi-Operative Hospital Administration Network" } }
                }
                div { class: "login-rings", aria_hidden: "true",
                    for c in ["Med", "Mnt", "Adm", "Edu"] {
                        span { key: "{c}", class: "ring-chip ring-{c}", RingIcon { code: c.to_string() } }
                    }
                }
                StatusPill {}
                if let Some(n) = notice { p { class: "alert alert-info", {format!("Signed out: {n}")} } }
                label { "Facility"
                    select { value: "{facility}", onchange: move |e| facility.set(e.value()),
                        for f in facilities.read().iter() {
                            option { key: "{f.str_(\"code\")}", value: f.str_("code"), {format!("{} — {}", f.str_("code"), f.str_("name"))} }
                        }
                    }
                }
                label { "Username"
                    input { autofocus: true, autocomplete: "username", value: "{username}", oninput: move |e| username.set(e.value()),
                        onkeydown: move |e| if e.key() == Key::Enter { submit() } }
                }
                label { "Password"
                    input { r#type: "password", autocomplete: "current-password", value: "{password}", oninput: move |e| password.set(e.value()),
                        onkeydown: move |e| if e.key() == Key::Enter { submit() } }
                }
                if let Some(e) = err() { p { class: "alert alert-error", role: "alert", "{e}" } }
                button { class: "btn btn-primary", disabled: busy() || !connected, onclick: move |_| submit(),
                    if busy() { "Signing in…" } else { "Sign in" }
                }
                p { class: "muted small", "Development sign-in. Production uses the hospital identity provider (OIDC + MFA)." }
            }
        }
    }
}

#[component]
fn Shell() -> Element {
    let ctx = use_context::<Ctx>();
    let mut opened = use_signal(HashSet::<String>::new);
    let me = ctx.me.read().clone().unwrap_or_default();
    let route = ctx.route.read().clone();
    let active_ring: Option<String> = match &route {
        Route::Ring(c) => Some(c.clone()),
        Route::Sub(c) => Some(c[..3].to_string()),
        Route::Home => None,
        _ => Some("Med".into()),
    };
    let display = me["user"].str_("displayName");
    let roles: Vec<String> = me.arr("roles").iter().filter_map(|r| r.as_str().map(String::from)).collect();
    let role_text = if roles.is_empty() { "no role".to_string() } else { roles.iter().map(|r| human(r)).collect::<Vec<_>>().join(", ") };
    let bg = me.arr("breakGlass");
    let rings = ctx.rings.read().clone();

    rsx! {
        header { class: "topbar",
            button { class: "brand", aria_label: "MOHAN home", onclick: move |_| ctx.go(Route::Home),
                LogoMark {}
                span { class: "wordmark", "MOHAN" small { "Hospital Network" } }
            }
            span { class: "facility", title: "Current facility", {me["facility"].str_("code")} }
            StatusPill {}
            span { class: "spacer" }
            Clock {}
            span { class: "user-chip", title: roles.join(", "),
                span { class: "avatar", aria_hidden: "true", {let i = initials(&display); if i.is_empty() { "•".to_string() } else { i }} }
                span { class: "user-text", "{display}" small { "{role_text}" } }
            }
            ThemeToggle {}
            button { class: "icon-btn", aria_label: "Sign out", title: "Sign out",
                onclick: move |_| {
                    spawn(async move {
                        api::logout().await;
                        let (mut m, mut r) = (ctx.me, ctx.route);
                        m.set(None);
                        r.set(Route::Home);
                    });
                },
                LogoutIcon {}
            }
        }
        if !bg.is_empty() {
            div { class: "bg-banner", role: "alert",
                {format!("BREAK-GLASS ACTIVE for {} — every action is flagged for review",
                    bg.iter().map(|b| format!("{} until {}", b.str_("patientRef"), fmt_time(b.ostr("expiresAt").as_deref()))).collect::<Vec<_>>().join("; "))}
            }
        }
        div { class: "layout",
            nav { class: "sidenav", aria_label: "Process rings",
                button { class: if route == Route::Home { "nav-item active" } else { "nav-item" }, onclick: move |_| ctx.go(Route::Home),
                    span { class: "nav-icon", HomeIcon {} } "Command centre"
                }
                div { class: "nav-section", "Process rings" }
                for r in rings.iter() {
                    {
                        let code = r.str_("code");
                        let is_active = active_ring.as_deref() == Some(code.as_str());
                        let c2 = code.clone();
                        rsx! {
                            div { key: "{code}", class: "nav-ring ring-{code}",
                                button { class: if is_active { "nav-item active" } else { "nav-item" }, aria_expanded: is_active,
                                    onclick: move |_| ctx.go(Route::Ring(c2.clone())),
                                    span { class: "nav-icon", RingIcon { code: code.clone() } }
                                    {r.str_("name")}
                                    span { class: "nav-code", "{code}" }
                                }
                                if is_active {
                                    for d in r.arr("divisions") {
                                        {
                                            let dcode = d.str_("code");
                                            let open = opened.read().contains(&dcode) || matches!(&route, Route::Sub(s) if s.starts_with(&dcode));
                                            let dc2 = dcode.clone();
                                            rsx! {
                                                div { key: "{dcode}", class: "nav-div",
                                                    button { class: if open { "nav-div-title open" } else { "nav-div-title" }, aria_expanded: open, title: d.str_("formalName"),
                                                        onclick: move |_| {
                                                            let mut o = opened.write();
                                                            if !o.remove(&dc2) { o.insert(dc2.clone()); }
                                                        },
                                                        span { class: "nav-code", "{dcode}" }
                                                        {d.str_("name")}
                                                    }
                                                    if open {
                                                        for s in d.arr("subdivisions") {
                                                            {
                                                                let scode = s.str_("code");
                                                                let active = matches!(&route, Route::Sub(x) if *x == scode);
                                                                let cls = format!("nav-sub {} {}", if active { "active" } else { "" }, if s.flag("canView") { "" } else { "dim" });
                                                                let s2 = scode.clone();
                                                                rsx! {
                                                                    button { key: "{scode}", class: cls, title: format!("{} · {}", scode, s.str_("formalName")),
                                                                        onclick: move |_| ctx.go(Route::Sub(s2.clone())),
                                                                        span { class: "nav-code", {scode[scode.len() - 2..].to_string()} }
                                                                        {s.str_("name")}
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
                }
            }
            main { class: "content",
                match route.clone() {
                    Route::Home => rsx! { Home {} },
                    Route::Ring(c) => rsx! { RingView { code: c } },
                    Route::Sub(c) => rsx! { SubdivisionView { key: "{c}", code: c } },
                    Route::Episode(id) => rsx! { EpisodeView { key: "{id}", id: id } },
                    Route::Code(id) => rsx! { CodeRunner { key: "{id}", id: Some(id), practice: None } },
                    Route::Practice(p) => { let pk = format!("practice-{p}"); rsx! { CodeRunner { key: "{pk}", id: None, practice: Some(p) } } },
                }
            }
        }
    }
}
