//! Очередь модерации и журнал аудита объекта.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
};
use uuid::Uuid;

use crate::access;
use crate::dto::{ModerationItem, ObjectSummary};
use crate::store::{AuditEvent, VersionStatus};
use airegistry_kernel::error::{ApiResult, AppError};
use airegistry_kernel::session::CurrentUser;

#[utoipa::path(
    get, path = "/api/v1/moderation", tag = "versions",
    description = "Очередь модерации — версии на проверке (moderator/admin).",
    responses((status = 200, body = [ModerationItem]), (status = 401))
)]
pub async fn moderation_queue(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<ModerationItem>>> {
    // Очередь — инструмент модератора/администратора.
    if !user.can(crate::caps::MODERATE) {
        return Ok(Json(vec![]));
    }
    let all = cx.objects.list().await?;
    let mut items = Vec::new();
    for o in &all {
        if !access::object_visible(o, &user, &cx.schema) {
            continue;
        }
        for v in &o.versions {
            if matches!(v.status, VersionStatus::Submitted | VersionStatus::InReview) {
                items.push(ModerationItem {
                    object: ObjectSummary::of(o, &cx.schema),
                    version: v.clone(),
                });
            }
        }
    }
    Ok(Json(items))
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}/audit", tag = "audit",
    description = "Журнал аудита объекта (хронология действий).",
    params(("id" = Uuid, Path,)),
    responses((status = 200, body = [AuditEvent]), (status = 401), (status = 403), (status = 404))
)]
pub async fn get_audit(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<AuditEvent>>> {
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    if !access::object_visible(&obj, &user, &cx.schema) {
        return Err(AppError::Forbidden);
    }
    Ok(Json(obj.audit))
}
