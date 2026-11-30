#![allow(dead_code)]
//! Test harness: a throw-away embedded PostgreSQL per environment, migrated and seeded with synthetic data,
//! and an in-process router (no network).
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use mohan_api::platform::outbox::{Consumer, OutboxRelay};
use mohan_api::{Db, build_app, build_app_with, migrate::migrate, modules::tasks::task_notifier, seed::{DEV_PASSWORD, seed_all}};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

pub struct Env {
    pub db: Db,
    pub app: Router,
    pub relay: Arc<OutboxRelay>,
}

pub struct Res {
    pub status: u16,
    pub body: Value,
    pub headers: HashMap<String, String>,
}

impl Res {
    pub fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }
}

pub fn idem() -> Vec<(&'static str, String)> {
    vec![("idempotency-key", uuid::Uuid::new_v4().to_string())]
}

pub fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Env {
    pub async fn new(extra: Vec<Consumer>) -> Env {
        // MOHAN_TEST_LOG=1 prints server-side errors (500s) while debugging a test.
        if std::env::var("MOHAN_TEST_LOG").is_ok() {
            let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        }
        let db = Db::open_temporary().await.expect("embedded postgres");
        migrate(&db, |_| {}).await.expect("migrate");
        seed_all(&db).await.expect("seed");
        let mut consumers = vec![task_notifier()];
        consumers.extend(extra);
        let relay = Arc::new(OutboxRelay::with_options(db.clone(), consumers, 3, 50, 0));
        Env { app: build_app(db.clone()), db, relay }
    }

    /// Same environment, with password-free development sign-in switched on.
    pub async fn new_open() -> Env {
        let mut env = Env::new(vec![]).await;
        env.app = build_app_with(env.db.clone(), true);
        env
    }

    pub async fn call(&self, token: Option<&str>, method: &str, url: &str, body: Option<Value>, headers: &[(&str, String)]) -> Res {
        let mut b = Request::builder().method(method).uri(url);
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        for (k, v) in headers {
            b = b.header(*k, v);
        }
        let req = match body {
            Some(v) => b.header("content-type", "application/json").body(Body::from(v.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status().as_u16();
        let headers = resp.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap_or(Value::Null) };
        Res { status, body, headers }
    }

    pub async fn get(&self, token: &str, url: &str) -> Res {
        self.call(Some(token), "GET", url, None, &[]).await
    }
    pub async fn post(&self, token: &str, url: &str, body: Value) -> Res {
        self.call(Some(token), "POST", url, Some(body), &[]).await
    }
    pub async fn post_idem(&self, token: &str, url: &str, body: Value) -> Res {
        self.call(Some(token), "POST", url, Some(body), &idem()).await
    }

    pub async fn login(&self, username: &str) -> String {
        self.login_at(username, "FAC-01").await
    }

    pub async fn login_at(&self, username: &str, facility: &str) -> String {
        let r = self
            .call(None, "POST", "/v1/auth/login", Some(json!({ "username": username, "password": DEV_PASSWORD, "facilityCode": facility })), &[])
            .await;
        assert_eq!(r.status, 201, "login {username} failed: {}", r.body);
        r.body["token"].as_str().unwrap().to_string()
    }

    /// First column of the first row as an integer (e.g. `SELECT count(*)::int n ...`).
    pub async fn count(&self, sql: &str, params: &[&str]) -> i64 {
        let p: Vec<mohan_api::db::P> = params.iter().map(|s| (*s).into()).collect();
        let row = self.db.one(sql, &p).await.unwrap();
        row.as_object().unwrap().values().next().unwrap().as_i64().unwrap()
    }

    pub async fn close(self) {
        self.db.shutdown().await;
    }
}
