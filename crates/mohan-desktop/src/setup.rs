//! Real-hospital use: the first-time set-up, choosing and changing a password, and backups.
use crate::api::{self, J, fmt_time};
use crate::app::{Ctx, Gate, GATE, Route, refresh_me};
use crate::med1::common::{ActStatus, ConfirmButton, Info, use_act};
use dioxus::prelude::*;
use mohan_core::security::{password_problems, short_code_ok, suggest_short_code};
use serde_json::{Value, json};

/// What the server said about set-up: the real hospitals here, whether one can be set up, and whether the
/// demonstration hospital can be opened (None until the server has answered).
pub static SETUP: GlobalSignal<Option<Value>> = Signal::global(|| None);

/// The change-password window is open (drawn at the top of the app, outside the header).
pub static CHANGE_PW: GlobalSignal<bool> = Signal::global(|| false);

/// Ask the server again. False when it could not be reached.
pub async fn refresh() -> bool {
    match api::setup_status().await {
        Ok(v) => {
            *crate::app::OPEN_ACCESS.write() = Some(v["demo"].flag("available"));
            *SETUP.write() = Some(v);
            true
        }
        Err(_) => false,
    }
}

pub fn status() -> Value {
    SETUP.read().clone().unwrap_or_default()
}

/// A password that is easy to say aloud and type once ("Kite-4827-Lamp"); the person replaces it at first sign-in.
pub fn suggest_password() -> String {
    const WORDS: [&str; 32] = [
        "Kite", "Lamp", "Mango", "River", "Tiger", "Cloud", "Stone", "Maple", "Coral", "Amber", "Cedar", "Lotus", "Pearl", "Olive", "Raven", "Sunny", "Tulip", "Violet", "Willow",
        "Zebra", "Banyan", "Cobalt", "Dahlia", "Ember", "Falcon", "Ginger", "Harbor", "Indigo", "Jasmin", "Koala", "Lemon", "Neem",
    ];
    let b = *uuid::Uuid::new_v4().as_bytes();
    let n = 1000 + (u16::from_le_bytes([b[2], b[3]]) % 9000);
    format!("{}-{n}-{}", WORDS[(b[0] % 32) as usize], WORDS[(b[1] % 32) as usize])
}

fn problems_list(problems: &[String]) -> Element {
    rsx! {
        if !problems.is_empty() {
            ul { class: "pw-rules",
                for p in problems.iter() { li { key: "{p}", "{p}" } }
            }
        }
    }
}

// ---------------- First-time set-up ----------------

