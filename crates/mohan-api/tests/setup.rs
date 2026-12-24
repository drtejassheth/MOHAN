// Real-hospital use: first-time set-up beside the demonstration hospital, passwords, and the rule that
// password-free sign-in only ever opens the demonstration hospital.
mod common;
use common::*;
use serde_json::{Value, json};

const OWNER_PW: &str = "Neem-Tree-2026";

fn setup_body() -> Value {
    json!({ "hospitalName": "Shree Krishna Hospital", "shortCode": "SKH", "address": "1 Station Road, Anand 388001", "phone": "02692 000000",
        "adminName": "Dr Asha Patel", "username": "asha", "password": OWNER_PW })
}

async fn sign_in(env: &Env, username: &str, password: &str, facility: &str) -> Res {
    env.call(None, "POST", "/v1/auth/login", Some(json!({ "username": username, "password": password, "facilityCode": facility })), &[]).await
}

fn token(r: &Res) -> String {
    assert_eq!(r.status, 201, "{}", r.body);
    r.body["token"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hospital_is_set_up_once_beside_the_demonstration() {
    let env = Env::new_open().await;
    let st = env.call(None, "GET", "/v1/setup", None, &[]).await;
    assert_eq!(st.status, 200, "{}", st.body);
    assert_eq!(st.body["canSetUp"], true);
    assert!(st.body["hospitals"].as_array().unwrap().is_empty());
    assert_eq!(st.body["demo"]["available"], true);
    assert_eq!(st.body["demo"]["facilityCode"], "FAC-01");

    // A patient in the demonstration hospital, to prove later that the real hospital cannot see them.
    let demo = env.login("front.demo").await;
    let arrived = env.post_idem(&demo, "/v1/arrivals", json!({ "givenName": "Demoperson", "familyName": "Only", "unit": "Med2a", "complaint": "Cough" })).await;
    assert_eq!(arrived.status, 201, "{}", arrived.body);

    for (k, bad) in [("password", json!("short1")), ("password", json!("Password123")), ("shortCode", json!("sk-1")), ("username", json!("A")), ("hospitalName", json!("x"))] {
        let mut b = setup_body();
        b[k] = bad;
        assert_eq!(env.call(None, "POST", "/v1/setup", Some(b), &[]).await.status, 400, "{k}");
    }
    let made = env.call(None, "POST", "/v1/setup", Some(setup_body()), &[]).await;
    assert_eq!(made.status, 201, "{}", made.body);
    assert_eq!(made.body["facilityCode"], "SKH");
    // Only once.
    let mut again = setup_body();
    again["shortCode"] = json!("SKH2");
    let r = env.call(None, "POST", "/v1/setup", Some(again), &[]).await;
    assert_eq!((r.status, r.code()), (409, "already_set_up"), "{}", r.body);
    let st = env.call(None, "GET", "/v1/setup", None, &[]).await.body;
    assert_eq!(st["canSetUp"], false);
    assert_eq!(st["hospitals"][0]["code"], "SKH");
    assert_eq!(st["hospitals"][0]["name"], "Shree Krishna Hospital");

    // The owner signs in with the password; a wrong one is refused; password-free sign-in cannot open the real hospital.
    assert_eq!(sign_in(&env, "asha", "wrong-password-1", "SKH").await.status, 401);
    let owner = token(&sign_in(&env, "asha", OWNER_PW, "SKH").await);
    let open = env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "asha", "facilityCode": "SKH" })), &[]).await;
    assert_eq!(open.status, 401, "{}", open.body);
    assert!(env.call(None, "GET", "/v1/auth/open?facilityCode=SKH", None, &[]).await.body["users"].as_array().unwrap().is_empty());

    // Setting the hospital up closed the demonstration: its people are signed out and nobody gets in, with or without the password.
    assert_eq!(st["demo"]["available"], false);
    assert_eq!(env.get(&demo, "/v1/me").await.status, 401);
    assert_eq!(env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "dr.demo", "facilityCode": "FAC-01" })), &[]).await.status, 401);
    assert_eq!(sign_in(&env, "dr.demo", mohan_api::seed::DEV_PASSWORD, "FAC-01").await.status, 401);
    assert!(env.call(None, "GET", "/v1/auth/open?facilityCode=FAC-01", None, &[]).await.body["users"].as_array().unwrap().is_empty());
    // The owner opens it again for training.
    let opened = env.post(&owner, "/v1/setup/demo", json!({ "open": true })).await;
    assert_eq!(opened.status, 200, "{}", opened.body);
    assert_eq!(env.call(None, "GET", "/v1/setup", None, &[]).await.body["demo"]["available"], true);
    let demo = token(&env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "front.demo", "facilityCode": "FAC-01" })), &[]).await);
    let demo_admin = token(&env.call(None, "POST", "/v1/auth/open", Some(json!({ "username": "admin.demo", "facilityCode": "FAC-01" })), &[]).await);
    assert_eq!(env.post(&demo_admin, "/v1/setup/demo", json!({ "open": false })).await.status, 403, "a demonstration account cannot change this");

    let me = env.get(&owner, "/v1/me").await.body;
    assert_eq!(me["demo"], false);
    assert_eq!(me["mustChangePassword"], false);
    assert_eq!(me["roles"], json!(["owner"]));
    assert_eq!(env.get(&demo, "/v1/me").await.body["demo"], true);
    let h = env.get(&owner, "/v1/hospital").await.body;
    assert_eq!((h["name"].clone(), h["address"].clone(), h["demo"].clone(), h["canEdit"].clone()), (json!("Shree Krishna Hospital"), json!("1 Station Road, Anand 388001"), json!(false), json!(true)));
    assert_eq!(env.get(&demo, "/v1/hospital").await.body["demo"], true);

    // It starts empty, with a price list; a patient registered there gets the hospital's own number and the consultation charge.
    assert!(env.get(&owner, "/v1/patients?q=Demoperson").await.body["patients"].as_array().unwrap().is_empty());
    assert_eq!(env.get(&demo, "/v1/patients?q=Demoperson").await.body["patients"].as_array().unwrap().len(), 1);
    assert_eq!(env.count("SELECT count(*)::int FROM billable_service s JOIN facility f ON f.id = s.facility_id WHERE f.code = $1", &["SKH"]).await, 7);
    let a = env.post_idem(&owner, "/v1/arrivals", json!({ "givenName": "Ramesh", "familyName": "Shah", "unit": "Med2a", "complaint": "Fever" })).await;
    assert_eq!(a.status, 201, "{}", a.body);
    let pid = a.body["patientId"].as_str().unwrap().to_string();
    let p = env.get(&owner, &format!("/v1/patients/{pid}")).await;
    assert_eq!(p.status, 200, "{}", p.body);
    assert!(p.body["patient"]["uhid"].as_str().unwrap().starts_with("SKH-"), "{}", p.body["patient"]["uhid"]);
    assert_eq!(env.get(&demo, &format!("/v1/patients/{pid}")).await.status, 404, "the demonstration hospital cannot open the real hospital's patient");
    assert_eq!(env.count("SELECT COALESCE(sum(round(l.qty * l.unit_paise)), 0)::int FROM bill_line l JOIN bill b ON b.id = l.bill_id WHERE b.patient_id = $1::uuid", &[&pid]).await, 30000);
    // The owner can write and issue a prescription once their registration number is entered.
    assert_eq!(env.post(&owner, "/v1/rx/pad", json!({ "registrationNo": "G-12345", "qualification": "MBBS", "council": "Gujarat Medical Council" })).await.status, 200);
    let d = env.post(&owner, &format!("/v1/patients/{pid}/prescriptions/draft"), json!({ "diagnosis": "Viral fever", "meds": [{ "composition": "Paracetamol (650mg)", "form": "Tablet", "dose": "1 tab", "timing": "1-1-1", "n": 3, "unit": "days" }] })).await;
    assert_eq!(d.status, 200, "{}", d.body);
    let issued = env.post(&owner, &format!("/v1/patients/{pid}/prescriptions/draft/issue"), json!({})).await;
    assert_eq!(issued.status, 201, "{}", issued.body);
    assert_eq!(issued.body["printed"]["hospital"]["name"], "Shree Krishna Hospital");
    // Closing the demonstration signs its people out again.
    assert_eq!(env.post(&owner, "/v1/setup/demo", json!({ "open": false })).await.status, 200);
    assert_eq!(env.get(&demo, "/v1/me").await.status, 401);
    assert_eq!(env.get(&owner, "/v1/me").await.status, 200);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn passwords_are_given_changed_and_reset() {
    let env = Env::new(vec![]).await;
    assert_eq!(env.call(None, "GET", "/v1/setup", None, &[]).await.body["demo"]["available"], false, "password-free sign-in is off on this server");
    assert_eq!(env.call(None, "POST", "/v1/setup", Some(setup_body()), &[]).await.status, 201);
    let owner = token(&sign_in(&env, "asha", OWNER_PW, "SKH").await);

    // A new account with a first password must choose its own before anything else.
    let weak = env.post(&owner, "/v1/admin/users", json!({ "username": "meena", "displayName": "Meena Nurse", "roles": ["nurse"], "password": "meena123" })).await;
    assert_eq!(weak.status, 400, "{}", weak.body);
    let made = env.post(&owner, "/v1/admin/users", json!({ "username": "meena", "displayName": "Meena Nurse", "roles": ["nurse"], "password": "First-Pass-77" })).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let meena_id = made.body["id"].as_str().unwrap().to_string();
    let first = sign_in(&env, "meena", "First-Pass-77", "SKH").await;
    assert_eq!(first.body["mustChangePassword"], true);
    let meena = token(&first);
    assert_eq!(env.get(&meena, "/v1/me").await.body["mustChangePassword"], true);
    let blocked = env.get(&meena, "/v1/patients?q=ab").await;
    assert_eq!((blocked.status, blocked.code()), (403, "password_change_required"));
    assert_eq!(env.post(&meena, "/v1/auth/password", json!({ "currentPassword": "not-it-123", "newPassword": "Mango-Leaf-41" })).await.status, 403);
    assert_eq!(env.post(&meena, "/v1/auth/password", json!({ "currentPassword": "First-Pass-77", "newPassword": "weak" })).await.status, 400);
    assert_eq!(env.post(&meena, "/v1/auth/password", json!({ "currentPassword": "First-Pass-77", "newPassword": "First-Pass-77" })).await.status, 400);
    let changed = env.post(&meena, "/v1/auth/password", json!({ "currentPassword": "First-Pass-77", "newPassword": "Mango-Leaf-41" })).await;
    assert_eq!(changed.status, 200, "{}", changed.body);
    assert_eq!(env.get(&meena, "/v1/patients?q=ab").await.status, 200);
    assert_eq!(sign_in(&env, "meena", "First-Pass-77", "SKH").await.status, 401);
    assert_eq!(sign_in(&env, "meena", "Mango-Leaf-41", "SKH").await.body["mustChangePassword"], false);

    assert_eq!(env.post(&meena, &format!("/v1/admin/users/{meena_id}/password"), json!({ "newPassword": "Reset-Pass-88" })).await.status, 403, "a nurse cannot reset passwords");
    // Five wrong passwords lock the account; the administrator's reset unlocks it and signs it out everywhere.
    for _ in 0..5 {
        assert_eq!(sign_in(&env, "meena", "wrong-wrong-1", "SKH").await.status, 401);
    }
    assert_eq!(sign_in(&env, "meena", "Mango-Leaf-41", "SKH").await.status, 401, "locked");
    let reset = env.post(&owner, &format!("/v1/admin/users/{meena_id}/password"), json!({ "newPassword": "Reset-Pass-88" })).await;
    assert_eq!(reset.status, 200, "{}", reset.body);
    assert_eq!(env.get(&meena, "/v1/me").await.status, 401, "the old session is signed out");
    assert_eq!(env.count("SELECT count(*)::int FROM app_user WHERE username = 'meena' AND status = 'active' AND failed_logins = 0", &[]).await, 1, "unlocked by the reset");
    let back = sign_in(&env, "meena", "Reset-Pass-88", "SKH").await;
    assert_eq!((back.status, back.body["mustChangePassword"].clone()), (201, json!(true)));

    // Only an owner makes an owner or sets an owner's password.
    let admin = env.post(&owner, "/v1/admin/users", json!({ "username": "itadmin", "displayName": "IT Admin", "roles": ["sysadmin"], "password": "Admin-Pass-55" })).await;
    assert_eq!(admin.status, 201, "{}", admin.body);
    let it = token(&sign_in(&env, "itadmin", "Admin-Pass-55", "SKH").await);
    assert_eq!(env.post(&it, "/v1/auth/password", json!({ "currentPassword": "Admin-Pass-55", "newPassword": "Banyan-Root-63" })).await.status, 200);
    assert_eq!(env.post(&it, &format!("/v1/admin/users/{meena_id}/roles"), json!({ "role": "owner", "grant": true })).await.status, 403);
    assert_eq!(env.post(&it, "/v1/admin/users", json!({ "username": "sneaky", "displayName": "Sneaky Owner", "roles": ["owner"] })).await.status, 400);
    let owner_id = env.get(&owner, "/v1/me").await.body["user"]["id"].as_str().unwrap().to_string();
    assert_eq!(env.post(&it, &format!("/v1/admin/users/{owner_id}/password"), json!({ "newPassword": "Taken-Over-99" })).await.status, 403);
    assert_eq!(env.post(&owner, &format!("/v1/admin/users/{owner_id}/password"), json!({ "newPassword": "Other-Pass-12" })).await.status, 409, "own password is changed with the current one");
    // Demonstration accounts keep their password.
    assert_eq!(env.post(&owner, "/v1/setup/demo", json!({ "open": true })).await.status, 200);
    let demo = env.login("dr.demo").await;
    assert_eq!(env.post(&demo, "/v1/auth/password", json!({ "currentPassword": mohan_api::seed::DEV_PASSWORD, "newPassword": "Mango-Leaf-41" })).await.status, 409);
    assert!(env.count("SELECT count(*)::int FROM audit_event WHERE action IN ('setup.hospital','auth.password_change','admin.password_set')", &[]).await >= 4);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_are_made_and_put_back_at_the_next_start() {
    let dir = std::env::temp_dir().join(format!("mohan-backup-test-{}", uuid::Uuid::new_v4()));
    // First run: a hospital with one patient, then a backup, then a second patient.
    let db = mohan_api::Db::open_embedded_at(dir.clone()).await.expect("embedded postgres");
    mohan_api::migrate::migrate(&db, |_| {}).await.expect("migrate");
    mohan_api::seed::seed_all(&db).await.expect("seed");
    let mut env = Env::new(vec![]).await;
    let spare = std::mem::replace(&mut env.db, db.clone());
    spare.shutdown().await;
    env.app = mohan_api::build_app(db.clone());
    assert_eq!(env.call(None, "POST", "/v1/setup", Some(setup_body()), &[]).await.status, 201);
    let owner = token(&sign_in(&env, "asha", OWNER_PW, "SKH").await);
    let first = env.post_idem(&owner, "/v1/arrivals", json!({ "givenName": "Before", "familyName": "Backup", "unit": "Med2a", "complaint": "Fever" })).await;
    assert_eq!(first.status, 201, "{}", first.body);

    let list = env.get(&owner, "/v1/admin/backups").await;
    assert_eq!((list.status, list.body["available"].clone()), (200, json!(true)), "{}", list.body);
    assert!(list.body["backups"].as_array().unwrap().is_empty());
    let made = env.post(&owner, "/v1/admin/backups", json!({})).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let name = made.body["name"].as_str().unwrap().to_string();
    assert!(name.starts_with("manual-") && name.ends_with(".dump"), "{name}");
    let list = env.get(&owner, "/v1/admin/backups").await.body;
    assert_eq!(list["backups"][0]["name"], json!(name));
    assert!(list["backups"][0]["sizeBytes"].as_u64().unwrap() > 10_000);

    let second = env.post_idem(&owner, "/v1/arrivals", json!({ "givenName": "After", "familyName": "Backup", "unit": "Med2a", "complaint": "Cough" })).await;
    assert_eq!(second.status, 201, "{}", second.body);
    // A file that is not there, or a path, is refused; a real one is accepted and waits for the next start.
    for bad in ["nope.dump", "../../etc/passwd", "manual.txt"] {
        assert_eq!(env.post(&owner, "/v1/admin/backups/restore", json!({ "name": bad })).await.status, 400, "{bad}");
    }
    // A second folder gets a copy of every backup.
    let copies = dir.join("copies-elsewhere");
    std::fs::create_dir_all(&copies).unwrap();
    assert_eq!(env.post(&owner, "/v1/admin/backups/folder", json!({ "path": "relative/folder" })).await.status, 400);
    assert_eq!(env.post(&owner, "/v1/admin/backups/folder", json!({ "path": dir.join("backups").display().to_string() })).await.status, 400, "not its own folder");
    assert_eq!(env.post(&owner, "/v1/admin/backups/folder", json!({ "path": copies.display().to_string() })).await.status, 200);
    let again = env.post(&owner, "/v1/admin/backups", json!({})).await;
    assert_eq!(again.status, 201, "{}", again.body);
    assert!(copies.join(again.body["name"].as_str().unwrap()).is_file(), "copied to the second folder");
    let list = env.get(&owner, "/v1/admin/backups").await.body;
    assert!(list["lastCopy"].as_str().unwrap().starts_with("ok|"), "{}", list["lastCopy"]);
    assert_eq!(list["copyFolder"], json!(copies.display().to_string()));
    assert_eq!(env.post(&owner, "/v1/admin/backups/restore", json!({ "name": name })).await.status, 200);
    assert_eq!(env.get(&owner, "/v1/admin/backups").await.body["restorePending"], json!(name));
    assert_eq!(env.get(&owner, "/v1/patients?q=After").await.body["patients"].as_array().unwrap().len(), 1, "nothing changes until the next start");
    env.close().await;

    // Second run: the backup is put back — the first patient is there, the second is not, and the data from before is kept.
    let db = mohan_api::Db::open_embedded_at(dir.clone()).await.expect("embedded postgres, second start");
    mohan_api::migrate::migrate(&db, |_| {}).await.expect("migrate");
    let mut env = Env::new(vec![]).await;
    let spare = std::mem::replace(&mut env.db, db.clone());
    spare.shutdown().await;
    env.app = mohan_api::build_app(db.clone());
    let owner = token(&sign_in(&env, "asha", OWNER_PW, "SKH").await);
    assert_eq!(env.get(&owner, "/v1/patients?q=Before").await.body["patients"].as_array().unwrap().len(), 1);
    assert!(env.get(&owner, "/v1/patients?q=After").await.body["patients"].as_array().unwrap().is_empty());
    let list = env.get(&owner, "/v1/admin/backups").await.body;
    assert!(list["restorePending"].is_null());
    assert!(list["lastRestore"].as_str().unwrap().starts_with("ok:"), "{}", list["lastRestore"]);
    assert!(list["backups"].as_array().unwrap().iter().any(|b| b["name"].as_str().unwrap().starts_with("before-restore-")), "{}", list["backups"]);
    env.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_are_for_the_real_hospitals_administrator() {
    let env = Env::new(vec![]).await;
    // A throw-away server keeps no data: the list says so instead of failing.
    let admin = env.login("admin.demo").await;
    let list = env.get(&admin, "/v1/admin/backups").await;
    assert_eq!((list.status, list.body["available"].clone()), (200, json!(false)), "{}", list.body);
    assert_eq!(env.get(&env.login("dr.demo").await, "/v1/admin/backups").await.status, 403);
    assert_eq!(env.post(&admin, "/v1/admin/backups", json!({})).await.status, 409);
    // Once a real hospital exists, a demonstration account has no say over backups (they hold everyone's data).
    assert_eq!(env.call(None, "POST", "/v1/setup", Some(setup_body()), &[]).await.status, 201);
    let owner = token(&sign_in(&env, "asha", OWNER_PW, "SKH").await);
    assert_eq!(env.post(&owner, "/v1/setup/demo", json!({ "open": true })).await.status, 200);
    let admin = env.login("admin.demo").await;
    assert_eq!(env.get(&admin, "/v1/admin/backups").await.status, 403);
    assert_eq!(env.get(&owner, "/v1/admin/backups").await.status, 200);
    env.close().await;
}
