//! SYNTHETIC development seed. No real patients, staff or hospital data.
//! Dev-local accounts below exist only for development/CI; production uses OIDC (Adm3a).
use crate::crypto::hash_password;
use crate::db::{Db, P, RowExt};
use crate::error::ApiResult;
use crate::p;
use mohan_core::clinical::{CHECKLISTS, CONTENT};
use mohan_core::{PERMISSIONS, QueueAccess, queue_permission, rings, subdivisions};
use std::collections::HashMap;

/// Shared password for all synthetic dev accounts. Never use outside a local/dev environment.
pub const DEV_PASSWORD: &str = "mohan-dev-only-2026";

fn q(codes: &[&str]) -> Vec<String> {
    codes.iter().flat_map(|c| [queue_permission(c, QueueAccess::View), queue_permission(c, QueueAccess::Work)]).collect()
}

fn s(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|x| x.to_string()).collect()
}

const ED_CORE: &[&str] = &[
    "Adm1a:patient.read", "Med1a:board.view", "Med1a:episode.register", "Med1a:triage.record", "Med1a:episode.update",
    "Med1b:trauma.record", "Med1c:burn.assess", "Med1c:fluid.record", "Med1d:code.run", "Edu3d:content.read",
];

pub struct RoleDef {
    pub code: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub permissions: Vec<String>,
}

