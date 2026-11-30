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
            permissions: cat(s(&["Adm3c:task.create", "Med1a:board.view", "Med1a:episode.register", "Adm1a:patient.read", "Adm1a:patient.edit", "Adm1a:appointment.manage"]), q(&["Adm1a"])) },
        RoleDef { code: "doctor", name: "Doctor", description: "Assigned clinical care incl. emergency department",
            permissions: cat(
                cat(s(&["Med2a:chart.read", "Med2a:radha.import", "Med2a:radha.read", "Med2a:radha.edit", "Adm3a:breakglass.request", "Adm3c:task.create", "Adm1a:appointment.manage"]), s(ED_CORE)),
                cat(s(&["Med1a:disposition.record", "Med1b:mtp.activate", "Med1c:fluid.authorize"]),
                    q(&["Med1a", "Med1b", "Med1c", "Med1d", "Med2a", "Med3a", "Med3b"])),
            ) },
        RoleDef { code: "nurse", name: "Nurse", description: "Triage, observations, fluids, code documentation (no standing chart-wide read)",
            permissions: cat(cat(s(&["Adm3a:breakglass.request", "Adm3c:task.create"]), s(ED_CORE)), q(&["Med1a", "Med1b", "Med1c", "Med1d", "Med3a"])) },
        RoleDef { code: "clinical_governance", name: "Clinical governance lead", description: "Reviews and approves clinical protocol versions",
            permissions: cat(s(&["Edu3d:content.read", "Edu3d:content.approve", "Adm3c:task.create"]), q(&["Edu3d"])) },
        RoleDef { code: "blood_bank", name: "Blood bank officer", description: "Blood component requests and issue (Med4c)",
            permissions: cat(s(&["Adm3c:task.create"]), q(&["Med4c"])) },
        RoleDef { code: "mrd", name: "Medical records / MLC officer", description: "Medico-legal case work (Adm1b)",
            permissions: cat(s(&["Adm3c:task.create", "Adm1a:patient.read", "Adm1a:patient.edit"]), q(&["Adm1b"])) },
        // DEVELOPMENT ONLY: every permission, for walking through the whole app. Breaks separation of duties by design,
        // so it is only seeded into development databases (embedded server or MOHAN_SEED=1). Never grant in production.
        RoleDef { code: "dev_master", name: "DEV master (all permissions)", description: "Development walk-through account — not for production",
            permissions: cat(
                PERMISSIONS.iter().map(|(c, _)| c.to_string()).collect(),
                subdivisions().flat_map(|sd| q(&[sd.sub.code.as_str()])).collect(),
            ) },
        RoleDef { code: "storekeeper", name: "Stores / inventory", description: "Item masters and stock",
            permissions: cat(s(&["Adm4a:item.read", "Adm4a:item.create", "Adm3c:task.create"]), q(&["Adm4a", "Adm4c", "Adm4d"])) },
        RoleDef { code: "housekeeping_supervisor", name: "Housekeeping supervisor", description: "Cleaning and bed turnaround",
            permissions: cat(s(&["Adm3c:task.create"]), q(&["Mnt3a"])) },
        RoleDef { code: "auditor", name: "Auditor", description: "Audit review and break-glass review; no clinical content",
            permissions: cat(s(&["Adm3d:audit.read", "Adm3a:breakglass.review"]), vec![queue_permission("Adm3d", QueueAccess::View)]) },
        RoleDef { code: "sysadmin", name: "System administrator", description: "Technical administration; no automatic clinical access",
            permissions: cat(s(&["Adm3c:task.read_all", "Adm3c:task.create", "Adm3c:outbox.read", "Med3a:bed.configure"]), q(&["Adm3a", "Adm3c"])) },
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
    if db.opt("SELECT 1 AS x FROM organization LIMIT 1", &[]).await?.is_some() {
        return Ok(false);
    }
    let pw = dev_hash().await;
    let mut c = db.conn().await?;
    let t = c.begin().await?;
    let org = t
        .one("INSERT INTO organization (code, name) VALUES ('MOHAN-DEMO', 'Demo Multispecialty Hospital (SYNTHETIC)') RETURNING id", &[])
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

pub async fn seed_all(db: &Db) -> ApiResult<()> {
    seed_catalog(db).await?;
    seed_permissions(db).await?;
    seed_clinical_content(db).await?;
    seed_demo_data(db).await?;
    ensure_dev_users(db).await?;
    seed_demo_beds(db).await?;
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
