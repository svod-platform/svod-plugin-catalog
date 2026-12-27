//! Owner identities and their migration (local login → OIDC login). Admin only.
//!
//! An identity is the login in `created_by` on versions (also `preferred_username` after the switch
//! to OIDC). If the local login matches the corporate login, no migration is needed. Otherwise, an
//! admin transfers the identity to the new login.
use crate::CatalogCtx;
use std::collections::{BTreeMap, HashSet};

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};

use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

/// Identity (author login) and the number of objects where they authored at least one version.
#[derive(Serialize, utoipa::ToSchema)]
pub struct IdentitySummary {
    /// Version author login (`created_by`; for OIDC, `preferred_username`).
    pub username: String,
    /// Number of registry objects that contain versions by this author.
    pub objects: usize,
}

/// List identities (author logins) with the number of objects.
#[utoipa::path(
    get, path = "/api/v1/admin/identities", tag = "setup",
    responses((status = 200, body = [IdentitySummary]), (status = 401), (status = 403))
)]
pub async fn list_identities(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<IdentitySummary>>> {
    if !user.can(svod_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for o in cx.objects.list().await? {
        let logins: HashSet<&str> = o.versions.iter().map(|v| v.created_by.as_str()).collect();
        for l in logins {
            *counts.entry(l.to_string()).or_default() += 1;
        }
    }
    let out = counts
        .into_iter()
        .map(|(username, objects)| IdentitySummary { username, objects })
        .collect();
    Ok(Json(out))
}

/// Identity transfer request.
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ReassignReq {
    /// Old login (ownership source).
    pub from: String,
    /// Login to transfer authorship to.
    pub to: String,
}

/// Identity transfer result.
#[derive(Serialize, utoipa::ToSchema)]
pub struct ReassignResult {
    /// Number of versions reassigned.
    pub changed: u64,
    pub from: String,
    pub to: String,
}

/// Transfer identity `from` → `to` (`created_by` on versions/comments, audit actor, personal
/// access).
#[utoipa::path(
    post, path = "/api/v1/admin/identity/reassign", tag = "setup",
    request_body = ReassignReq,
    responses((status = 200, body = ReassignResult), (status = 400), (status = 401), (status = 403))
)]
pub async fn reassign_identity(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Json(req): Json<ReassignReq>,
) -> ApiResult<Json<ReassignResult>> {
    if !user.can(svod_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    let from = req.from.trim();
    let to = req.to.trim();
    if from.is_empty() || to.is_empty() || from == to {
        return Err(AppError::BadRequest(
            "Enter two different, non-empty usernames".into(),
        ));
    }
    let changed = cx.grants.reassign_identity(from, to).await?;
    tracing::info!(
        "identity reassign {from} -> {to} by {}: {changed} version records",
        user.sub
    );
    Ok(Json(ReassignResult {
        changed,
        from: from.to_string(),
        to: to.to_string(),
    }))
}