pub fn roles() -> Vec<RoleDef> {
    let cat = |a: Vec<String>, b: Vec<String>| a.into_iter().chain(b).collect::<Vec<_>>();
    vec![
        RoleDef { code: "front_office", name: "Registration / front office", description: "Registration, appointments, ADT logistics",
            permissions: cat(s(&["Adm3c:task.create", "Med1a:board.view", "Med1a:episode.register", "Adm1a:patient.read", "Adm1a:patient.edit", "Adm1a:appointment.manage",
                "Adm1a:message.send"]), q(&["Adm1a"])) },
        RoleDef { code: "doctor", name: "Doctor", description: "Assigned clinical care incl. emergency department",
            permissions: cat(
                cat(s(&["Med2a:chart.read", "Med2a:radha.import", "Med2a:radha.read", "Med2a:radha.edit", "Adm3a:breakglass.request", "Adm3c:task.create", "Adm1a:appointment.manage",
                        "Med2a:chart.write", "Med2a:order.place", "Med2a:rx.write", "Med3b:theatre.schedule", "Adm3b:fhir.export"]), s(ED_CORE)),
                cat(s(&["Med1a:disposition.record", "Med1b:mtp.activate", "Med1c:fluid.authorize"]),
                    q(&["Med1a", "Med1b", "Med1c", "Med1d", "Med2a", "Med2d", "Med3a", "Med3b", "Med3c", "Med3d"])),
            ) },
        RoleDef { code: "nurse", name: "Nurse", description: "Triage, observations, fluids, code documentation (no standing chart-wide read)",
            permissions: cat(cat(s(&["Adm3a:breakglass.request", "Adm3c:task.create", "Med2a:chart.write"]), s(ED_CORE)), q(&["Med1a", "Med1b", "Med1c", "Med1d", "Med2a", "Med2d", "Med3a", "Med3b", "Med3c", "Med3d"])) },
        RoleDef { code: "clinical_governance", name: "Clinical governance lead", description: "Reviews and approves clinical protocol versions",
            permissions: cat(s(&["Edu3d:content.read", "Edu3d:content.approve", "Adm3c:task.create", "Edu3d:form.design", "Adm3d:report.view"]), q(&["Edu3d"])) },
        RoleDef { code: "blood_bank", name: "Blood bank officer", description: "Blood component requests and issue (Med4c)",
            permissions: cat(s(&["Adm3c:task.create"]), q(&["Med4c"])) },
        RoleDef { code: "mrd", name: "Medical records / MLC officer", description: "Medico-legal case work (Adm1b)",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read", "Adm1a:patient.edit", "Med2a:chart.write", "Adm3b:fhir.export"]), q(&["Adm1b"])) },
        // DEVELOPMENT ONLY: every permission, for walking through the whole app. Breaks separation of duties by design,
        // so it is only seeded into development databases (embedded server or MOHAN_SEED=1). Never grant in production.
        RoleDef { code: "dev_master", name: "DEV master (all permissions)", description: "Development walk-through account — not for production",
            permissions: cat(
                PERMISSIONS.iter().map(|(c, _)| c.to_string()).collect(),
                subdivisions().flat_map(|sd| q(&[sd.sub.code.as_str()])).collect(),
            ) },
        // The person who runs a small hospital and does a bit of everything. Given to the first account at set-up;
        // only an owner can give it to someone else.
        RoleDef { code: "owner", name: "Owner / administrator", description: "Everything in the hospital: clinical, front desk, money, stores, staff and set-up",
            permissions: cat(
                PERMISSIONS.iter().map(|(c, _)| c.to_string()).collect(),
                subdivisions().flat_map(|sd| q(&[sd.sub.code.as_str()])).collect(),
            ) },
        RoleDef { code: "storekeeper", name: "Stores / inventory", description: "Item masters and stock",
            permissions: cat(s(&["Adm4a:item.read", "Adm4a:item.create", "Adm3c:task.create", "Adm4c:stock.manage"]), q(&["Adm4a", "Adm4b", "Adm4c", "Adm4d"])) },
        RoleDef { code: "housekeeping_supervisor", name: "Housekeeping supervisor", description: "Cleaning and bed turnaround",
            permissions: cat(s(&["Adm3c:task.create"]), q(&["Mnt3a", "Mnt3b", "Mnt3c", "Mnt3d"])) },
        RoleDef { code: "maintenance", name: "Maintenance / biomedical", description: "Equipment, servicing, sterile supply, gases, water, generator, ambulances, power and earthing (all Maintenance sections)",
            permissions: cat(s(&["Adm3c:task.create"]), q(&["Mnt1a", "Mnt1b", "Mnt1c", "Mnt1d", "Mnt2a", "Mnt2b", "Mnt2c", "Mnt2d", "Mnt3a", "Mnt3b", "Mnt3c", "Mnt3d", "Mnt4a", "Mnt4b", "Mnt4c", "Mnt4d"])) },
        RoleDef { code: "quality_officer", name: "Quality and safety", description: "Incidents, fire safety, infection control, staff health and the hospital's licences",
            permissions: cat(s(&["Adm3c:task.create", "Adm3d:report.view"]), cat(q(&["Adm1d", "Med2b", "Med2c"]), vec![queue_permission("Adm3a", QueueAccess::View)])) },
        RoleDef { code: "educator", name: "Training and education", description: "Staff training, practice drills, research oversight and patient education (all Education sections)",
            permissions: cat(s(&["Adm3c:task.create", "Edu3d:content.read"]),
                q(&["Edu1a", "Edu1b", "Edu1c", "Edu1d", "Edu2a", "Edu2b", "Edu2c", "Edu2d", "Edu3a", "Edu3b", "Edu3c", "Edu4a", "Edu4b", "Edu4c", "Edu4d"])) },
        RoleDef { code: "insurance_desk", name: "Insurance desk", description: "Insurance and scheme claims from pre-authorisation to settlement",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read"]), q(&["Adm2c"])) },
        RoleDef { code: "dietitian", name: "Dietitian / kitchen", description: "Diet orders, nutrition screening and kitchen checks",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read"]), q(&["Med4d", "Mnt3d"])) },
        RoleDef { code: "auditor", name: "Auditor", description: "Audit review and break-glass review; no clinical content",
            permissions: cat(s(&["Adm3d:audit.read", "Adm3a:breakglass.review", "Adm3d:report.view"]), vec![queue_permission("Adm3d", QueueAccess::View)]) },
        RoleDef { code: "sysadmin", name: "System administrator", description: "Technical administration; no automatic clinical access",
            permissions: cat(s(&["Adm3c:task.read_all", "Adm3c:task.create", "Adm3c:outbox.read", "Med3a:bed.configure", "Adm3a:user.manage", "Adm3a:hospital.manage", "Adm1c:staff.manage",
                "Adm3d:report.view", "Adm3b:fhir.export"]), q(&["Adm3a", "Adm3b", "Adm3c", "Adm1c"])) },
        RoleDef { code: "lab_tech", name: "Laboratory technician", description: "Sample collection and result entry (Med4a)",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read", "Med4a:lab.work"]), q(&["Med4a"])) },
        RoleDef { code: "radiographer", name: "Radiographer / radiologist", description: "Imaging and reports (Med4b)",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read", "Med4b:imaging.work"]), q(&["Med4b"])) },
        RoleDef { code: "pharmacist", name: "Pharmacist", description: "Dispensing and pharmacy stock (Adm4c, Adm4d)",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read", "Adm4a:item.read", "Adm4c:stock.manage", "Adm4d:dispense"]), q(&["Adm4c", "Adm4d"])) },
        RoleDef { code: "hr_officer", name: "HR officer", description: "Staff records, leave, attendance, hiring, appraisal and training (Adm1c)",
            permissions: cat(s(&["Adm3c:task.create", "Adm1c:staff.manage", "Adm1c:hr.manage"]), q(&["Adm1c"])) },
        RoleDef { code: "accountant", name: "Accounts / payroll", description: "Salaries, payroll runs, claims and final settlements (Adm2d)",
            permissions: cat(s(&["Adm3c:task.create", "Adm2d:payroll.manage"]), q(&["Adm2d"])) },
        RoleDef { code: "cashier", name: "Billing / cashier", description: "Bills, prices and payments (Adm2a, Adm2b)",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read", "Adm2a:bill.manage", "Adm2b:payment.take"]), q(&["Adm2a", "Adm2b"])) },
    ]
}

/// (username, display name, [(role, facility)])
pub const DEV_USERS: &[(&str, &str, &[(&str, &str)])] = &[
    ("admin.demo", "Demo System Admin", &[("sysadmin", "FAC-01")]),
    ("auditor.demo", "Demo Auditor", &[("auditor", "FAC-01")]),
    ("dr.demo", "Dr Demo Physician", &[("doctor", "FAC-01")]),
    ("nurse.demo", "Demo Staff Nurse", &[("nurse", "FAC-01")]),
    ("store.demo", "Demo Storekeeper", &[("storekeeper", "FAC-01")]),
    ("hk.demo", "Demo Housekeeping Supervisor", &[("housekeeping_supervisor", "FAC-01")]),
    ("front.demo", "Demo Front Office", &[("front_office", "FAC-01")]),
    ("store.sat", "Satellite Storekeeper", &[("storekeeper", "FAC-02")]),
    ("dr2.demo", "Dr Second Physician", &[("doctor", "FAC-01")]),
    ("cmo.demo", "Demo Clinical Governance Lead", &[("clinical_governance", "FAC-01")]),
    ("bb.demo", "Demo Blood Bank Officer", &[("blood_bank", "FAC-01")]),
    ("mrd.demo", "Demo MLC Officer", &[("mrd", "FAC-01")]),
    ("lab.demo", "Demo Lab Technician", &[("lab_tech", "FAC-01")]),
    ("rad.demo", "Demo Radiographer", &[("radiographer", "FAC-01")]),
    ("pharm.demo", "Demo Pharmacist", &[("pharmacist", "FAC-01")]),
    ("bill.demo", "Demo Cashier", &[("cashier", "FAC-01")]),
    ("hr.demo", "Demo HR Officer", &[("hr_officer", "FAC-01")]),
    ("accounts.demo", "Demo Accountant", &[("accountant", "FAC-01")]),
    ("maint.demo", "Demo Maintenance Engineer", &[("maintenance", "FAC-01")]),
    ("quality.demo", "Demo Quality Officer", &[("quality_officer", "FAC-01")]),
    ("edu.demo", "Demo Training Coordinator", &[("educator", "FAC-01")]),
    ("claims.demo", "Demo Insurance Desk", &[("insurance_desk", "FAC-01")]),
    ("diet.demo", "Demo Dietitian", &[("dietitian", "FAC-01")]),
    ("master.demo", "DEV Master (all access)", &[("dev_master", "FAC-01"), ("dev_master", "FAC-02")]),
];

async fn dev_hash() -> String {
    crate::blocking(|| hash_password(DEV_PASSWORD)).await
}

/// Register every clinical content version from the shared registry (approval state is never overwritten).
pub async fn seed_clinical_content(db: &Db) -> ApiResult<()> {
    let mut c = db.conn().await?;
    let t = c.begin().await?;
    for x in CONTENT {
        t.exec(
            "INSERT INTO clinical_content_version (code, version, title, owner_code, kind, status) VALUES ($1,$2,$3,$4,$5,$6)
             ON CONFLICT (code, version) DO UPDATE SET title = EXCLUDED.title",
            &p![x.code, x.version, x.title, x.owner_code, x.kind, if x.version == "0.0.0" { "not_configured" } else { "in_review" }],
        )
        .await?;
    }
    for x in CHECKLISTS {
        t.exec(
            "INSERT INTO clinical_content_version (code, version, title, owner_code, kind, status) VALUES ($1,$2,$3,$4,'checklist','in_review')
             ON CONFLICT (code, version) DO NOTHING",
            &p![x.code, x.version, x.title, x.owner_code],
        )
        .await?;
    }
    t.commit().await
}

/// Additive: creates any missing dev users and role grants (safe on an existing dev database).
pub async fn ensure_dev_users(db: &Db) -> ApiResult<()> {
    let Some(org) = db.opt("SELECT id FROM organization WHERE code = 'MOHAN-DEMO'", &[]).await? else { return Ok(()) };
    let org = org.s("id");
    let fac: HashMap<String, String> =
        db.rows("SELECT id, code FROM facility WHERE org_id = $1", &p![&org]).await?.into_iter().map(|f| (f.s("code"), f.s("id"))).collect();
    let mut pw: Option<String> = None;
    for (username, display, grants) in DEV_USERS {
        let id = match db.opt("SELECT id FROM app_user WHERE org_id = $1 AND lower(username) = lower($2)", &p![&org, *username]).await? {
            Some(r) => r.s("id"),
            None => {
                if pw.is_none() {
                    pw = Some(dev_hash().await);
                }
                db.one(
                    "INSERT INTO app_user (org_id, username, display_name, password_hash) VALUES ($1,$2,$3,$4) RETURNING id",
                    &p![&org, *username, *display, pw.clone()],
                )
                .await?
                .s("id")
            }
        };
        for (role, f) in grants.iter() {
            db.exec("INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING", &p![&id, *role, fac.get(*f).cloned()])
                .await?;
        }
    }
    Ok(())
}

/// Demo staff records so the HR screens have something to show: every demo login gets a staff number, a joining
/// date, an example salary on the "Standard" structure and this year's leave. Runs once (when there are no staff
/// records at all); a hospital's real records are entered by its HR office.
pub async fn seed_hr_demo(db: &Db) -> ApiResult<()> {
    let Some(org) = db.opt("SELECT id FROM organization WHERE code = 'MOHAN-DEMO'", &[]).await? else { return Ok(()) };
    if db.opt("SELECT 1 AS x FROM hr_employee LIMIT 1", &[]).await?.is_some() {
        return Ok(());
    }
    let org = org.s("id");
    let Some(structure) = db.opt("SELECT id FROM hr_pay_structure WHERE name = 'Standard'", &[]).await? else { return Ok(()) };
    let structure = structure.s("id");
    let year = chrono::Datelike::year(&(chrono::Utc::now() + chrono::Duration::minutes(330)).date_naive());
    let mut c = db.conn().await?;
    let t = c.begin().await?;
    let home = t.one("SELECT id FROM facility WHERE org_id = $1 ORDER BY code LIMIT 1", &p![&org]).await?.s("id");
    let start = chrono::NaiveDate::from_ymd_opt(2023, 4, 1).unwrap_or_default();
    let mut n = 0i64;
    for (username, display, grants) in DEV_USERS {
        let Some(u) = t.opt("SELECT id FROM app_user WHERE org_id = $1 AND lower(username) = lower($2)", &p![&org, *username]).await? else { continue };
        let Some((role, fac)) = grants.first() else { continue };
        let Some(f) = t.opt("SELECT id FROM facility WHERE org_id = $1 AND code = $2", &p![&org, *fac]).await? else { continue };
        let (uid, fid) = (u.s("id"), f.s("id"));
        n += 1;
        let joined = (start + chrono::Duration::days(n * 53)).to_string();
        // EXAMPLE monthly basic pay, in paise.
        let basic: i64 = match *role {
            "doctor" | "clinical_governance" => 8_000_000,
            "dev_master" | "sysadmin" => 6_000_000,
            "nurse" | "pharmacist" | "lab_tech" | "radiographer" | "blood_bank" | "hr_officer" | "accountant" => 3_200_000,
            _ => 1_800_000,
        };
        let designation = display.trim_start_matches("Demo ").trim_start_matches("DEV ").to_string();
        t.exec(
            "INSERT INTO hr_employee (user_id, facility_id, employee_no, joined_on, confirmed_on, designation) VALUES ($1,$2,$3,$4::date,$4::date + 180,$5)",
            &p![&uid, &fid, mohan_core::hr::employee_no(n), &joined, designation],
        )
        .await?;
        t.exec("INSERT INTO hr_staff_event (user_id, kind, effective_on, summary, created_by) VALUES ($1,'joined',$2::date,'Joined (demo record)',$1)", &p![&uid, &joined]).await?;
        t.exec("INSERT INTO hr_pay_assignment (user_id, structure_id, basic, from_day, created_by) VALUES ($1,$2,$3,$4::date,$1)", &p![&uid, &structure, basic, &joined]).await?;
        t.exec(
            "INSERT INTO hr_leave_allocation (user_id, leave_type, year, days, created_by)
             SELECT $1, code, $2::int, days_per_year, $1 FROM hr_leave_type WHERE active AND days_per_year > 0",
            &p![&uid, year],
        )
        .await?;
    }
    t.exec(
        "INSERT INTO id_sequence (facility_id, name, next_value) VALUES ($1, 'employee', $2) ON CONFLICT (facility_id, name) DO UPDATE SET next_value = GREATEST(id_sequence.next_value, $2)",
        &p![&home, n + 1],
    )
    .await?;
    // The demo nurse reports to the demo doctor, so a supervisor's approval can be tried.
    t.exec(
        "INSERT INTO staff_profile (user_id, cadre, supervisor_id)
         SELECT n.id, 'nurse', d.id FROM app_user n, app_user d WHERE n.org_id = $1 AND d.org_id = $1 AND n.username = 'nurse.demo' AND d.username = 'dr.demo'
         ON CONFLICT (user_id) DO NOTHING",
        &p![&org],
    )
    .await?;
    t.commit().await
}

/// Load the ring catalog into the constrained tables, then verify completeness.
pub async fn seed_catalog(db: &Db) -> ApiResult<()> {
    let mut c = db.conn().await?;
    let t = c.begin().await?;
    for (ri, r) in rings().iter().enumerate() {
        t.exec("INSERT INTO ring (code, ordinal, name) VALUES ($1,$2,$3) ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name", &p![&r.code, ri + 1, &r.name])
            .await?;
        for (di, d) in r.divisions.iter().enumerate() {
            t.exec(
                "INSERT INTO ring_division (code, ring_code, ordinal, name) VALUES ($1,$2,$3,$4) ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name",
                &p![&d.code, &r.code, di + 1, &d.name],
            )
            .await?;
            for sd in &d.subdivisions {
                t.exec(
                    "INSERT INTO ring_subdivision (code, division_code, letter, name, phase) VALUES ($1,$2,$3,$4,$5)
                     ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name, phase = EXCLUDED.phase",
                    &p![&sd.code, &d.code, &sd.code[sd.code.len() - 1..], &sd.name, sd.phase],
                )
                .await?;
            }
        }
    }
    t.exec("SELECT mohan_validate_catalog()", &[]).await?;
    t.commit().await
}

pub async fn seed_permissions(db: &Db) -> ApiResult<()> {
    let mut c = db.conn().await?;
    let t = c.begin().await?;
    for (code, description) in PERMISSIONS {
        t.exec(
            "INSERT INTO permission (code, owner_code, description) VALUES ($1,$2,$3) ON CONFLICT (code) DO UPDATE SET description = EXCLUDED.description",
            &p![*code, code.split(':').next().unwrap_or(""), *description],
        )
        .await?;
    }
    for sd in subdivisions() {
        for (k, label) in [(QueueAccess::View, "View"), (QueueAccess::Work, "Work")] {
            t.exec(
                "INSERT INTO permission (code, owner_code, description) VALUES ($1,$2,$3) ON CONFLICT (code) DO NOTHING",
                &p![queue_permission(&sd.sub.code, k), &sd.sub.code, format!("{label} the {} task queue ({})", sd.sub.code, sd.sub.name)],
            )
            .await?;
        }
    }
    for r in roles() {
        t.exec(
            "INSERT INTO role (code, name, description) VALUES ($1,$2,$3) ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name, description = EXCLUDED.description",
            &p![r.code, r.name, r.description],
        )
        .await?;
        t.exec("DELETE FROM role_permission WHERE role_code = $1", &p![r.code]).await?;
        for perm in &r.permissions {
            t.exec("INSERT INTO role_permission (role_code, permission_code) VALUES ($1,$2) ON CONFLICT DO NOTHING", &p![r.code, perm]).await?;
        }
    }
    t.commit().await
}

pub async fn seed_demo_data(db: &Db) -> ApiResult<bool> {
    if db.opt("SELECT 1 AS x FROM organization WHERE code = 'MOHAN-DEMO'", &[]).await?.is_some() {
        return Ok(false);
    }
    let pw = dev_hash().await;
    let mut c = db.conn().await?;
    let t = c.begin().await?;
    let org = t
        .one("INSERT INTO organization (code, name, is_demo) VALUES ('MOHAN-DEMO', 'Demo Multispecialty Hospital (SYNTHETIC)', true) RETURNING id", &[])
        .await?
        .s("id");
    let mut fac: HashMap<&str, String> = HashMap::new();
    for (code, name) in [("FAC-01", "Demo Hospital — Main Campus"), ("FAC-02", "Demo Hospital — Satellite Clinic")] {
        let id = t.one("INSERT INTO facility (org_id, code, name) VALUES ($1,$2,$3) RETURNING id", &p![&org, code, name]).await?.s("id");
        fac.insert(code, id);
    }
    // Minimal location tree for FAC-01: building > department > ward > room > beds.
    let f1 = fac["FAC-01"].clone();
    let loc = |kind: &'static str, code: String, name: String, parent: Option<String>| {
        let f1 = f1.clone();
        let t = &t;
        async move {
            Ok::<String, crate::error::ApiError>(
                t.one(
                    "INSERT INTO location (facility_id, parent_id, kind, code, name) VALUES ($1,$2,$3,$4,$5) RETURNING id",
                    &p![f1, parent, kind, code, name],
                )
                .await?
                .s("id"),
            )
        }
    };
    let b = loc("building", "BLD-A".into(), "Block A".into(), None).await?;
    let dep = loc("department", "GEN-MED".into(), "General Medicine".into(), Some(b)).await?;
    let ward = loc("ward", "W-3A".into(), "Ward 3A".into(), Some(dep)).await?;
    for r in 1..=2 {
        let room = loc("room", format!("W-3A-R{r}"), format!("Ward 3A Room {r}"), Some(ward.clone())).await?;
        for bed in ["A", "B"] {
            loc("bed", format!("W-3A-R{r}-{bed}"), format!("Bed {r}{bed}"), Some(room.clone())).await?;
        }
    }
    let mut users: HashMap<&str, String> = HashMap::new();
    for (username, display, grants) in DEV_USERS {
        let id = t
            .one("INSERT INTO app_user (org_id, username, display_name, password_hash) VALUES ($1,$2,$3,$4) RETURNING id", &p![&org, *username, *display, &pw])
            .await?
            .s("id");
        for (role, f) in grants.iter() {
            t.exec("INSERT INTO user_role (user_id, role_code, facility_id) VALUES ($1,$2,$3)", &p![&id, *role, &fac[*f]]).await?;
        }
        users.insert(username, id);
    }
    for (f, code, name, ty, unit) in [
        ("FAC-01", "DRS-KIT-STD", "Standard dressing kit", "consumable", "kit"),
        ("FAC-01", "GLV-STR-75", "Sterile surgical gloves size 7.5", "consumable", "pair"),
        ("FAC-01", "CSSD-IND-CL5", "Class 5 chemical indicator strip", "cssd_consumable", "strip"),
        ("FAC-02", "DRS-KIT-STD", "Standard dressing kit", "consumable", "kit"),
    ] {
        t.exec(
            "INSERT INTO item (facility_id, code, name, item_type, base_unit, created_by) VALUES ($1,$2,$3,$4,$5,$6)",
            &[P::from(&fac[f]), code.into(), name.into(), ty.into(), unit.into(), P::from(&users["store.demo"])],
        )
        .await?;
    }
    t.commit().await?;
    Ok(true)
}

/// What every hospital needs before its first account: the catalogue of sections, permissions and roles,
/// the clinical reference content and the list of tests and scans that can be ordered. No patients, no staff.
pub async fn seed_reference(db: &Db) -> ApiResult<()> {
    seed_catalog(db).await?;
    seed_permissions(db).await?;
    seed_clinical_content(db).await?;
    seed_orderables(db).await?;
    Ok(())
}

/// A starting price list (code, name, category, price in paise, section that charges it on arrival).
/// The hospital changes the prices in Billing → Prices.
pub const STARTER_SERVICES: &[(&str, &str, &str, i32, Option<&str>)] = &[
    ("ED-REG", "Emergency registration", "Registration", 10000, Some("Med1a")),
    ("OPD-CONSULT", "OPD consultation", "Consultation", 30000, Some("Med2a")),
    ("TELE-CONSULT", "Teleconsultation", "Consultation", 20000, Some("Med2d")),
    ("WARD-DAY", "Ward bed (per day)", "Bed", 100000, None),
    ("THEATRE", "Theatre charges", "Procedure", 500000, None),
    ("DRESSING", "Dressing", "Procedure", 15000, None),
    ("INJECTION", "Injection charge", "Procedure", 5000, None),
];

pub async fn seed_all(db: &Db) -> ApiResult<()> {
    seed_catalog(db).await?;
    seed_permissions(db).await?;
    seed_clinical_content(db).await?;
    seed_demo_data(db).await?;
    ensure_dev_users(db).await?;
    seed_hr_demo(db).await?;
    seed_demo_beds(db).await?;
    seed_orderables(db).await?;
    seed_pharmacy_and_prices(db).await?;
    seed_prescription_demo(db).await?;
    backfill_phonetics(db).await?;
    Ok(())
}

/// Demo letterhead and demo doctors' registration details, so a prescription can be written and printed straight
/// away. Clearly synthetic; never overwrites what was entered in the app.
pub async fn seed_prescription_demo(db: &Db) -> ApiResult<()> {
    db.exec(
        "UPDATE facility SET address = 'Plot 1, Sample Road, Demo Nagar 380001 (SYNTHETIC)', phone = '00000 00000', timings = 'OPD 9 am to 1 pm, 5 pm to 8 pm',
                registration_no = 'DEMO-CE-0001', tagline = 'Demonstration data only'
          WHERE code = 'FAC-01' AND address IS NULL AND updated_at IS NULL AND org_id IN (SELECT id FROM organization WHERE code = 'MOHAN-DEMO')",
        &[],
    )
    .await?;
    for (username, qualification, specialty, reg) in [
        ("dr.demo", "MBBS, MD (Medicine)", "General medicine", "DEMO-00001"),
        ("dr2.demo", "MBBS, MS (Surgery)", "General surgery", "DEMO-00002"),
        ("master.demo", "MBBS", "General practice", "DEMO-00000"),
    ] {
        db.exec(
            "INSERT INTO staff_profile (user_id, cadre, qualification, specialty, council, registration_no)
             SELECT u.id, 'doctor', $2, $3, 'Demo Medical Council (SYNTHETIC)', $4 FROM app_user u JOIN organization o ON o.id = u.org_id AND o.code = 'MOHAN-DEMO'
              WHERE u.username = $1
             ON CONFLICT (user_id) DO UPDATE SET qualification = COALESCE(staff_profile.qualification, EXCLUDED.qualification),
               specialty = COALESCE(staff_profile.specialty, EXCLUDED.specialty), council = COALESCE(staff_profile.council, EXCLUDED.council),
               registration_no = EXCLUDED.registration_no
             WHERE staff_profile.registration_no IS NULL",
            &p![username, qualification, specialty, reg],
        )
        .await?;
    }
    Ok(())
}

/// Synthetic beds so the ward screens have something to show: Wards (Med3a) 8 general beds in two rows,
/// Maternity (Med3c) 4 beds. Additive and safe on an existing development database.
pub async fn seed_demo_beds(db: &Db) -> ApiResult<()> {
    let Some(f) = db.opt("SELECT id FROM facility WHERE code = 'FAC-01'", &[]).await? else { return Ok(()) };
    let fid = f.s("id");
    let mut beds: Vec<(String, &str, &str, i32, i32)> = (1..=8).map(|i| (format!("W-{i:02}"), "Med3a", "general", if i <= 4 { 1 } else { 2 }, (i - 1) % 4 + 1)).collect();
    beds.extend((1..=4).map(|i| (format!("M-{i:02}"), "Med3c", "general", 1, i)));
    for (label, unit, ty, row, col) in beds {
        db.exec(
            "INSERT INTO bed (facility_id, unit_code, label, bed_type, row_no, col_no) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (facility_id, label) DO NOTHING",
            &p![&fid, unit, &label, ty, row, col],
        )
        .await?;
    }
    Ok(())
}

/// Lab tests (with result components and reference ranges) and imaging studies that can be ordered.
/// SYNTHETIC reference ranges for development — a laboratory must set its own before clinical use.
pub async fn seed_orderables(db: &Db) -> ApiResult<()> {
    use serde_json::json;
    let n = |code: &str, name: &str, unit: &str, low: f64, high: f64, cl: Option<f64>, ch: Option<f64>| {
        json!({ "code": code, "name": name, "unit": unit, "low": low, "high": high, "critLow": cl, "critHigh": ch, "type": "number" })
    };
    let t = |code: &str, name: &str, normal: Option<&str>| json!({ "code": code, "name": name, "type": "text", "normal": normal });
    let lab: Vec<(&str, &str, &str, &str, serde_json::Value, i64, i64)> = vec![
        ("CBC", "Complete blood count", "Haematology", "EDTA blood", json!([
            n("HB", "Haemoglobin", "g/dL", 12.0, 16.0, Some(7.0), Some(20.0)),
            n("WBC", "White cells", "×10³/µL", 4.0, 11.0, Some(2.0), Some(30.0)),
            n("PLT", "Platelets", "×10³/µL", 150.0, 400.0, Some(50.0), Some(1000.0))]), 30000, 60),
        ("RBS", "Blood sugar (random)", "Biochemistry", "Fluoride blood", json!([n("GLU", "Glucose", "mg/dL", 70.0, 140.0, Some(50.0), Some(400.0))]), 10000, 30),
        ("HBA1C", "HbA1c", "Biochemistry", "EDTA blood", json!([n("A1C", "HbA1c", "%", 4.0, 5.6, None, Some(14.0))]), 50000, 240),
        ("RFT", "Kidney function", "Biochemistry", "Serum", json!([
            n("UREA", "Urea", "mg/dL", 15.0, 40.0, None, Some(200.0)),
            n("CREAT", "Creatinine", "mg/dL", 0.6, 1.2, None, Some(5.0))]), 40000, 120),
        ("ELEC", "Electrolytes", "Biochemistry", "Serum", json!([
            n("NA", "Sodium", "mmol/L", 135.0, 145.0, Some(120.0), Some(160.0)),
            n("K", "Potassium", "mmol/L", 3.5, 5.1, Some(2.5), Some(6.5))]), 45000, 120),
        ("LFT", "Liver function", "Biochemistry", "Serum", json!([
            n("TBIL", "Bilirubin (total)", "mg/dL", 0.2, 1.2, None, Some(15.0)),
            n("ALT", "ALT", "U/L", 7.0, 56.0, None, Some(1000.0)),
            n("ALP", "Alkaline phosphatase", "U/L", 44.0, 147.0, None, None)]), 50000, 120),
        ("TROPI", "Troponin I", "Biochemistry", "Serum", json!([n("TNI", "Troponin I", "ng/mL", 0.0, 0.04, None, Some(0.4))]), 90000, 60),
        ("MALARIA", "Malaria antigen", "Microbiology", "EDTA blood", json!([t("MAL", "Malaria antigen", Some("Negative"))]), 25000, 60),
        ("DENGUE", "Dengue NS1", "Microbiology", "Serum", json!([t("NS1", "Dengue NS1 antigen", Some("Negative"))]), 60000, 120),
        ("BGRP", "Blood group", "Blood bank", "EDTA blood", json!([t("ABO", "ABO and Rh group", None)]), 15000, 60),
    ];
    for (code, name, cat, spec, comps, price, tat) in lab {
        db.exec(
            "INSERT INTO order_concept (code, kind, name, category, specimen, components, price_paise, turnaround_min) VALUES ($1,'lab',$2,$3,$4,$5,$6,$7)
             ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name, category = EXCLUDED.category, specimen = EXCLUDED.specimen, components = EXCLUDED.components",
            &p![code, name, cat, spec, P::json(&comps), price, tat],
        )
        .await?;
    }
    for (code, name, cat, price) in [
        ("XR-CHEST", "X-ray chest PA", "X-ray", 40000), ("XR-LIMB", "X-ray limb (2 views)", "X-ray", 40000), ("USG-ABD", "Ultrasound abdomen", "Ultrasound", 120000),
        ("USG-OBS", "Ultrasound obstetric", "Ultrasound", 120000), ("CT-HEAD", "CT head (plain)", "CT", 300000), ("ECG-12", "ECG 12-lead", "Cardiology", 20000),
    ] {
        db.exec(
            "INSERT INTO order_concept (code, kind, name, category, price_paise) VALUES ($1,'imaging',$2,$3,$4) ON CONFLICT (code) DO UPDATE SET name = EXCLUDED.name, category = EXCLUDED.category",
            &p![code, name, cat, price],
        )
        .await?;
    }
    Ok(())
}

/// Services with prices, and medicines with stock (two batches each, one expiring soon). Additive only:
/// prices and stock changed in the app are never overwritten.
pub async fn seed_pharmacy_and_prices(db: &Db) -> ApiResult<()> {
    let Some(f) = db.opt("SELECT id FROM facility WHERE code = 'FAC-01'", &[]).await? else { return Ok(()) };
    let Some(store) = db.opt("SELECT id FROM app_user WHERE username = 'store.demo'", &[]).await? else { return Ok(()) };
    let (fid, uid) = (f.s("id"), store.s("id"));
    for (code, name, cat, price, auto) in STARTER_SERVICES.iter().copied() {
        db.exec(
            "INSERT INTO billable_service (facility_id, code, name, category, price_paise, auto_unit_code) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (facility_id, code) DO NOTHING",
            &p![&fid, code, name, cat, price, auto],
        )
        .await?;
    }
    let today = chrono::Utc::now().date_naive();
    for (code, name, strength, form, unit, price, reorder, qty) in [
        ("PCM-500", "Paracetamol", "500 mg", "tablet", "tab", 200, 200.0, 1000.0),
        ("AMOX-500", "Amoxicillin", "500 mg", "capsule", "cap", 600, 100.0, 500.0),
        ("IBU-400", "Ibuprofen", "400 mg", "tablet", "tab", 300, 100.0, 400.0),
        ("MET-500", "Metformin", "500 mg", "tablet", "tab", 300, 200.0, 600.0),
        ("CEFTRI-1G", "Ceftriaxone", "1 g", "injection", "vial", 6000, 20.0, 60.0),
        ("ONDAN-4", "Ondansetron", "4 mg", "injection", "amp", 1500, 20.0, 15.0),
        ("NS-500", "Normal saline 0.9%", "500 ml", "infusion", "bottle", 3500, 50.0, 200.0),
    ] {
        let id = match db.opt("SELECT id FROM item WHERE facility_id = $1 AND code = $2", &p![&fid, code]).await? {
            Some(r) => r.s("id"),
            None => db
                .one(
                    "INSERT INTO item (facility_id, code, name, item_type, base_unit, reorder_level, price_paise, strength, form, created_by)
                     VALUES ($1,$2,$3,'drug',$4,$5,$6,$7,$8,$9) RETURNING id",
                    &p![&fid, code, name, unit, reorder, price, strength, form, &uid],
                )
                .await?
                .s("id"),
        };
        if db.opt("SELECT 1 AS x FROM stock_batch WHERE item_id = $1", &p![&id]).await?.is_none() {
            for (batch, exp, share) in [("SYN-A", today + chrono::Duration::days(45), 0.3), ("SYN-B", today + chrono::Duration::days(540), 0.7)] {
                let q = (qty * share as f64).round();
                let b = db
                    .one(
                        "INSERT INTO stock_batch (facility_id, item_id, batch_no, expiry_date, qty) VALUES ($1,$2,$3,$4,$5) RETURNING id",
                        &p![&fid, &id, batch, exp.to_string(), q],
                    )
                    .await?;
                db.exec(
                    "INSERT INTO stock_txn (facility_id, item_id, batch_id, kind, qty, supplier, actor_id) VALUES ($1,$2,$3,'receipt',$4,'Synthetic supplier',$5)",
                    &p![&fid, &id, b.s("id"), q, &uid],
                )
                .await?;
            }
        }
    }
    Ok(())
}

/// Sound-alike keys for patients registered before name phonetics existed.
pub async fn backfill_phonetics(db: &Db) -> ApiResult<()> {
    use mohan_core::records::phonetic;
    for r in db.rows("SELECT id, given_name, family_name FROM patient WHERE given_name IS NOT NULL AND given_phonetic IS NULL LIMIT 5000", &[]).await? {
        db.exec(
            "UPDATE patient SET given_phonetic = $2, family_phonetic = $3 WHERE id = $1",
            &p![r.s("id"), r.os("given_name").map(|g| phonetic(&g)), r.os("family_name").map(|f| phonetic(&f))],
        )
        .await?;
    }
    Ok(())
}
