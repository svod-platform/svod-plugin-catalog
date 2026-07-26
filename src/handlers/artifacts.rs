//! Обработчики связанных артефактов версии.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

use super::{mutate, push_audit};
use crate::dto::CreateArtifactRequest;
use crate::lifecycle::is_editable;
use crate::store::{ArtifactState, VersionArtifact};
use airegistry_kernel::error::{ApiResult, AppError};
use airegistry_kernel::session::CurrentUser;

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions/{version_id}/artifacts", tag = "artifacts",
    description = "Добавить артефакт-ссылку к версии (HTTPS; http — только admin).",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    request_body = CreateArtifactRequest,
    responses((status = 201, body = VersionArtifact), (status = 401), (status = 403), (status = 404), (status = 409))
)]
pub async fn add_artifact(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
    Json(req): Json<CreateArtifactRequest>,
) -> ApiResult<(StatusCode, Json<VersionArtifact>)> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    if req.title.trim().is_empty() || req.url.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Наименование и адрес ресурса обязательны".into(),
        ));
    }
    // HTTP запрещён — только HTTPS; незащищённый http:// может задать лишь админ.
    if req.url.trim().to_ascii_lowercase().starts_with("http://")
        && !user.can(airegistry_kernel::authz::caps::ADMIN)
    {
        return Err(AppError::BadRequest(
            "HTTP-ссылки запрещены — используйте HTTPS (http может задать только администратор)"
                .into(),
        ));
    }
    let granted = super::delegated_users(&cx, id).await;
    mutate(&cx, id, |obj| {
        super::require_modify_access(obj, &user, &granted, &cx.schema)?;
        let label;
        let art;
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if !is_editable(v.status) {
                return Err(AppError::Conflict(
                    "Версия не редактируется в текущем статусе".into(),
                ));
            }
            let a = VersionArtifact {
                id: Uuid::new_v4(),
                artifact_type: req.artifact_type,
                title: req.title,
                url: req.url,
                visibility: req.visibility,
                state: ArtifactState::Active,
            };
            v.artifacts.push(a.clone());
            art = a;
            label = v.version_label.clone();
        }
        push_audit(
            obj,
            format!("Добавлен артефакт «{}» — версия {}", art.title, label),
            &user,
            None,
        );
        Ok((StatusCode::CREATED, Json(art)))
    })
    .await
}

/// Проверка доступности ссылок артефактов версии (по запросу). Owner/staff/делегат
/// — чтобы ограничить SSRF-поверхность доверенными пользователями. Результат не
/// персистится (первая итерация) — отдаётся вызывающему.
#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions/{version_id}/artifacts/check", tag = "artifacts",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    responses((status = 200), (status = 401), (status = 403), (status = 404))
)]
pub async fn check_links(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    if !airegistry_kernel::linkcheck::enabled(&cx.platform) {
        return Err(AppError::Forbidden); // фича выключена (DISABLE_LINK_CHECK)
    }
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    let granted = super::delegated_users(&cx, id).await;
    super::require_modify_access(&obj, &user, &granted, &cx.schema)?;
    let v = obj.version(vid).ok_or(AppError::NotFound)?;

    let mut out = Vec::with_capacity(v.artifacts.len());
    for a in &v.artifacts {
        let Some(checker) = cx
            .platform
            .get::<dyn airegistry_kernel::linkcheck::LinkChecker>()
        else {
            return Err(AppError::NotFound);
        };
        let chk = checker.check_url(&a.url).await;
        out.push(serde_json::json!({
            "artifactId": a.id,
            "status": chk.status,
            "httpCode": chk.http_code,
        }));
    }
    Ok(Json(serde_json::Value::Array(out)))
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}/versions/{version_id}/artifacts/{artifact_id}", tag = "artifacts",
    description = "Удалить артефакт версии.",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,), ("artifact_id" = Uuid, Path,)),
    responses((status = 204), (status = 401), (status = 403), (status = 404), (status = 409))
)]
pub async fn delete_artifact(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid, aid)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    let granted = super::delegated_users(&cx, id).await;
    mutate(&cx, id, |obj| {
        super::require_modify_access(obj, &user, &granted, &cx.schema)?;
        let (label, title);
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if !is_editable(v.status) {
                return Err(AppError::Conflict(
                    "Версия не редактируется в текущем статусе".into(),
                ));
            }
            let pos = v
                .artifacts
                .iter()
                .position(|a| a.id == aid)
                .ok_or(AppError::NotFound)?;
            title = v.artifacts[pos].title.clone();
            v.artifacts.remove(pos);
            label = v.version_label.clone();
        }
        push_audit(
            obj,
            format!("Удалён артефакт «{}» — версия {}", title, label),
            &user,
            None,
        );
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}
