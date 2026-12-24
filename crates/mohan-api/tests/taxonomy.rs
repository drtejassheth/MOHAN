// Acceptance #19: exactly 4 rings, 16 divisions, 64 a-d subdivisions; no fifth branch accepted.
mod common;
use common::*;

#[tokio::test(flavor = "multi_thread")]
async fn ring_catalog_constraints() {
    let env = Env::new(vec![]).await;
    let c = env
        .db
        .one("SELECT (SELECT count(*) FROM ring)::int r, (SELECT count(*) FROM ring_division)::int d, (SELECT count(*) FROM ring_subdivision)::int s", &[])
        .await
        .unwrap();
    assert_eq!(c, serde_json::json!({ "r": 4, "d": 16, "s": 64 }));
    assert_eq!(env.db.one("SELECT mohan_validate_catalog() AS v", &[]).await.unwrap()["v"], "ok");

    // A fifth subdivision (Med1e)
    let e = env.db.exec("INSERT INTO ring_subdivision (code, division_code, letter, name, phase) VALUES ('Med1e','Med1','e','x',3)", &[]).await.unwrap_err();
    assert!(e.message.contains("check constraint"), "{}", e.message);
    // A fifth division and a fifth ring
    assert!(env.db.exec("INSERT INTO ring_division (code, ring_code, ordinal, name) VALUES ('Mnt5','Mnt',5,'x')", &[]).await.is_err());
    assert!(env.db.exec("INSERT INTO ring (code, ordinal, name) VALUES ('IS', 5, 'Information Systems')", &[]).await.is_err());
    // Mismatched parent codes (Med1a under Med2)
    assert!(env.db.exec("INSERT INTO ring_subdivision (code, division_code, letter, name, phase) VALUES ('Med1a','Med2','a','x',3)", &[]).await.is_err());

    // Detects an incomplete catalog (and the change rolls back)
    {
        let mut c = env.db.conn().await.unwrap();
        let q = c.begin().await.unwrap();
        q.exec("DELETE FROM role_permission WHERE permission_code LIKE 'Edu4d:%'", &[]).await.unwrap();
        q.exec("DELETE FROM permission WHERE owner_code = 'Edu4d'", &[]).await.unwrap();
        q.exec("DELETE FROM ring_subdivision WHERE code = 'Edu4d'", &[]).await.unwrap();
        let e = q.exec("SELECT mohan_validate_catalog()", &[]).await.unwrap_err();
        assert!(e.message.contains("ring catalog incomplete"), "{}", e.message);
    }
    assert_eq!(env.db.one("SELECT mohan_validate_catalog() AS v", &[]).await.unwrap()["v"], "ok");
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_the_full_catalog_without_renumbering() {
    let env = Env::new(vec![]).await;
    let token = env.login("hk.demo").await;
    let r = env.get(&token, "/v1/catalog").await;
    let subs: Vec<serde_json::Value> = r.body["rings"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|x| x["divisions"].as_array().unwrap().iter().flat_map(|d| d["subdivisions"].as_array().unwrap().clone()))
        .collect();
    assert_eq!(subs.len(), 64);
    let viewable: Vec<&str> = subs.iter().filter(|s| s["canView"] == true).map(|s| s["code"].as_str().unwrap()).collect();
    // The housekeeping supervisor keeps the four housekeeping sections: cleaning, waste, laundry and kitchen.
    assert_eq!(viewable, vec!["Mnt3a", "Mnt3b", "Mnt3c", "Mnt3d"]);
    env.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_locations_that_break_the_hierarchy() {
    let env = Env::new(vec![]).await;
    let fac = env.db.one("SELECT id FROM facility WHERE code = 'FAC-01'", &[]).await.unwrap()["id"].as_str().unwrap().to_string();
    let bld = env.db.one("SELECT id FROM location WHERE code = 'BLD-A'", &[]).await.unwrap()["id"].as_str().unwrap().to_string();
    let e = env
        .db
        .exec("INSERT INTO location (facility_id, parent_id, kind, code, name) VALUES ($1,$2,'bed','BAD-BED','x')", &[fac.into(), bld.into()])
        .await
        .unwrap_err();
    assert!(e.message.contains("invalid location hierarchy"), "{}", e.message);
    env.close().await;
}
