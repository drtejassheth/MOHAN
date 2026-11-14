use crate::db::Db;
use crate::error::{ApiError, ApiResult};
use crate::platform::audit::{Audit, audit_standalone};
use crate::platform::context::{AuthzDecision, Ctx};
use serde_json::json;

/// The resource an authorization check is about (for the denial audit row).
#[derive(Default)]
pub struct Res<'a> {
    pub ty: &'a str,
    pub id: Option<&'a str>,
    pub patient_ref: Option<&'a str>,
}

pub fn res(ty: &str) -> Res<'_> {
    Res { ty, id: None, patient_ref: None }
}
pub fn res_id<'a>(ty: &'a str, id: &'a str) -> Res<'a> {
    Res { ty, id: Some(id), patient_ref: None }
}

/// Enforce a permission on the server, auditing every denial.
pub async fn require_permission(db: &Db, ctx: &Ctx, perm: &str, r: Res<'_>) -> ApiResult<AuthzDecision> {
    let d = ctx.decide(perm, r.patient_ref);
    if !d.allowed {
        let mut a = Audit::new("authz.check", "denied").by(ctx).resource_type(r.ty).details(json!({ "permission": perm }));
        a.resource_id = r.id.or(r.patient_ref).map(String::from);
        audit_standalone(db, &a).await?;
        return Err(ApiError::forbidden(format!("Missing permission {perm}")));
    }
    Ok(d)
}
