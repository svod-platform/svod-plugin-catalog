//! Идентичности владельцев и их миграция (локальный логин → ЕЛК). Только admin.
//!
//! Идентичность = логин в `created_by` версий (он же `preferred_username` после
//! перехода на ЕЛК). Если локальный логин совпал с корпоративным — миграция не
//! нужна. Иначе админ переносит идентичность на новый логин.
use crate::CatalogCtx;
use std::collections::{BTreeMap, HashSet};

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};

use airegistry_kernel::error::{ApiResult, AppError};
use airegistry_kernel::session::CurrentUser;

/// Идентичность (логин-автор) и число объектов, где он автор хотя бы одной версии.
#[derive(Serialize, utoipa::ToSchema)]
pub struct IdentitySummary {
    /// Логин (= `created_by` версий, он же `preferred_username` в ЕЛК).
    pub username: String,
    /// Сколько объектов реестра содержат версии этого автора.
    pub objects: usize,
}

/// Список идентичностей (логинов-авторов) с числом объектов.
#[utoipa::path(
    get, path = "/api/v1/admin/identities", tag = "setup",
    responses((status = 200, body = [IdentitySummary]), (status = 401), (status = 403))
)]
pub async fn list_identities(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<IdentitySummary>>> {
    if !user.can(airegistry_kernel::authz::caps::ADMIN) {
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

/// Запрос переноса идентичности.
#[derive(Deserialize, utoipa::ToSchema)]
pub struct ReassignReq {
    /// Старый логин (источник владения).
    pub from: String,
    /// Новый логин (обычно корпоративный/ЕЛК).
    pub to: String,
}

/// Результат переноса идентичности.
#[derive(Serialize, utoipa::ToSchema)]
pub struct ReassignResult {
    /// Сколько версий переназначено.
    pub changed: u64,
    pub from: String,
    pub to: String,
}

/// Перенести идентичность `from` → `to` (created_by версий/замечаний, актор
/// аудита, персональный доступ).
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
    if !user.can(airegistry_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    let from = req.from.trim();
    let to = req.to.trim();
    if from.is_empty() || to.is_empty() || from == to {
        return Err(AppError::BadRequest(
            "Укажите два разных непустых логина".into(),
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
