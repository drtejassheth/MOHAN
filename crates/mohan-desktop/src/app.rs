//! Application shell: sign-in, top bar, ring navigation and routing.
use crate::api::{self, J, STATUS, SESSION_ENDED, fmt_time, human};
use crate::icons::*;
use crate::med1::{arrival::ArrivalForm, code_runner::CodeRunner, episode::EpisodeView};
use crate::screens::{Home, RingView, SubdivisionView};
use dioxus::prelude::*;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Home,
    Arrival,
    Ring(String),
    Sub(String),
    Episode(String),
    Code(String),
    Practice(String),
    Radha(String),
    Patient(String),
    Visits,
    Screen(String),
    BedSetup,
    Lists,
    List(String),
    Forms,
    Reports,
    /// A step of the patient's visit, with the tab to open.
    Step(crate::journey::Step, String),
    /// A hospital support area, with the tab to open.
    Area(crate::journey::Area, String),
    Departments,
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
    /// Go to a screen. Older addresses are sent to where that work now lives: department sections worked
    /// in the journey open their step or area, the arrival form opens step 1.
    pub fn go(&self, r: Route) {
        use crate::journey::{Step, route_for_section};
        let r = match r {
            Route::Arrival => Route::Step(Step::Arrive, "new".into()),
            Route::Sub(c) => route_for_section(&c).unwrap_or(Route::Sub(c)),
            other => other,
        };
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

fn read_settings() -> Value {
    crate::platform::store_read("settings.json").and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}))
}

fn save_setting(key: &str, value: Value) {
    let mut s = read_settings();
    s[key] = value;
    crate::platform::store_write("settings.json", &s.to_string());
}

fn read_theme() -> String {
    read_settings()["theme"].as_str().filter(|t| *t == "light").unwrap_or("dark").to_string()
}

/// DEVELOPMENT ONLY: the account the app opens with when the server allows password-free sign-in.
pub const DEFAULT_OPEN_USER: &str = "master.demo";

/// Whether the server offers password-free sign-in (None until the server has answered).
pub static OPEN_ACCESS: GlobalSignal<Option<bool>> = Signal::global(|| None);
static OPEN_ERROR: GlobalSignal<Option<String>> = Signal::global(|| None);
static OPEN_ASKED: GlobalSignal<bool> = Signal::global(|| false);

/// Sign in without a password as `username` (falling back to the default account), then load the user.
pub async fn open_sign_in(ctx: Ctx, username: &str) -> bool {
    let fac = read_settings()["facility"].as_str().unwrap_or("FAC-01").to_string();
    let mut r = api::open_login(username, &fac).await;
    if r.is_err() && username != DEFAULT_OPEN_USER {
        r = api::open_login(DEFAULT_OPEN_USER, &fac).await;
    }
    match r {
        Ok(v) => {
            save_setting("user", v["user"]["username"].clone());
            *OPEN_ERROR.write() = None;
            refresh_me(ctx).await;
            true
        }
        Err(e) => {
            *OPEN_ERROR.write() = Some(e.to_string());
            false
        }
    }
}

