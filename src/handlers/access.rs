//! Personal access (delegation): an owner or admin grants specific users working access to an object.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

use crate::access;
use crate::dto::{AccessEntry, GrantAccessRequest, ObjectAccessEntry};
use crate::store::ObjectAccessGrant;
use svod_kernel::domain::access::AuthUser;
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

/// Access management is an owner/admin action, not moderation. Guest → 401. Returns the object for
/// subsequent logic if access is allowed.
async fn require_owner_or_admin(
    cx: &CatalogCtx,
    id: Uuid,
    user: &AuthUser,
) -> ApiResult<crate::store::RegistryObject> {
    if user.is_guest() {
        return Err(AppError::Unauthorized);
    }
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    if user.can(svod_kernel::authz::caps::ADMIN) || access::owns(&obj, user, &cx.schema) {
        Ok(obj)
    } else {
        Err(AppError::Forbidden)
    }
}

/// The people directory is asynchronous (it calls the product's source), so building the entry is
/// asynchronous too.
async fn to_entry(cx: &CatalogCtx, g: ObjectAccessGrant) -> AccessEntry {
    AccessEntry {
        name: svod_kernel::directory::name_of(&cx.platform, &g.username).await,
        username: g.username,
        granted_by: g.granted_by,
        granted_at: g.granted_at,
    }
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}/access", tag = "access",
    description = "Personal access delegations for an object.",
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
    get, path = "/api/v1/access", tag = "access",
    description = "All personal access grants in the registry—a summary for administration.",
    responses((status = 200, body = [ObjectAccessEntry]), (status = 401), (status = 403))
)]
pub async fn list_all_access(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<ObjectAccessEntry>>> {
    // A summary across the entire registry requires administrator access. An owner can see access
    // grants for their own record on that record; this summary also covers other people's objects.
    if !user.can(svod_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    let grants = cx.grants.list_all_access().await?;
    let mut out = Vec::with_capacity(grants.len());
    for (object_id, g) in grants {
        let e = to_entry(&cx, g).await;
        out.push(ObjectAccessEntry {
            object_id,
            username: e.username,
            name: e.name,
            granted_by: e.granted_by,
            granted_at: e.granted_at,
        });
    }
    Ok(Json(out))
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/access", tag = "access",
    description = "Grant a user access to an object (owner/admin).",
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
    // The target must exist: built-in accounts OR local users from the database.
    let known = svod_kernel::directory::contains(&cx.platform, &username).await;
    if !known {
        return Err(AppError::BadRequest("User not found in directory".into()));
    }
    cx.grants
        .grant_object_access(id, &username, &user.sub)
        .await?;
    // Return the actual grant (with its date) by finding it in the list.
    let entry = cx
        .grants
        .list_object_access(id)
        .await?
        .into_iter()
        .find(|g| g.username == username)
        .ok_or_else(|| AppError::Internal("grant was not saved".into()))?;
    let entry = to_entry(&cx, entry).await;
    Ok((StatusCode::CREATED, Json(entry)))
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}/access/{username}", tag = "access",
    description = "Revoke personal access.",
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
