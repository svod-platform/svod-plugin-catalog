//! Персональный доступ (делегирование): владелец/админ выдаёт конкретным
//! пользователям право редактировать объект. Учитывается в `require_modify_access`.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

use crate::access;
use crate::dto::{AccessEntry, GrantAccessRequest};
use crate::store::ObjectAccessGrant;
use airegistry_kernel::domain::access::AuthUser;
use airegistry_kernel::error::{ApiResult, AppError};
use airegistry_kernel::session::CurrentUser;

/// Управление доступом — действие владельца/админа (не модерация). Гость → 401.
/// Возвращает объект (для дальнейшей логики), если разрешено.
async fn require_owner_or_admin(
    cx: &CatalogCtx,
    id: Uuid,
    user: &AuthUser,
) -> ApiResult<crate::store::RegistryObject> {
    if user.is_guest() {
        return Err(AppError::Unauthorized);
    }
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    if user.can(airegistry_kernel::authz::caps::ADMIN) || access::owns(&obj, user, &cx.schema) {
        Ok(obj)
    } else {
        Err(AppError::Forbidden)
    }
}

/// Справочник людей асинхронный (ходит в источник продукта), поэтому и сборка
/// записи — тоже.
async fn to_entry(cx: &CatalogCtx, g: ObjectAccessGrant) -> AccessEntry {
    AccessEntry {
        name: airegistry_kernel::directory::name_of(&cx.platform, &g.username).await,
        username: g.username,
        granted_by: g.granted_by,
        granted_at: g.granted_at,
    }
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}/access", tag = "access",
    description = "Персональные делегирования доступа к объекту.",
    params(("id" = Uuid, Path,)),
    responses((status = 200, body = [AccessEntry]), (status = 401), (status = 403), (status = 404))
)]
pub async fn list_access(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<AccessEntry>>> {
    require_owner_or_admin(&cx, id, &user).await?;
    let grants = cx.grants.list_object_access(id).await?;
    Ok(Json({
        let mut out = Vec::with_capacity(grants.len());
        for g in grants {
            out.push(to_entry(&cx, g).await);
        }
        out
    }))
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/access", tag = "access",
    description = "Выдать пользователю доступ к объекту (owner/admin).",
    params(("id" = Uuid, Path,)),
    request_body = GrantAccessRequest,
    responses((status = 201, body = AccessEntry), (status = 400), (status = 401), (status = 403), (status = 404))
)]
pub async fn grant_access(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Json(req): Json<GrantAccessRequest>,
) -> ApiResult<(StatusCode, Json<AccessEntry>)> {
    require_owner_or_admin(&cx, id, &user).await?;
    let username = req.username.trim().to_string();
    // Цель должна существовать: встроенные аккаунты ИЛИ локальные пользователи из БД.
    let known = airegistry_kernel::directory::contains(&cx.platform, &username).await;
    if !known {
        return Err(AppError::BadRequest(
            "Пользователь не найден в справочнике".into(),
        ));
    }
    cx.grants
        .grant_object_access(id, &username, &user.sub)
        .await?;
    // Возвращаем фактический грант (с датой), найдя его в списке.
    let entry = cx
        .grants
        .list_object_access(id)
        .await?
        .into_iter()
        .find(|g| g.username == username)
        .ok_or_else(|| AppError::Internal("грант не сохранился".into()))?;
    let entry = to_entry(&cx, entry).await;
    Ok((StatusCode::CREATED, Json(entry)))
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}/access/{username}", tag = "access",
    description = "Отозвать персональный доступ.",
    params(("id" = Uuid, Path,), ("username" = String, Path,)),
    responses((status = 204), (status = 401), (status = 403), (status = 404))
)]
pub async fn revoke_access(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, username)): Path<(Uuid, String)>,
) -> ApiResult<StatusCode> {
    require_owner_or_admin(&cx, id, &user).await?;
    if cx.grants.revoke_object_access(id, &username).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::NotFound)
    }
}
