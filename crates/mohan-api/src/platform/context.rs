//! Server-side request context. Built only from the authenticated session — never from client claims.
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveBreakGlass {
    pub id: String,
    pub patient_ref: String,
    pub permissions: Vec<String>,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserRef {
    pub id: String,
    pub username: String,
    pub display_name: String,
}

#[derive(Debug, Clone)]
pub struct Ctx {
    pub correlation_id: String,
    pub user: UserRef,
    pub org_id: String,
    pub facility_id: String,
    pub facility_code: String,
    pub session_id: String,
    pub roles: Vec<String>,
    pub permissions: HashSet<String>,
    pub break_glass: Vec<ActiveBreakGlass>,
    /// The account was given a password by someone else and must choose its own before doing anything else.
    pub must_change_password: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AuthzDecision {
    pub allowed: bool,
    pub via_break_glass: Option<ActiveBreakGlass>,
}

impl Ctx {
    pub fn has(&self, perm: &str) -> bool {
        self.permissions.contains(perm)
    }

    /// Default-deny policy check. Break-glass only extends eligible clinical-read permissions,
    /// and only for the specific patient named in the grant.
    pub fn decide(&self, perm: &str, patient_ref: Option<&str>) -> AuthzDecision {
        if self.has(perm) {
            return AuthzDecision { allowed: true, via_break_glass: None };
        }
        if let Some(pr) = patient_ref {
            if mohan_core::BREAK_GLASS_ELIGIBLE.contains(&perm) {
                let now = chrono::Utc::now();
                let g = self.break_glass.iter().find(|b| {
                    b.patient_ref == pr
                        && b.permissions.iter().any(|p| p == perm)
                        && chrono::DateTime::parse_from_rfc3339(&b.expires_at).map(|t| t > now).unwrap_or(false)
                });
                if let Some(g) = g {
                    return AuthzDecision { allowed: true, via_break_glass: Some(g.clone()) };
                }
            }
        }
        AuthzDecision::default()
    }
}
