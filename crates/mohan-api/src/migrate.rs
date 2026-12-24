//! Forward-only migrations. Each file runs once inside a transaction; its checksum is recorded so an
//! edited, already-applied migration is detected instead of silently diverging.
use crate::crypto::sha256;
use crate::db::{Db, RowExt};
use crate::p;
use std::collections::HashMap;

pub const MIGRATIONS: &[(&str, &str)] = &[
    ("001_platform.sql", include_str!("../migrations/001_platform.sql")),
    ("002_adm4a_item_master.sql", include_str!("../migrations/002_adm4a_item_master.sql")),
    ("003_med1_emergency.sql", include_str!("../migrations/003_med1_emergency.sql")),
    ("004_one_step_arrival.sql", include_str!("../migrations/004_one_step_arrival.sql")),
    ("005_radha_share.sql", include_str!("../migrations/005_radha_share.sql")),
    ("006_patient_placement.sql", include_str!("../migrations/006_patient_placement.sql")),
    ("007_patient_details.sql", include_str!("../migrations/007_patient_details.sql")),
    ("008_service_queues.sql", include_str!("../migrations/008_service_queues.sql")),
    ("009_appointments.sql", include_str!("../migrations/009_appointments.sql")),
    ("010_wards_beds.sql", include_str!("../migrations/010_wards_beds.sql")),
    ("011_patient_lists.sql", include_str!("../migrations/011_patient_lists.sql")),
    ("012_clinical_chart.sql", include_str!("../migrations/012_clinical_chart.sql")),
    ("013_orders_stock.sql", include_str!("../migrations/013_orders_stock.sql")),
    ("014_billing.sql", include_str!("../migrations/014_billing.sql")),
    ("015_theatre_forms_staff.sql", include_str!("../migrations/015_theatre_forms_staff.sql")),
    ("016_hr.sql", include_str!("../migrations/016_hr.sql")),
    ("017_hospital_prescriptions.sql", include_str!("../migrations/017_hospital_prescriptions.sql")),
    ("018_setup_passwords.sql", include_str!("../migrations/018_setup_passwords.sql")),
    ("019_registers.sql", include_str!("../migrations/019_registers.sql")),
    ("020_inpatient_tax_deposits.sql", include_str!("../migrations/020_inpatient_tax_deposits.sql")),
];

pub async fn migrate(db: &Db, log: impl Fn(&str)) -> Result<Vec<String>, String> {
    db.batch(
        "CREATE TABLE IF NOT EXISTS schema_migration (
           name text PRIMARY KEY, checksum text NOT NULL, applied_at timestamptz NOT NULL DEFAULT now())",
    )
    .await
    .map_err(|e| e.message)?;
    let applied: HashMap<String, String> = db
        .rows("SELECT name, checksum FROM schema_migration", &[])
        .await
        .map_err(|e| e.message)?
        .into_iter()
        .map(|r| (r.s("name"), r.s("checksum")))
        .collect();
    let mut ran = vec![];
    for (name, sql) in MIGRATIONS {
        let sum = sha256(sql);
        if let Some(prev) = applied.get(*name) {
            if *prev != sum {
                return Err(format!("Migration {name} was modified after being applied (checksum mismatch)"));
            }
            continue;
        }
        let mut c = db.conn().await.map_err(|e| e.message)?;
        let q = c.begin().await.map_err(|e| e.message)?;
        q.batch(sql).await.map_err(|e| format!("Migration {name} failed: {}", e.message))?;
        q.exec("INSERT INTO schema_migration(name, checksum) VALUES ($1, $2)", &p![*name, &sum]).await.map_err(|e| e.message)?;
        q.commit().await.map_err(|e| e.message)?;
        log(&format!("applied {name}"));
        ran.push(name.to_string());
    }
    Ok(ran)
}
