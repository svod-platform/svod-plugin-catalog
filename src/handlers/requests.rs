//! Requests to change an object record.
//!
//! A published version is immutable, and not everyone can edit artifacts or visibility. Until
//! recently, there was no way to restore an archived object. In practice, this meant people saw
//! outdated records and had to find an administrator in a messaging app. No record of these
//! requests was kept—not for the requester, nor in the object's history.
//!
//! Here, a request becomes a record: who wants what, why, and what the moderator decided. The
//! decision is still applied through the usual action (create a new version, change visibility,
//! restore from the archive). A request does not replace the editor; it tracks the request.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use uuid::Uuid;

use super::{load_visible_object, push_version_audit};
use crate::access::ObjectAccess;
use crate::store::{ChangeRequest, ChangeRequestKind, ChangeRequestStatus};
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateRequestBody {
    pub kind: ChangeRequestKind,
    /// The version the request concerns (object visibility has no version).
    #[serde(default)]
    pub version_id: Option<Uuid>,
    /// Details: their structure depends on the request type; the moderator reviews them manually.
    #[serde(default)]
    pub payload: serde_json::Map<String, serde_json::Value>,
    pub reason: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DecisionBody {
    /// Approve or reject. Applying the decision is a separate action.
    pub approve: bool,
    #[serde(default)]
    pub note: Option<String>,
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/requests", tag = "requests",
    description = "Request a change to an object record (available to anyone who can see the object).",
    params(("id" = Uuid, Path,)),
    request_body = CreateRequestBody,
    responses((status = 201, body = ChangeRequest), (status = 400), (status = 401), (status = 403), (status = 404))
)]
pub async fn create_request(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Json(req): Json<CreateRequestBody>,
) -> ApiResult<(StatusCode, Json<ChangeRequest>)> {
    if user.is_guest() {
        return Err(AppError::Unauthorized);
    }
    let reason = req.reason.trim();
    // Without a reason, the moderator cannot decide, and the requester will not remember a month
    // later what they wanted.
    if reason.is_empty() {
        return Err(AppError::BadRequest(
            "Specify what needs to change and why".into(),
        ));
    }
    // Readers can report outdated information without permission to edit it.
    let (obj, access) = load_visible_object(&cx, id, &user).await?;
    if let Some(vid) = req.version_id
        && !obj
            .version(vid)
            .is_some_and(|v| access.can_read_version(&obj, &user, v))
    {
        return Err(AppError::NotFound);
    }

    let created = cx
        .requests
        .create_request(ChangeRequest {
            id: Uuid::new_v4(),
            object_id: id,
            version_id: req.version_id,
            kind: req.kind,
            payload: req.payload,
            reason: reason.to_string(),
            status: ChangeRequestStatus::Open,
            requested_by: user.sub.clone(),
            requested_at: super::now_str(),
            decided_by: None,
            decided_at: None,
            decision_note: None,
        })
        .await?;

    // The request is added to the object's history; otherwise, people would again have to search
    // through messages to find out “why was this changed?”
    super::mutate(&cx, id, |o| {
        push_version_audit(
            o,
            format!("Change request — {}", created.kind.label()),
            &user,
            Some(reason.to_string()),
            created.version_id,
        );
        Ok(())
    })
    .await?;

    let ev = svod_kernel::events::Event {
        event_id: uuid::Uuid::new_v4(),
        origin: None,
        kind: "request.created".into(),
        object_id: id,
        version_id: created.version_id,
        code: obj.code.clone(),
        message: format!(
            "Change request ({}): {}",
            created.kind.label(),
            title_of(&obj)
        ),
        actor: user.name.clone(),
        occurred_at: super::now_str(),
        audience_roles: vec!["moderator".into(), "admin".into()],
        audience_users: vec![],
        // Core anchor 0.1.3 (“what exactly happened inside the object”): the catalog has no nested
        // entities, so the event already identifies the version.
        anchor: None,
    };
    svod_kernel::events::publish(&cx.platform, ev);

    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}/requests", tag = "requests",
    description = "Requests for an object (newest first).",
    params(("id" = Uuid, Path,)),
    responses((status = 200, body = Vec<ChangeRequest>), (status = 401), (status = 403), (status = 404))
)]
pub async fn list_requests(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ChangeRequest>>> {
    let (obj, access) = load_visible_object(&cx, id, &user).await?;
    let all = cx.requests.list_requests(id).await?;
    // Other readers can see only their own requests for versions they can still read.
    Ok(Json(if access == ObjectAccess::Full {
        all
    } else {
        all.into_iter()
            .filter(|r| {
                r.requested_by == user.sub
                    && r.version_id.is_none_or(|id| {
                        obj.version(id)
                            .is_some_and(|v| access.can_read_version(&obj, &user, v))
                    })
            })
            .collect()
    }))
}

#[utoipa::path(
    get, path = "/api/v1/requests", tag = "requests",
    description = "Queue of open requests (moderator/administrator).",
    responses((status = 200, body = Vec<ChangeRequest>), (status = 401))
)]
pub async fn queue(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<ChangeRequest>>> {
    // An empty queue, not a denial: there is simply nothing to show here to someone who is not a
    // moderator, just as with the review queue.
    if !user.can(crate::caps::MODERATE) {
        return Ok(Json(vec![]));
    }
    Ok(Json(cx.requests.open_requests().await?))
}

#[utoipa::path(
    post, path = "/api/v1/requests/{request_id}/decision", tag = "requests",
    description = "Decide on a request: approve or reject (moderator/administrator).",
    params(("request_id" = Uuid, Path,)),
    request_body = DecisionBody,
    responses((status = 200, body = ChangeRequest), (status = 401), (status = 403), (status = 404), (status = 409))
)]
pub async fn decide(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(rid): Path<Uuid>,
    Json(body): Json<DecisionBody>,
) -> ApiResult<Json<ChangeRequest>> {
    if !user.can(crate::caps::MODERATE) {
        return Err(AppError::Forbidden);
    }
    let existing = cx
        .requests
        .get_request(rid)
        .await?
        .ok_or(AppError::NotFound)?;
    // A second decision on an already resolved request is a conflict, not a silent overwrite.
    // Otherwise, a second moderator could silently undo the first moderator's decision.
    if existing.status != ChangeRequestStatus::Open {
        return Err(AppError::Conflict(format!(
            "Request already processed: {}",
            existing.status.label()
        )));
    }
    let note = body
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // Rejecting a request without explanation is the worst possible response.
    if !body.approve && note.is_none() {
        return Err(AppError::BadRequest(
            "Provide a reason for rejection".into(),
        ));
    }
    let status = if body.approve {
        ChangeRequestStatus::Approved
    } else {
        ChangeRequestStatus::Rejected
    };
    let decided = cx
        .requests
        .decide_request(rid, status, &user.sub, note)
        .await?
        .ok_or(AppError::NotFound)?;

    let obj = cx.objects.get(decided.object_id).await?;
    if let Some(o) = &obj {
        let code = o.code.clone();
        super::mutate(&cx, decided.object_id, |x| {
            push_version_audit(
                x,
                format!("{} request — {}", status.label(), decided.kind.label()),
                &user,
                note.map(str::to_string),
                decided.version_id,
            );
            Ok(())
        })
        .await?;
        let ev = svod_kernel::events::Event {
            event_id: uuid::Uuid::new_v4(),
            origin: None,
            kind: "request.decided".into(),
            object_id: decided.object_id,
            version_id: decided.version_id,
            code,
            message: format!("{}: request {}", title_of(o), status.label().to_lowercase()),
            actor: user.name.clone(),
            occurred_at: super::now_str(),
            audience_roles: vec![],
            // Addressed to the requester: they are the only one waiting for this response.
            audience_users: vec![decided.requested_by.clone()],
            // Core anchor 0.1.3 (“what exactly happened inside the object”): the catalog has no
            // nested entities, so the event already identifies the version.
            anchor: None,
        };
        svod_kernel::events::publish(&cx.platform, ev);
    }
    Ok(Json(decided))
}

/// Object name and code for the notification.
fn title_of(o: &crate::store::RegistryObject) -> String {
    if o.name.trim().is_empty() {
        o.code.clone()
    } else {
        format!("«{}» ({})", o.name.trim(), o.code)
    }
}
