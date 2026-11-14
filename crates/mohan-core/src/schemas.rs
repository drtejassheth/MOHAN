//! Request schemas shared by the server (authoritative validation) and the desktop client
//! (early feedback). Each type deserializes with serde and is then checked with `validate()`.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// One validation problem, addressed by field path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Issue {
    pub path: String,
    pub message: String,
}

/// Collects validation issues. Strings are trimmed by the caller where the schema says "trim".
#[derive(Default, Debug)]
pub struct Check {
    pub issues: Vec<Issue>,
}

impl Check {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn fail(&mut self, path: &str, message: impl Into<String>) {
        self.issues.push(Issue { path: path.into(), message: message.into() });
    }
    pub fn len(&mut self, path: &str, s: &str, min: usize, max: usize) {
        let n = s.chars().count();
        if n < min {
            self.fail(path, format!("must be at least {min} characters"));
        } else if n > max {
            self.fail(path, format!("must be at most {max} characters"));
        }
    }
    pub fn opt_len(&mut self, path: &str, s: &Option<String>, min: usize, max: usize) {
        if let Some(s) = s {
            self.len(path, s, min, max);
        }
    }
    pub fn re(&mut self, path: &str, s: &str, re: &Regex, message: &str) {
        if !re.is_match(s) {
            self.fail(path, message);
        }
    }
    pub fn range_i(&mut self, path: &str, x: i64, lo: i64, hi: i64) {
        if x < lo || x > hi {
            self.fail(path, format!("must be between {lo} and {hi}"));
        }
    }
    pub fn range_f(&mut self, path: &str, x: f64, lo: f64, hi: f64) {
        if !x.is_finite() || x < lo || x > hi {
            self.fail(path, format!("must be between {lo} and {hi}"));
        }
    }
    pub fn opt_range_f(&mut self, path: &str, x: Option<f64>, lo: f64, hi: f64) {
        if let Some(x) = x {
            self.range_f(path, x, lo, hi);
        }
    }
    pub fn one_of(&mut self, path: &str, s: &str, allowed: &[&str]) {
        if !allowed.contains(&s) {
            self.fail(path, format!("must be one of: {}", allowed.join(", ")));
        }
    }
    pub fn uuid(&mut self, path: &str, s: &str) {
        if !UUID_RE.is_match(s) {
            self.fail(path, "must be a UUID");
        }
    }
    pub fn subdivision(&mut self, path: &str, s: &str) {
        if !crate::catalog::is_subdivision_code_syntax(s) {
            self.fail(path, "must be a ring subdivision code like Adm4c");
        }
    }
    pub fn iso_time(&mut self, path: &str, s: &str) {
        if chrono::DateTime::parse_from_rfc3339(s).is_err() {
            self.fail(path, "must be an ISO-8601 date-time");
        }
    }
    pub fn into_result(self) -> Result<(), Vec<Issue>> {
        if self.issues.is_empty() { Ok(()) } else { Err(self.issues) }
    }
}

pub static UUID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap());
static ITEM_CODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z0-9][A-Z0-9-]{1,31}$").unwrap());
static DECIMAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,9}(\.\d{1,3})?$").unwrap());

pub trait Validate {
    /// Normalise (trim) and validate in place.
    fn validate(&mut self) -> Result<(), Vec<Issue>>;
}