#[component]
pub fn SetupWizard() -> Element {
    let ctx = use_context::<Ctx>();
    let mut name = use_signal(String::new);
    let mut code = use_signal(String::new);
    let mut code_typed = use_signal(|| false);
    let mut address = use_signal(String::new);
    let mut phone = use_signal(String::new);
    let mut admin = use_signal(String::new);
    let mut username = use_signal(String::new);
    let mut pw = use_signal(String::new);
    let mut pw2 = use_signal(String::new);
    let mut key = use_signal(String::new);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let st = status();
    let key_needed = st.flag("keyNeeded");
    let has_demo = st["demo"].flag("available");

    let problems = if pw.read().is_empty() { vec![] } else { password_problems(&pw.read(), &username.read()) };
    let user_ok = {
        let u = username.read();
        u.len() >= 3 && u.len() <= 40 && u.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
    };
    let ready = name.read().trim().chars().count() >= 3
        && short_code_ok(&code.read())
        && admin.read().trim().chars().count() >= 3
        && user_ok
        && !pw.read().is_empty()
        && problems.is_empty()
        && *pw.read() == *pw2.read()
        && (!key_needed || !key.read().trim().is_empty());

    let mut submit = move || {
        if busy() {
            return;
        }
        busy.set(true);
        err.set(None);
        let mut body = json!({ "hospitalName": name.read().trim(), "shortCode": code(), "adminName": admin.read().trim(), "username": username(), "password": pw() });
        if !address.read().trim().is_empty() {
            body["address"] = json!(address.read().trim());
        }
        if !phone.read().trim().is_empty() {
            body["phone"] = json!(phone.read().trim());
        }
        if !key.read().trim().is_empty() {
            body["setupKey"] = json!(key.read().trim());
        }
        let password = pw();
        // Outlives this screen: it goes away the moment the hospital exists, while the sign-in is still running.
        dioxus::core::spawn_forever(async move {
            match api::setup_create(body).await {
                Ok(r) => {
                    // Sign in at once with what was just typed, and open the hospital's details to finish them.
                    let signed = api::login(&r.str_("username"), &password, &r.str_("facilityCode")).await;
                    refresh().await;
                    if signed.is_ok() {
                        let mut route = ctx.route;
                        route.set(Route::Area(crate::journey::Area::It, "hospital".into()));
                        refresh_me(ctx).await;
                    }
                    *GATE.write() = Gate::Login;
                }
                Err(e) => {
                    err.set(Some(e.to_string()));
                    busy.set(false);
                }
            }
        });
    };

    rsx! {
        main { class: "login",
            div { class: "login-orbs", aria_hidden: "true", span {} span {} span {} }
            div { class: "login-theme", crate::app::ThemeToggle {} }
            div { class: "card login-card setup-card",
                div { class: "login-brand",
                    crate::icons::LogoMark { size: 44 }
                    div { h1 { "MOHAN" } p { class: "muted", "Set up your hospital" } }
                }
                p { class: "muted small", "Done once. It creates your hospital, empty and ready, with you as its owner. Everything here can be changed later except the short code." }
                label { "Hospital name"
                    input { autofocus: true, value: "{name}", maxlength: 120, oninput: move |e| {
                        name.set(e.value());
                        if !code_typed() { code.set(suggest_short_code(&e.value())); }
                    } }
                }
                div { class: "setup-two",
                    label { span { "Short code " Info { text: "2 to 8 capital letters or digits. It starts every patient number (for example SKH-000123) and is typed at sign-in. It cannot be changed later.".to_string() } }
                        input { value: "{code}", maxlength: 8, oninput: move |e| { code_typed.set(true); code.set(e.value().to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()); } }
                    }
                    label { "Phone"
                        input { value: "{phone}", maxlength: 40, oninput: move |e| phone.set(e.value()) }
                    }
                }
                label { "Address"
                    textarea { rows: 2, maxlength: 300, value: "{address}", oninput: move |e| address.set(e.value()) }
                }
                div { class: "setup-two",
                    label { "Your name"
                        input { value: "{admin}", maxlength: 80, placeholder: "Dr Asha Patel", oninput: move |e| admin.set(e.value()) }
                    }
                    label { span { "Username " Info { text: "What you type to sign in: small letters, digits, dot, dash or underscore.".to_string() } }
                        input { value: "{username}", maxlength: 40, autocomplete: "username", oninput: move |e| username.set(e.value().to_lowercase().replace(' ', "")) }
                    }
                }
                div { class: "setup-two",
                    label { "Password"
                        input { r#type: "password", autocomplete: "new-password", value: "{pw}", oninput: move |e| pw.set(e.value()) }
                    }
                    label { "Repeat"
                        input { r#type: "password", autocomplete: "new-password", value: "{pw2}", oninput: move |e| pw2.set(e.value()),
                            onkeydown: move |e| if e.key() == Key::Enter && ready { submit() } }
                    }
                }
                {problems_list(&problems)}
                if !pw2.read().is_empty() && *pw.read() != *pw2.read() { p { class: "small pw-rules", "The two passwords are not the same" } }
                if key_needed {
                    label { span { "Set-up key " Info { text: "The key your server administrator set (MOHAN_SETUP_KEY).".to_string() } }
                        input { r#type: "password", value: "{key}", oninput: move |e| key.set(e.value()) }
                    }
                }
                p { class: "notice small", "Keep this password safe. If the owner's password is lost and there is no second owner, it cannot be recovered from the screen." }
                if let Some(e) = err() { p { class: "alert alert-error", role: "alert", "{e}" } }
                button { class: "btn btn-primary", disabled: busy() || !ready, onclick: move |_| submit(), if busy() { "Creating…" } else { "Create hospital" } }
                div { class: "login-links",
                    if has_demo {
                        button { class: "link", onclick: move |_| { dioxus::core::spawn_forever(async move { *GATE.write() = Gate::Demo; crate::app::open_sign_in(ctx, &crate::app::saved_user()).await; }); }, "Back to demo" }
                    } else {
                        button { class: "link", onclick: move |_| *GATE.write() = Gate::Login, "Sign in" }
                    }
                }
            }
        }
    }
}

// ---------------- Passwords ----------------

/// Choose a new password. `forced`: the account was given a password by someone else and must choose its own
/// before anything else (shown instead of the app); otherwise shown in a small window from the user menu.
#[component]
pub fn ChangePassword(forced: bool, onclose: EventHandler<()>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut cur = use_signal(String::new);
    let mut pw = use_signal(String::new);
    let mut pw2 = use_signal(String::new);
    let mut err = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut done = use_signal(|| false);
    let username = ctx.me.read().as_ref().map(|m| m["user"].str_("username")).unwrap_or_default();
    let problems = if pw.read().is_empty() { vec![] } else { password_problems(&pw.read(), &username) };
    let ready = !cur.read().is_empty() && !pw.read().is_empty() && problems.is_empty() && *pw.read() == *pw2.read() && *pw.read() != *cur.read();
    let mut submit = move || {
        if busy() {
            return;
        }
        busy.set(true);
        err.set(None);
        let body = json!({ "currentPassword": cur(), "newPassword": pw() });
        dioxus::core::spawn_forever(async move {
            match api::post("/v1/auth/password", body).await {
                // The forced screen goes away as soon as the account is read again: touch nothing of it after that.
                Ok(_) if forced => refresh_me(ctx).await,
                Ok(_) => {
                    cur.set(String::new());
                    pw.set(String::new());
                    pw2.set(String::new());
                    busy.set(false);
                    done.set(true);
                }
                Err(e) => {
                    busy.set(false);
                    err.set(Some(e.to_string()));
                }
            }
        });
    };
    let form = rsx! {
        if done() {
            p { class: "alert alert-info", role: "status", "Password changed. Your other computers are signed out." }
            button { class: "btn btn-primary", onclick: move |_| onclose.call(()), "Done" }
        } else {
            if forced { p { class: "muted small", "You were given a first password. Choose your own to continue." } }
            label { if forced { "First password" } else { "Current password" }
                input { r#type: "password", autofocus: true, autocomplete: "current-password", value: "{cur}", oninput: move |e| cur.set(e.value()) }
            }
            label { "New password"
                input { r#type: "password", autocomplete: "new-password", value: "{pw}", oninput: move |e| pw.set(e.value()) }
            }
            label { "Repeat"
                input { r#type: "password", autocomplete: "new-password", value: "{pw2}", oninput: move |e| pw2.set(e.value()),
                    onkeydown: move |e| if e.key() == Key::Enter && ready { submit() } }
            }
            {problems_list(&problems)}
            if !pw2.read().is_empty() && *pw.read() != *pw2.read() { p { class: "small pw-rules", "The two passwords are not the same" } }
            if !pw.read().is_empty() && *pw.read() == *cur.read() { p { class: "small pw-rules", "Choose a different password from the present one" } }
            if let Some(e) = err() { p { class: "alert alert-error", role: "alert", "{e}" } }
            div { class: "confirm-row",
                button { class: "btn btn-primary", disabled: busy() || !ready, onclick: move |_| submit(), if busy() { "Saving…" } else { "Save password" } }
                if forced {
                    button { class: "btn", onclick: move |_| { spawn(async move { api::logout().await; let mut me = ctx.me; me.set(None); }); }, "Sign out" }
                } else {
                    button { class: "btn", onclick: move |_| onclose.call(()), "Cancel" }
                }
            }
        }
    };
    if forced {
        rsx! {
            main { class: "login",
                div { class: "login-orbs", aria_hidden: "true", span {} span {} span {} }
                div { class: "card login-card",
                    div { class: "login-brand", crate::icons::LogoMark { size: 44 } div { h1 { "MOHAN" } p { class: "muted", "Choose your password" } } }
                    {form}
                }
            }
        }
    } else {
        rsx! {
            div { class: "modal-back", onclick: move |_| onclose.call(()),
                div { class: "card modal", role: "dialog", aria_label: "Change password", onclick: move |e| e.stop_propagation(),
                    h3 { "Password" }
                    {form}
                }
            }
        }
    }
}

/// The signed-in person's chip in a real hospital: change password, sign out.
#[component]
pub fn UserMenu() -> Element {
    let ctx = use_context::<Ctx>();
    let mut open = use_signal(|| false);
    let me = ctx.me.read().clone().unwrap_or_default();
    let display = me["user"].str_("displayName");
    let roles: Vec<String> = me.arr("roles").iter().filter_map(|r| r.as_str().map(String::from)).collect();
    let role_text = if roles.is_empty() { "no role".to_string() } else { roles.iter().map(|r| api::human(r).replace("hr ", "HR ")).collect::<Vec<_>>().join(", ") };
    let demo = me.flag("demo");
    let initials = crate::app::initials(&display);
    rsx! {
        div { class: "switch-user",
            button { class: "user-chip", title: "Your account", aria_haspopup: "menu", aria_expanded: open(), onclick: move |_| open.set(!open()),
                span { class: "avatar", aria_hidden: "true", {if initials.is_empty() { "•".to_string() } else { initials }} }
                span { class: "user-text", "{display}" small { "{role_text}" } }
                span { class: "chev", aria_hidden: "true", "▾" }
            }
            if open() {
                div { class: "user-menu card", role: "menu",
                    p { class: "small muted", {me["user"].str_("username")} }
                    if !demo {
                        button { role: "menuitem", class: "user-item", onclick: move |_| { open.set(false); *CHANGE_PW.write() = true; }, strong { "Password" } small { "Change your password" } }
                    }
                    button { role: "menuitem", class: "user-item", onclick: move |_| {
                        open.set(false);
                        spawn(async move {
                            api::logout().await;
                            let (mut m, mut r) = (ctx.me, ctx.route);
                            m.set(None);
                            r.set(Route::Home);
                        });
                    }, strong { "Sign out" } small { "Leave this computer signed out" } }
                }
            }
        }
    }
}

// ---------------- Backups ----------------

fn size_text(bytes: i64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

#[component]
pub fn BackupScreen() -> Element {
    let mut data = use_signal(|| None::<Value>);
    let mut tick = use_signal(|| 0u64);
    let mut folder = use_signal(String::new);
    let act = use_act();
    let _load = use_resource(move || async move {
        let _ = tick();
        match api::get("/v1/admin/backups").await {
            Ok(r) => {
                if folder.peek().is_empty() {
                    folder.set(r.str_("copyFolder"));
                }
                data.set(Some(r));
            }
            Err(e) => data.set(Some(json!({ "available": false, "why": e.to_string() }))),
        }
    });
    let Some(d) = data() else { return rsx! {} };
    if !d.flag("available") {
        return rsx! {
            div { class: "card",
                div { class: "card-head", h3 { "Backup" } }
                p { class: "notice", {d.str_("why")} }
            }
        };
    }
    let backups = d.arr("backups");
    let pending = d.ostr("restorePending");
    let last = d.ostr("lastRestore");
    let newest = backups.first().and_then(|b| b.ostr("madeAt"));
    let stale = newest.as_deref().and_then(api::parse_iso).is_none_or(|t| chrono::Utc::now().signed_duration_since(t) > chrono::Duration::hours(36));
    let copy = d.ostr("lastCopy").unwrap_or_default();
    let copy_parts: Vec<&str> = copy.splitn(3, '|').collect();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Backup " Info { text: "A backup is one file holding all of the hospital's data. One is made every day by itself; the last 14 are kept. Backups you make yourself are never removed.".to_string() } }
                ActStatus { act }
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| { spawn(async move {
                    if act.run(Some("Backup made"), api::post("/v1/admin/backups", json!({}))).await.is_some() { tick += 1; } }); }, "Back up now" }
            }
            if let Some(p) = pending.clone() {
                div { class: "alert alert-info", role: "status",
                    strong { "{p}" } " will be put back the next time MOHAN starts. Close MOHAN on this computer and open it again. Everything entered after that backup will be replaced; the present data is itself backed up first."
                    button { class: "btn btn-sm", onclick: move |_| { spawn(async move {
                        if act.run(Some("Withdrawn"), api::post("/v1/admin/backups/restore", json!({ "name": null }))).await.is_some() { tick += 1; } }); }, "Withdraw" }
                }
            }
            if let Some(l) = last {
                p { class: if l.starts_with("ok") { "notice small" } else { "alert alert-error" }, "Last restore — " {l.splitn(2, ": ").nth(1).unwrap_or(&l).to_string()} }
            }
            if stale { p { class: "suggest suggest-yellow", "No backup in the last day and a half. Make one now, and leave MOHAN open for a while each day so the daily backup can run." } }
            table { class: "table dense",
                thead { tr { th { "Made" } th { "Kind" } th { "Size" } th { "File" } th {} } }
                tbody {
                    if backups.is_empty() { tr { td { colspan: 5, class: "muted", "No backups yet." } } }
                    for b in backups.iter() {
                        {
                            let name = b.str_("name");
                            let n2 = name.clone();
                            let kind = if b.flag("automatic") { "Daily" } else if name.starts_with("before-restore") { "Before restore" } else { "By hand" };
                            rsx! {
                                tr { key: "{name}",
                                    td { {fmt_time(b.ostr("madeAt").as_deref())} }
                                    td { span { class: if b.flag("automatic") { "badge badge-muted" } else { "badge" }, "{kind}" } }
                                    td { {size_text(b.int("sizeBytes"))} }
                                    td { class: "small muted", "{name}" }
                                    td { class: "row-actions",
                                        ConfirmButton { label: "Restore".to_string(), class: Some("btn btn-sm".to_string()), disabled: pending.is_some(),
                                            question: "Put this backup back at the next start? Everything entered after it will be replaced.".to_string(),
                                            onconfirm: move |_| { let name = n2.clone(); spawn(async move {
                                                if act.run(Some("Will be restored at the next start"), api::post("/v1/admin/backups/restore", json!({ "name": name }))).await.is_some() { tick += 1; } }); } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            p { class: "small muted", "Kept in " code { {d.str_("folder")} } }
        }
        div { class: "card",
            div { class: "card-head", h3 { "Second copy " Info { text: "A folder on another drive (a USB disk, a second hard disk, a folder that syncs to the cloud). Every backup is also copied there, so a broken computer does not take the backups with it.".to_string() } } }
            div { class: "inline-form",
                input { class: "grow", placeholder: "Full path of a folder on another drive", value: "{folder}", oninput: move |e| folder.set(e.value()) }
                if !crate::platform::WEB {
                    button { class: "btn btn-sm", onclick: move |_| { spawn(async move {
                        if let Some(f) = crate::platform::pick_folder("Folder for backup copies").await { folder.set(f); } }); }, "Choose…" }
                }
                button { class: "btn btn-primary btn-sm", disabled: act.busy(), onclick: move |_| { let p = folder.read().trim().to_string(); spawn(async move {
                    if act.run(Some("Saved"), api::post("/v1/admin/backups/folder", json!({ "path": if p.is_empty() { Value::Null } else { json!(p) } }))).await.is_some() { tick += 1; } }); }, "Save" }
            }
            if d.ostr("copyFolder").is_none() {
                p { class: "suggest suggest-yellow", "No second copy yet: if this computer's disk fails, the backups are lost with it." }
            } else if copy_parts.len() == 3 {
                p { class: if copy_parts[0] == "ok" { "small muted" } else { "alert alert-error" },
                    {if copy_parts[0] == "ok" { format!("Last copy: {} · {}", fmt_time(Some(copy_parts[1])), copy_parts[2]) } else { format!("The last copy failed ({}): {}", fmt_time(Some(copy_parts[1])), copy_parts[2]) }}
                }
            } else {
                p { class: "small muted", "The next backup will be copied there." }
            }
        }
    }
}

/// For the real hospital's administrator: open or close the practice hospital with made-up patients.
#[component]
pub fn TrainingCopy(open: bool, onchange: EventHandler<bool>) -> Element {
    let act = use_act();
    rsx! {
        div { class: "card",
            div { class: "card-head",
                h3 { "Training copy " Info { text: "A practice hospital with made-up patients, for teaching new staff. While it is open, anyone at this computer can enter it without a password. It never touches your own hospital's patients.".to_string() } }
                span { class: if open { "badge badge-warn" } else { "badge badge-muted" }, if open { "Open" } else { "Closed" } }
                ActStatus { act }
                button { class: "btn btn-sm", disabled: act.busy(), onclick: move |_| { spawn(async move {
                    if act.run(None, api::post("/v1/setup/demo", json!({ "open": !open }))).await.is_some() { refresh().await; onchange.call(!open); } }); },
                    if open { "Close" } else { "Open" } }
            }
        }
    }
}
