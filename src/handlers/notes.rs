//! Обработчики замечаний по версии.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use uuid::Uuid;

use super::{mutate, mutate_with_access, now_str, push_audit};
use crate::dto::CreateNoteRequest;
use crate::store::{NoteState, ReviewNote};
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions/{version_id}/notes", tag = "notes",
    description = "Добавить замечание к версии (moderator/admin).",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    request_body = CreateNoteRequest,
    responses((status = 201, body = ReviewNote), (status = 401), (status = 403), (status = 404))
)]
pub async fn add_note(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
    Json(req): Json<CreateNoteRequest>,
) -> ApiResult<(StatusCode, Json<ReviewNote>)> {
    if !user.can(crate::caps::MODERATE) {
        return Err(AppError::Forbidden);
    }
    if req.body.trim().is_empty() {
        return Err(AppError::BadRequest("Текст замечания обязателен".into()));
    }
    mutate(&cx, id, |obj| {
        let (note, label);
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            let n = ReviewNote {
                id: Uuid::new_v4(),
                section: req.section,
                field: None,
                body: req.body,
                state: NoteState::Open,
                created_by: user.sub.clone(),
                created_at: now_str(),
            };
            v.notes.push(n.clone());
            note = n;
            label = v.version_label.clone();
        }
        push_audit(
            obj,
            format!("Добавлено замечание — версия {}", label),
            &user,
            None,
        );
        Ok((StatusCode::CREATED, Json(note)))
    })
    .await
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions/{version_id}/notes/{note_id}/resolve", tag = "notes",
    description = "Отметить замечание устранённым.",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,), ("note_id" = Uuid, Path,)),
    responses((status = 200, body = ReviewNote), (status = 401), (status = 403), (status = 404))
)]
pub async fn resolve_note(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid, nid)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<Json<ReviewNote>> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    mutate_with_access(&cx, id, &user, |obj, access| {
        obj.version(vid)
            .filter(|v| access.can_read_version(obj, &user, v))
            .ok_or(AppError::NotFound)?;
        let (note, label);
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            let n = v
                .notes
                .iter_mut()
                .find(|n| n.id == nid)
                .ok_or(AppError::NotFound)?;
            n.state = NoteState::Resolved;
            note = n.clone();
            label = v.version_label.clone();
        }
        push_audit(
            obj,
            format!("Замечание устранено — версия {}", label),
            &user,
            None,
        );
        Ok(Json(note))
    })
    .await
}