fn saved_user() -> String {
    read_settings()["user"].as_str().unwrap_or(DEFAULT_OPEN_USER).to_string()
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
        save_setting("theme", serde_json::json!(t));
        document::eval(&format!("document.documentElement.dataset.theme = '{t}';"));
    });

    // Connection status every 5 s.
    use_future(move || async move {
        loop {
            api::poll_health().await;
            crate::platform::sleep(std::time::Duration::from_secs(5)).await;
        }
    });

    // Installed app with automatic updates on: look for a new version now and then.
    use_future(crate::platform::update_checks);

    // Development walk-through (MOHAN_SMOKE_DIR); does nothing in normal use.
    use_hook(move || {
        if crate::smoke::enabled() {
            spawn(crate::smoke::run(ctx));
        }
    });

    // Ask the server once whether it offers password-free sign-in; if so, open straight in.
    use_effect(move || {
        if STATUS.read().connected && !*OPEN_ASKED.peek() && !crate::smoke::signs_in() {
            *OPEN_ASKED.write() = true;
            spawn(async move {
                let Ok(r) = api::facilities().await else {
                    *OPEN_ASKED.write() = false; // ask again on the next health tick
                    return;
                };
                let open = r.flag("openAccess");
                *OPEN_ACCESS.write() = Some(open);
                if open && ctx.me.peek().is_none() {
                    open_sign_in(ctx, &saved_user()).await;
                }
            });
        }
    });

    // A 401 anywhere ends the session; with password-free sign-in the app simply signs in again.
    use_effect(move || {
        if SESSION_ENDED.read().is_some() {
            let mut me = ctx.me;
            me.set(None);
            if *OPEN_ACCESS.peek() == Some(true) {
                spawn(async move {
                    open_sign_in(ctx, &saved_user()).await;
                });
            }
        }
    });

    let signed_in = ctx.me.read().is_some();
    // Until the server says otherwise, show "Opening…" rather than a password form.
    let opening = !signed_in && !crate::smoke::signs_in() && *OPEN_ACCESS.read() != Some(false);
    rsx! {
        style { {CSS} }
        div { class: "app", spellcheck: "false",
            div { class: "env-banner", role: "note", title: "Development build · synthetic data only · no password (this computer only)", "TEST VERSION · NOT FOR PATIENT CARE" }
            if signed_in { Shell {} } else if opening { Opening {} } else { Login {} }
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
            crate::platform::sleep(std::time::Duration::from_secs(15)).await;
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
    let db = match s.health["database"]["kind"].as_str() { Some("embedded") => "dev DB", Some("browser") => "this browser", _ => "DB" };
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

/// Shown for the moment between start-up and the automatic sign-in.
#[component]
fn Opening() -> Element {
    let ctx = use_context::<Ctx>();
    let err = OPEN_ERROR.read().clone();
    rsx! {
        main { class: "login",
            div { class: "login-orbs", aria_hidden: "true", span {} span {} span {} }
            div { class: "card login-card",
                div { class: "login-brand",
                    LogoMark { size: 52 }
                    div { h1 { "MOHAN" } p { class: "muted", "Hospital Network" } }
                }
                // The installed app is still starting its own server: "disconnected" would only alarm.
                if STATUS.read().connected || !crate::platform::own_server() { StatusPill {} }
                if let Some(e) = err {
                    p { class: "alert alert-error", role: "alert", "Could not open MOHAN: {e}" }
                    button { class: "btn btn-primary", onclick: move |_| { spawn(async move { open_sign_in(ctx, DEFAULT_OPEN_USER).await; }); }, "Try again" }
                } else {
                    p { class: "muted", if STATUS.read().connected { "Opening…" } else { {crate::platform::starting_text()} } }
                }
            }
        }
    }
}

/// DEVELOPMENT ONLY: switch to another person's view without a password (to see what each role sees).
#[component]
fn SwitchUser(current: String) -> Element {
    let ctx = use_context::<Ctx>();
    let mut open = use_signal(|| false);
    let mut users = use_signal(Vec::<Value>::new);
    let mut busy = use_signal(|| false);
    let me = ctx.me.read().clone().unwrap_or_default();
    let display = me["user"].str_("displayName");
    let roles: Vec<String> = me.arr("roles").iter().filter_map(|r| r.as_str().map(String::from)).collect();
    let role_text = if roles.is_empty() { "no role".to_string() } else { roles.iter().map(|r| human(r).replace("hr ", "HR ")).collect::<Vec<_>>().join(", ") };
    let fac = me["facility"].str_("code");
    let toggle = move |_| {
        let now = !open();
        open.set(now);
        if now && users.read().is_empty() {
            let fac = fac.clone();
            spawn(async move {
                if let Ok(r) = api::open_users(&fac).await {
                    users.set(r.arr("users"));
                }
            });
        }
    };
    rsx! {
        div { class: "switch-user",
            button { class: "user-chip", title: "Switch user (development: no password)", aria_haspopup: "menu", aria_expanded: open(), onclick: toggle,
                span { class: "avatar", aria_hidden: "true", {let i = initials(&display); if i.is_empty() { "•".to_string() } else { i }} }
                span { class: "user-text", "{display}" small { "{role_text}" } }
                span { class: "chev", aria_hidden: "true", "▾" }
            }
            if open() {
                div { class: "user-menu card", role: "menu",
                    p { class: "small muted", "View as" }
                    if users.read().is_empty() { p { class: "small muted", "Loading…" } }
                    for u in users.read().iter() {
                        {
                            let un = u.str_("username");
                            let is_me = un == current;
                            let roles = u.arr("roles").iter().filter_map(|r| r.as_str().map(String::from)).collect::<Vec<_>>().join(", ");
                            let un2 = un.clone();
                            rsx! {
                                button { key: "{un}", role: "menuitem", class: if is_me { "user-item on" } else { "user-item" }, disabled: busy() || is_me,
                                    onclick: move |_| {
                                        let un = un2.clone();
                                        busy.set(true);
                                        spawn(async move {
                                            api::logout().await;
                                            let mut r = ctx.route;
                                            r.set(Route::Home);
                                            open_sign_in(ctx, &un).await;
                                            busy.set(false);
                                            open.set(false);
                                        });
                                    },
                                    strong { {u.str_("displayName")} }
                                    small { "{roles}" }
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
                    div { h1 { "MOHAN" } p { class: "muted", "Hospital Network" } }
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
                            option { key: "{f.str_(\"code\")}", value: f.str_("code"), selected: facility().to_string() == f.str_("code"), {format!("{} — {}", f.str_("code"), f.str_("name"))} }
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
                
            }
        }
    }
}

#[component]
fn Shell() -> Element {
    let ctx = use_context::<Ctx>();
    let me = ctx.me.read().clone().unwrap_or_default();
    let route = ctx.route.read().clone();
    let active_ring: Option<String> = match &route {
        Route::Ring(c) => Some(c.clone()),
        Route::Sub(c) => Some(c[..3].to_string()),
        _ => None,
    };
    // Each role opens on its own step when someone signs in (or switches user).
    let mut opened_for = use_signal(String::new);
    use_effect(move || {
        let uid = ctx.me.read().as_ref().map(|m| m["user"].str_("id")).unwrap_or_default();
        if !uid.is_empty() && *opened_for.peek() != uid {
            opened_for.set(uid);
            if *ctx.route.peek() == Route::Home {
                if let Some(r) = crate::journey::opening_route(&ctx) {
                    ctx.go(r);
                }
            }
        }
    });
    let display = me["user"].str_("displayName");
    let roles: Vec<String> = me.arr("roles").iter().filter_map(|r| r.as_str().map(String::from)).collect();
    let role_text = if roles.is_empty() { "no role".to_string() } else { roles.iter().map(|r| human(r).replace("hr ", "HR ")).collect::<Vec<_>>().join(", ") };
    let bg = me.arr("breakGlass");
    let rings = ctx.rings.read().clone();
    let open_access = *OPEN_ACCESS.read() == Some(true);

    rsx! {
        header { class: "topbar",
            button { class: "brand", aria_label: "MOHAN home", onclick: move |_| ctx.go(Route::Home),
                LogoMark {}
                span { class: "wordmark", "MOHAN" small { "Hospital Network" } }
            }
            span { class: "facility", title: "Current facility", {me["facility"].str_("code")} }
            StatusPill {}
            span { class: "spacer" }
            if ctx.has("Adm1a:patient.read") { crate::patients::PatientSearchBox {} }
            if ctx.has("Med1a:episode.register") {
                button { class: "btn btn-primary topbar-action", title: "Register a patient arriving at the emergency department",
                    onclick: move |_| ctx.go(Route::Arrival), "+ Arrival" }
            }
            Clock {}
            if open_access {
                SwitchUser { current: me["user"].str_("username") }
            } else {
                span { class: "user-chip", title: roles.join(", "),
                    span { class: "avatar", aria_hidden: "true", {let i = initials(&display); if i.is_empty() { "•".to_string() } else { i }} }
                    span { class: "user-text", "{display}" small { "{role_text}" } }
                }
            }
            ThemeToggle {}
            if !open_access { button { class: "icon-btn", aria_label: "Sign out", title: "Sign out",
                onclick: move |_| {
                    spawn(async move {
                        api::logout().await;
                        let (mut m, mut r) = (ctx.me, ctx.route);
                        m.set(None);
                        r.set(Route::Home);
                    });
                },
                LogoutIcon {}
            } }
        }
        crate::platform::UpdateBar {}
        if !bg.is_empty() {
            div { class: "bg-banner", role: "alert",
                {format!("BREAK-GLASS ACTIVE for {} — every action is flagged for review",
                    bg.iter().map(|b| format!("{} until {}", b.str_("patientRef"), fmt_time(b.ostr("expiresAt").as_deref()))).collect::<Vec<_>>().join("; "))}
            }
        }
        div { class: "layout",
            nav { class: "sidenav", aria_label: "Main menu",
                {nav_item(ctx, route == Route::Home, "⌂", "My work", Route::Home)}
                if ctx.has("Adm1a:patient.read") {
                    {nav_item(ctx, route == Route::Visits, "⌕", "Find patient", Route::Visits)}
                    {nav_item(ctx, matches!(route, Route::Lists | Route::List(_)), "☰", "Lists", Route::Lists)}
                }
                if crate::journey::Step::ALL.iter().any(|s| !crate::journey::step_tabs(&ctx, *s).is_empty()) { div { class: "nav-section", "Journey" } }
                for s in crate::journey::Step::ALL {
                    {
                        let tabs = crate::journey::step_tabs(&ctx, s);
                        let on = matches!(&route, Route::Step(x, _) if *x == s);
                        rsx! {
                            if let Some((k, _)) = tabs.first().cloned() {
                                button { key: "{s.num()}", class: if on { "nav-item active" } else { "nav-item" }, title: s.blurb(), onclick: move |_| ctx.go(Route::Step(s, k.clone())),
                                    span { class: "nav-icon nav-num", "{s.num()}" } {s.name()}
                                }
                            }
                        }
                    }
                }
                div { class: "nav-section", "Hospital" }
                for a in crate::journey::Area::ALL {
                    {
                        let tabs = crate::journey::area_tabs(&ctx, a);
                        let on = matches!(&route, Route::Area(x, _) if *x == a);
                        let icon = match a { crate::journey::Area::Stores => "▣", crate::journey::Area::Staff => "◔", crate::journey::Area::It => "⚙" };
                        rsx! {
                            if let Some((k, _)) = tabs.first().cloned() {
                                button { key: "{a.name()}", class: if on { "nav-item active" } else { "nav-item" }, onclick: move |_| ctx.go(Route::Area(a, k.clone())),
                                    span { class: "nav-icon", "{icon}" } {a.name()}
                                }
                            }
                        }
                    }
                }
                if ctx.has("Adm3d:report.view") { {nav_item(ctx, route == Route::Reports, "▤", "Reports", Route::Reports)} }
                if ctx.has("Med2a:chart.write") || ctx.has("Edu3d:form.design") { {nav_item(ctx, route == Route::Forms, "✎", "Forms", Route::Forms)} }
                {nav_item(ctx, matches!(route, Route::Departments | Route::Ring(_) | Route::Sub(_)), "◎", "Departments", Route::Departments)}
                if matches!(route, Route::Departments | Route::Ring(_) | Route::Sub(_)) {
                    for r in rings.iter() {
                        {
                            let code = r.str_("code");
                            let c2 = code.clone();
                            let here = active_ring.as_deref() == Some(code.as_str());
                            rsx! {
                                button { key: "{code}", class: format!("nav-dept ring-{code}{}", if here { " active" } else { "" }), onclick: move |_| ctx.go(Route::Ring(c2.clone())),
                                    {r.str_("name")}
                                }
                            }
                        }
                    }
                }
            }
            main { class: "content",
                match route.clone() {
                    Route::Home => rsx! { Home {} },
                    Route::Arrival => rsx! { ArrivalForm {} },

                    Route::Patient(id) => rsx! { crate::patients::PatientPage { key: "{id}", id: id } },
                    Route::Visits => rsx! { crate::journey::FindPage {} },
                    Route::Step(st, t) => rsx! { crate::journey::StepPage { key: "{st:?}", step: st, tab: t } },
                    Route::Area(a, t) => rsx! { crate::journey::AreaPage { key: "{a:?}", area: a, tab: t } },
                    Route::Departments => rsx! { crate::journey::DepartmentsPage {} },
                    Route::Screen(c) => rsx! { crate::placement::QueueScreen { key: "{c}", code: c } },
                    Route::BedSetup => rsx! { crate::wards::BedSetup {} },
                    Route::Lists => rsx! { crate::lists::ListsPage {} },
                    Route::List(id) => rsx! { crate::lists::ListPage { key: "{id}", id: id } },
                    Route::Forms => rsx! { crate::forms::FormsPage {} },
                    Route::Reports => rsx! { crate::admin::ReportsPage {} },
                    Route::Ring(c) => rsx! { RingView { code: c } },
                    Route::Sub(c) => rsx! { SubdivisionView { key: "{c}", code: c } },
                    Route::Episode(id) => rsx! { EpisodeView { key: "{id}", id: id } },
                    Route::Code(id) => rsx! { CodeRunner { key: "{id}", id: Some(id), practice: None } },
                    Route::Practice(p) => { let pk = format!("practice-{p}"); rsx! { CodeRunner { key: "{pk}", id: None, practice: Some(p) } } },
                    Route::Radha(id) => rsx! { crate::radha::RadhaRecordView { key: "{id}", id: id } },
                }
            }
        }
    }
}

fn nav_item(ctx: Ctx, on: bool, icon: &'static str, label: &'static str, to: Route) -> Element {
    rsx! {
        button { class: if on { "nav-item active" } else { "nav-item" }, onclick: move |_| ctx.go(to.clone()),
            span { class: "nav-icon", "{icon}" } "{label}"
        }
    }
}
