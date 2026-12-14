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
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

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
    let output = super::VersionOutput::for_context(&cx);
    let mut items = Vec::new();
    for o in &all {
        if !access::object_visible(o, &user, &cx.schema) {
            continue;
        }
        for v in &o.versions {
            if matches!(v.status, VersionStatus::Submitted | VersionStatus::InReview) {
                let mut version = v.clone();
                output.redact_version(&mut version);
                items.push(ModerationItem {
                    object: ObjectSummary::of(o, &cx.schema),
                    version,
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
    let mut obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    if !access::object_visible(&obj, &user, &cx.schema) {
        return Err(AppError::Forbidden);
    }
    // Событие правки версии несёт значения полей, а версии видны не всем:
    // объект открыт читателю, черновик — нет. Факт правки остаётся, содержимое
    // убирается.
    super::redact_audit(&mut obj, &user, &cx.schema);
    Ok(Json(obj.audit))
}

#[utoipa::path(
    get, path = "/api/v1/attention", tag = "moderation",
    description = "Карточки, где ссылочные поля заполнены не кодами реестра (модератор/администратор).",
    responses((status = 200, body = Vec<crate::dto::AttentionItem>), (status = 401))
)]
pub async fn attention(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<crate::dto::AttentionItem>>> {
    // Пустой список, а не отказ — как и очередь проверки.
    if !user.can(crate::caps::MODERATE) {
        return Ok(Json(vec![]));
    }
    let all = cx.objects.list().await?;
    // Коды существующих карточек: по ним отличаем ссылку от свободного текста.
    let codes: std::collections::HashSet<String> =
        all.iter().map(|o| o.code.trim().to_string()).collect();
    // Поля, значения которых ДОЛЖНЫ быть кодами карточек. Список объявляет
    // схема продукта, а не каталог: у другого продукта такие поля свои.
    let ref_fields: Vec<&str> = cx
        .schema
        .fields
        .iter()
        .filter(|f| f.refs_objects)
        .map(|f| f.name)
        .collect();

    let mut items = Vec::new();
    for o in &all {
        if o.archived_at.is_some() || !access::object_visible(o, &user, &cx.schema) {
            continue;
        }
        // Смотрим действующую версию: карточка показывает её, о ней и вопрос.
        let Some(v) = o.published_version().or_else(|| o.versions.last()) else {
            continue;
        };
        let mut unknown = Vec::new();
        for f in &ref_fields {
            if let Some(a) = v.get_field(f).as_array() {
                for x in a.iter().filter_map(|x| x.as_str()) {
                    let x = x.trim();
                    if !x.is_empty() && !codes.contains(x) {
                        unknown.push(format!("{}: {}", cx.schema.label_of(f), x));
                    }
                }
            }
        }
        if !unknown.is_empty() {
            items.push(crate::dto::AttentionItem {
                object: crate::dto::ObjectSummary::of(o, &cx.schema),
                values: unknown,
            });
        }
    }
    Ok(Json(items))
}