fn trim(s: &mut String) {
    let t = s.trim();
    if t.len() != s.len() {
        *s = t.to_string();
    }
}
fn trim_opt(s: &mut Option<String>) {
    if let Some(x) = s {
        trim(x);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    pub facility_code: String,
}

impl Validate for LoginRequest {
    fn validate(&mut self) -> Result<(), Vec<Issue>> {
        let mut c = Check::new();
        c.len("username", &self.username, 1, 64);
        c.len("password", &self.password, 1, 256);
        c.len("facilityCode", &self.facility_code, 1, 32);
        c.into_result()
    }
}

pub const ITEM_TYPES: &[&str] = &["drug", "consumable", "implant", "cssd_consumable", "kitchen", "spare", "other"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemCreate {
    pub code: String,
    pub name: String,
    pub item_type: String,
    pub base_unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reorder_level: Option<String>,
}

impl Validate for ItemCreate {
    fn validate(&mut self) -> Result<(), Vec<Issue>> {
        trim(&mut self.name);
        trim(&mut self.base_unit);
        trim_opt(&mut self.storage);
        let mut c = Check::new();
        c.re("code", &self.code, &ITEM_CODE_RE, "uppercase letters, digits and hyphens");
        c.len("name", &self.name, 2, 200);
        c.one_of("itemType", &self.item_type, ITEM_TYPES);
        c.len("baseUnit", &self.base_unit, 1, 20);
        c.opt_len("storage", &self.storage, 0, 200);
        if let Some(r) = &self.reorder_level {
            c.re("reorderLevel", r, &DECIMAL_RE, "non-negative decimal, max 3 places");
        }
        c.into_result()
    }
}

// ---- Cross-ring task state machine (FLOW-01) ----
pub const TASK_STATES: &[&str] = &["requested", "accepted", "in_progress", "completed", "failed", "cancelled", "compensated"];

pub fn task_transitions(from: &str) -> &'static [&'static str] {
    match from {
        "requested" => &["accepted", "cancelled"],
        "accepted" => &["in_progress", "cancelled"],
        "in_progress" => &["completed", "failed", "cancelled"],
        "failed" => &["compensated", "in_progress"],
        _ => &[],
    }
}

/// Transitions that must carry a reason.
pub const TASK_REASON_REQUIRED: &[&str] = &["failed", "cancelled", "compensated"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreate {
    pub origin_code: String,
    pub target_code: String,
    pub title: String,
    #[serde(default = "routine")]
    pub priority: String,
}
fn routine() -> String {
    "routine".into()
}

impl Validate for TaskCreate {
    fn validate(&mut self) -> Result<(), Vec<Issue>> {
        trim(&mut self.title);
        let mut c = Check::new();
        c.subdivision("originCode", &self.origin_code);
        c.subdivision("targetCode", &self.target_code);
        c.len("title", &self.title, 3, 200);
        c.one_of("priority", &self.priority, &["routine", "urgent", "emergency"]);
        c.into_result()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskTransition {
    pub to: String,
    pub expected_version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Validate for TaskTransition {
    fn validate(&mut self) -> Result<(), Vec<Issue>> {
        trim_opt(&mut self.reason);
        let mut c = Check::new();
        c.one_of("to", &self.to, TASK_STATES);
        if self.expected_version < 1 {
            c.fail("expectedVersion", "must be a positive integer");
        }
        c.opt_len("reason", &self.reason, 0, 500);
        c.into_result()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakGlassRequest {
    pub reason: String,
    pub patient_ref: String,
    #[serde(default = "thirty")]
    pub minutes: i64,
}
fn thirty() -> i64 {
    30
}

impl Validate for BreakGlassRequest {
    fn validate(&mut self) -> Result<(), Vec<Issue>> {
        trim(&mut self.reason);
        trim(&mut self.patient_ref);
        let mut c = Check::new();
        if self.reason.chars().count() < 10 {
            c.fail("reason", "describe the emergency (min 10 chars)");
        } else {
            c.len("reason", &self.reason, 10, 500);
        }
        c.len("patientRef", &self.patient_ref, 1, 64);
        c.range_i("minutes", self.minutes, 5, 60);
        c.into_result()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakGlassReview {
    pub outcome: String,
    pub note: String,
}

impl Validate for BreakGlassReview {
    fn validate(&mut self) -> Result<(), Vec<Issue>> {
        trim(&mut self.note);
        let mut c = Check::new();
        c.one_of("outcome", &self.outcome, &["appropriate", "inappropriate", "needs_followup"]);
        c.len("note", &self.note, 3, 1000);
        c.into_result()
    }
}

/// Error body returned by every API failure.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiErrorDetail {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub correlation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub error: ApiErrorDetail,
}
