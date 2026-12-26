//! Handlers for version artifacts.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

use super::{load_visible_object, mutate_with_access, push_audit};
use crate::dto::CreateArtifactRequest;
use crate::lifecycle::is_editable;
use crate::store::{ArtifactState, VersionArtifact};
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::linkcheck::LinkHealth;
use svod_kernel::session::CurrentUser;

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions/{version_id}/artifacts", tag = "artifacts",
    description = "Add an artifact link to a version (HTTPS; HTTP only for admins).",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    request_body = CreateArtifactRequest,
    responses((status = 201, body = VersionArtifact), (status = 400), (status = 401), (status = 403), (status = 404), (status = 409))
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
            "Resource name and address are required".into(),
        ));
    }
    // HTTP is forbidden; only HTTPS is allowed. Only an admin can set an insecure `http://` URL.
    if req.url.trim().to_ascii_lowercase().starts_with("http://")
        && !user.can(svod_kernel::authz::caps::ADMIN)
    {
        return Err(AppError::BadRequest(
            "HTTP links are prohibited — use HTTPS (only an administrator can set http)".into(),
        ));
    }
    mutate_with_access(&cx, id, &user, |obj, _| {
        let label;
        let art;
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if !is_editable(v.status) {
                return Err(AppError::Conflict(
                    "Version cannot be edited in the current status".into(),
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
            format!("Artifact “{}” added — version {}", art.title, label),
            &user,
            None,
        );
        Ok((StatusCode::CREATED, Json(art)))
    })
    .await
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
enum ArtifactLinkStatus {
    Ok,
    Broken,
    Unreachable,
    Timeout,
    Blocked,
}

impl From<LinkHealth> for ArtifactLinkStatus {
    fn from(value: LinkHealth) -> Self {
        match value {
            LinkHealth::Ok => Self::Ok,
            LinkHealth::Broken => Self::Broken,
            LinkHealth::Unreachable => Self::Unreachable,
            LinkHealth::Timeout => Self::Timeout,
            LinkHealth::Blocked => Self::Blocked,
        }
    }
}

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactLinkCheck {
    artifact_id: Uuid,
    status: ArtifactLinkStatus,
    #[schema(required = true)]
    http_code: Option<u16>,
}

/// Check whether version artifact links are reachable (on request). Owner/staff/delegate only, to
/// limit the SSRF surface to trusted users. The result is not persisted (first iteration); it is
/// returned to the caller.
#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions/{version_id}/artifacts/check", tag = "artifacts",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    responses((status = 200, body = [ArtifactLinkCheck]), (status = 401), (status = 403), (status = 404))
)]
pub async fn check_links(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<ArtifactLinkCheck>>> {
    if !svod_kernel::linkcheck::enabled(&cx.platform) {
        return Err(AppError::Forbidden); // feature disabled (`DISABLE_LINK_CHECK`)
    }
    let (obj, access) = load_visible_object(&cx, id, &user).await?;
    if !access.can_read_working() {
        return Err(AppError::Forbidden);
    }
    let v = obj
        .version(vid)
        .filter(|v| access.can_read_version(&obj, &user, v))
        .ok_or(AppError::NotFound)?;

    let mut out = Vec::new();
    for a in v
        .artifacts
        .iter()
        .filter(|a| access.can_read_artifact(&user, a))
    {
        let Some(checker) = cx.platform.get::<dyn svod_kernel::linkcheck::LinkChecker>() else {
            return Err(AppError::NotFound);
        };
        let chk = checker.check_url(&a.url).await;
        out.push(ArtifactLinkCheck {
            artifact_id: a.id,
            status: chk.status.into(),
            http_code: chk.http_code,
        });
    }
    Ok(Json(out))
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}/versions/{version_id}/artifacts/{artifact_id}", tag = "artifacts",
    description = "Delete a version artifact.",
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
    mutate_with_access(&cx, id, &user, |obj, access| {
        let (label, title);
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if !is_editable(v.status) {
                return Err(AppError::Conflict(
                    "Version cannot be edited in the current status".into(),
                ));
            }
            let pos = v
                .artifacts
                .iter()
                .position(|a| a.id == aid && access.can_read_artifact(&user, a))
                .ok_or(AppError::NotFound)?;
            title = v.artifacts[pos].title.clone();
            v.artifacts.remove(pos);
            label = v.version_label.clone();
        }
        push_audit(
            obj,
            format!("Artifact “{}” deleted — version {}", title, label),
            &user,
            None,
        );
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}
