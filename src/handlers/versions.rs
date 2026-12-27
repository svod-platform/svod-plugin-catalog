//! Handlers for object versions and lifecycle transitions.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::{
    VersionOutput, load_visible_object, mutate, mutate_with_access, next_label, push_audit,
    push_version_audit, today,
};
use crate::access::{self, ObjectAccess};
use crate::dto::{ActionRequest, UpdateVersionRequest};
use crate::lifecycle::{self, VersionAction, is_editable};
use crate::store::{CardVersion, NoteState, ReviewNote, VersionStatus};
use svod_kernel::domain::schema::{FieldDescriptor, FieldKind};
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

/// Version creation parameter: `?major=true` for a major bump (breaking changes); otherwise,
/// increment the minor version.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct NewVersionQuery {
    #[serde(default)]
    pub major: bool,
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions", tag = "versions",
    description = "Create a new version (changes to a published version must go through a new version).",
    params(("id" = Uuid, Path,), NewVersionQuery),
    responses(
        (status = 201, body = CardVersion),
        (status = 400, description = "Invalid UUID or major parameter", body = String, content_type = "text/plain"),
        (status = 401), (status = 403), (status = 404)
    )
)]
pub async fn create_version(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Query(q): Query<NewVersionQuery>,
) -> ApiResult<(StatusCode, Json<CardVersion>)> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    mutate(&cx, id, |obj| {
        // Creating a version confers ownership, which a personal grant does not allow.
        if !access::full_access(obj, &user, &cx.schema) {
            return Err(AppError::Forbidden);
        }
        let base = obj
            .published_version()
            .or_else(|| obj.versions.last())
            .ok_or(AppError::NotFound)?;
        let base_label = base.version_label.clone();
        let now = today();
        let mut v = base.clone();
        v.id = Uuid::new_v4();
        v.version_label = next_label(&obj.versions, q.major);
        v.status = VersionStatus::Draft;
        v.based_on_version_id = Some(base.id);
        v.created_by = user.sub.clone();
        v.created_at = now;
        v.published_at = None;
        v.archived_at = None;
        v.notes.clear();
        if cx.extension_enabled::<crate::CatalogArtifactsPlugin>() {
            for a in &mut v.artifacts {
                a.id = Uuid::new_v4();
            }
        } else {
            v.artifacts.clear();
        }
        let label = v.version_label.clone();
        obj.versions.push(v.clone());
        push_audit(
            obj,
            format!("Create version {}", label),
            &user,
            Some(format!("based on {base_label}")),
        );
        Ok((StatusCode::CREATED, Json(v)))
    })
    .await
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}/versions/{version_id}", tag = "versions",
    description = "Delete a draft version.",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    responses((status = 204), (status = 401), (status = 403), (status = 404), (status = 409))
)]
pub async fn delete_version(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    mutate(&cx, id, |obj| {
        let v = obj.version(vid).ok_or(AppError::NotFound)?;
        // Only the version author or an administrator.
        if !user.can(svod_kernel::authz::caps::ADMIN) && v.created_by != user.sub {
            return Err(AppError::Forbidden);
        }
        // Only work-in-progress versions can be deleted: draft / changes requested. Published and
        // archived versions preserve history; versions under review are with the moderator.
        if !matches!(v.status, VersionStatus::Draft | VersionStatus::NeedsRework) {
            return Err(AppError::Conflict(
                "Only versions with “draft” or “changes requested” status can be deleted".into(),
            ));
        }
        if obj.versions.len() <= 1 {
            return Err(AppError::Conflict(
                "Cannot delete the object's only version".into(),
            ));
        }
        let label = v.version_label.clone();
        obj.versions.retain(|x| x.id != vid);
        push_audit(obj, format!("Delete version {}", label), &user, None);
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}/versions/{version_id}", tag = "versions",
    description = "Version details and artifacts (artifacts filtered by visibility).",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    responses((status = 200, body = CardVersion), (status = 401), (status = 403), (status = 404))
)]
pub async fn get_version(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<CardVersion>> {
    let (mut obj, access) = load_visible_object(&cx, id, &user).await?;
    let i = obj
        .versions
        .iter()
        .position(|v| v.id == vid && access.can_read_version(&obj, &user, v))
        .ok_or(AppError::NotFound)?;
    let mut v = obj.versions.swap_remove(i);
    VersionOutput::for_context(&cx).redact_for_user(&mut v, &user, access);
    Ok(Json(v))
}

#[utoipa::path(
    patch, path = "/api/v1/objects/{id}/versions/{version_id}", tag = "versions",
    description = "Edit a version (only in “draft” / “changes requested” status).",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    request_body = UpdateVersionRequest,
    responses(
        (status = 200, body = CardVersion),
        (status = 400, description = "Invalid UUID, JSON, or version fields",
            content((String = "text/plain"), (svod_kernel::error::ErrorBody = "application/json"))),
        (status = 401), (status = 403), (status = 404), (status = 409)
    )
)]
pub async fn update_version(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
    Json(req): Json<UpdateVersionRequest>,
) -> ApiResult<Json<CardVersion>> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    mutate_with_access(&cx, id, &user, |obj, access| {
        let label;
        // Capture the state before editing. After applying the change, there is nothing left to
        // compare against, and storing a full copy of the version just for this is unnecessary.
        let mut changes: Vec<crate::audit_diff::FieldChange> = Vec::new();
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if !is_editable(v.status) {
                return Err(AppError::Conflict(
                    "A version can only be edited with “draft” or “changes requested” status"
                        .into(),
                ));
            }
            // Product fields are patched generically according to the schema: the DTO does not
            // enumerate them, keys unknown to the schema are rejected, and the value type is
            // checked against `kind` (previously, DTO field types guaranteed this).
            {
                let sc = &cx.schema;
                for (name, val) in &req.data {
                    let Some(fd) = sc.field(name) else {
                        return Err(AppError::BadRequest(format!("Unknown field “{name}”")));
                    };
                    if !valid_field_value(fd, val) {
                        return Err(AppError::BadRequest(format!(
                            "Invalid value for field “{}”",
                            fd.display_label()
                        )));
                    }
                    let before = v.get_field(name);
                    if &before != val {
                        if fd.owner && access == ObjectAccess::Delegated {
                            return Err(AppError::Forbidden);
                        }
                        changes.push(crate::audit_diff::FieldChange {
                            label: fd.display_label().to_string(),
                            before: crate::audit_diff::value_str(&before),
                            after: crate::audit_diff::value_str(val),
                        });
                    }
                    v.set_field(name, val.clone());
                }
            }
            if let Some(tr) = req.translations {
                // Changes to translations must appear in the audit log even when the base value
                // stays the same.
                for (locale, field, before, after) in
                    crate::audit_diff::translation_changes(&v.translations, &tr)
                {
                    let label = cx
                        .schema
                        .field(&field)
                        .map(|f| f.display_label().to_string())
                        .unwrap_or(field);
                    // English is currently the only alternative locale; for any other locale,
                    // showing the code is more honest than guessing.
                    let lang = if locale == "en" { "English" } else { &locale };
                    changes.push(crate::audit_diff::FieldChange {
                        label: format!("{label} ({lang})"),
                        before: crate::audit_diff::value_str(&serde_json::Value::String(before)),
                        after: crate::audit_diff::value_str(&serde_json::Value::String(after)),
                    });
                }
                svod_kernel::domain::models::merge_translations(&mut v.translations, tr);
            }
            if let Some(x) = req.visibility
                && v.visibility != x
            {
                if access == ObjectAccess::Delegated {
                    return Err(AppError::Forbidden);
                }
                changes.push(crate::audit_diff::FieldChange {
                    label: "Version visibility".into(),
                    before: v.visibility.label().into(),
                    after: x.label().into(),
                });
                v.visibility = x;
            }
            label = v.version_label.clone();
        }
        push_version_audit(
            obj,
            format!("Edit version {}", label),
            &user,
            crate::audit_diff::render(&changes),
            Some(vid),
        );
        let mut version = obj.version(vid).ok_or(AppError::NotFound)?.clone();
        VersionOutput::for_context(&cx).redact_for_user(&mut version, &user, access);
        Ok(Json(version))
    })
    .await
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions/{version_id}/actions", tag = "versions",
    description = "Version lifecycle transition (submit/approve/publish/…); permissions and validation are enforced on the server.",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    request_body = ActionRequest,
    responses(
        (status = 200, body = CardVersion),
        (status = 401), (status = 403), (status = 404), (status = 409),
        (status = 422, description = "Required fields are missing", body = svod_kernel::error::ErrorBody)
    )
)]
pub async fn version_action(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path((id, vid)): Path<(Uuid, Uuid)>,
    Json(req): Json<ActionRequest>,
) -> ApiResult<Json<CardVersion>> {
    if !cx.extension_enabled::<crate::CatalogModerationPlugin>() {
        return Err(AppError::NotFound);
    }
    let output = VersionOutput::for_context(&cx);
    let action = req.action;
    let s = lifecycle::spec(action);
    let (version, ev) = mutate_with_access(&cx, id, &user, |obj, access| {
        let otype = obj.object_type.clone();
        let bilingual = obj.bilingual;
        // Capture the previous status for the audit entry without exposing hidden versions.
        let from_status = obj
            .version(vid)
            .filter(|v| access.can_read_version(obj, &user, v))
            .ok_or(AppError::NotFound)?
            .status;
        // 1. Validate the transition before mutating.
        {
            let v = obj.version(vid).ok_or(AppError::NotFound)?;
            if !s.from.contains(&v.status) {
                return Err(AppError::Conflict(
                    "Invalid transition for the current version status".into(),
                ));
            }
            if !s.caps.iter().any(|c| user.can(c)) {
                return Err(AppError::Forbidden);
            }
            if action == VersionAction::Restore && v.published_at.is_none() {
                return Err(AppError::Conflict(
                    "Only a previously published version can be restored to published status"
                        .into(),
                ));
            }
            if s.requires_validation {
                let sc = &cx.schema;
                let miss = lifecycle::missing_required_fields(sc, otype, bilingual, v);
                if !miss.is_empty() {
                    return Err(AppError::Validation(miss));
                }
            }
        }
        // Save the reason for returning the version even without extended comments.
        let mut detail = format!("{} → {}", from_status.label(), s.to.label());
        if s.requires_note {
            let note = req
                .note
                .as_ref()
                .filter(|n| !n.body.trim().is_empty())
                .ok_or_else(|| {
                    AppError::BadRequest("A comment is required to send back for revision".into())
                })?;
            if output.notes {
                let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
                v.notes.push(ReviewNote {
                    id: Uuid::new_v4(),
                    section: note.section.clone(),
                    field: None,
                    body: note.body.clone(),
                    state: NoteState::Open,
                    created_by: user.sub.clone(),
                    created_at: super::now_str(),
                });
            } else {
                detail.push_str(": ");
                detail.push_str(&note.body);
            }
        }
        // 3. Object-level side effects of publishing/unpublishing
        let now = today();
        // Restoring from the archive republishes the same version, so it has the same side effects
        // as publishing: the previously published version is archived, and the object's pointer is
        // moved. Otherwise, the object would have no published version and would be invisible,
        // despite the action being called “Restore from archive.”
        if matches!(action, VersionAction::Publish | VersionAction::Restore) {
            if let Some(prev) = obj.current_published_version_id
                && prev != vid
                && let Some(pv) = obj.version_mut(prev)
            {
                pv.status = VersionStatus::Archived;
                pv.archived_at = Some(now);
            }
            obj.current_published_version_id = Some(vid);
        }
        if action == VersionAction::Unpublish && obj.current_published_version_id == Some(vid) {
            obj.current_published_version_id = None;
        }
        // 4. Apply the status to the version
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if action == VersionAction::Publish {
                v.published_at = Some(now);
            }
            if s.to == VersionStatus::Archived {
                v.archived_at = Some(now);
            }
            // Restoring from the archive clears the archive marker. Otherwise, the version would be
            // both published and archived, and its archive date would still be the date it was
            // unpublished. Leave the first publication date unchanged; it records when the object
            // record was first released.
            if action == VersionAction::Restore {
                v.archived_at = None;
            }
            v.status = s.to;
        }
        // 5. Audit + event (live updates) with per-user addressing
        let mut version = obj.version(vid).ok_or(AppError::NotFound)?.clone();
        output.redact_for_user(&mut version, &user, access);
        let audit_action = format!("{} — version {}", s.label, version.version_label);
        if s.requires_note && !output.notes {
            push_version_audit(obj, audit_action, &user, Some(detail), Some(vid));
        } else {
            push_audit(obj, audit_action, &user, Some(detail));
        }

        // object authors (for notifications about status changes to their records)
        let mut authors: Vec<String> = obj.versions.iter().map(|v| v.created_by.clone()).collect();
        authors.sort();
        authors.dedup();
        // The code in parentheses identifies the object even when names match.
        let title = if obj.name.trim().is_empty() {
            obj.code.clone()
        } else {
            format!("«{}» ({})", obj.name.trim(), obj.code)
        };
        let (audience_roles, audience_users, message) = match action {
            VersionAction::Submit => (
                vec!["moderator".to_string(), "admin".to_string()],
                vec![],
                format!("New version for review: {title}"),
            ),
            VersionAction::Return => (vec![], authors, format!("{title} returned for revision")),
            VersionAction::Approve => (vec![], authors, format!("{title} approved")),
            VersionAction::Publish => (vec![], authors, format!("{title} published")),
            VersionAction::Unpublish => (vec![], authors, format!("{title} unpublished")),
            _ => (vec![], vec![], format!("{title} — {}", s.label)),
        };
        let ev = svod_kernel::events::Event {
            event_id: uuid::Uuid::new_v4(),
            origin: None,
            kind: "version.status".into(),
            object_id: obj.id,
            version_id: Some(vid),
            code: obj.code.clone(),
            message,
            actor: user.name.clone(),
            occurred_at: super::now_str(),
            audience_roles,
            audience_users,
            // Core anchor 0.1.3 (“what exactly happened inside the object”): the catalog has no
            // nested entities, so the event already identifies the version.
            anchor: None,
        };
        Ok((version, ev))
    })
    .await?;

    // Persist personal notifications (bell history), then publish the event to the live updates
    // bus. Order matters: the history entry must not miss the event, so persist before broadcast.
    // Materialization happens behind the core boundary (`events::notify`): the product registers
    // the implementation (recipients/email).
    svod_kernel::events::notify(&cx.platform, &ev, &user.sub).await;
    svod_kernel::events::publish(&cx.platform, ev);
    Ok(Json(version))
}

fn valid_field_value(field: &FieldDescriptor, value: &Value) -> bool {
    match field.kind {
        FieldKind::Bool => value.is_boolean(),
        FieldKind::List => value
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_string)),
        FieldKind::Enum => field
            .enum_options
            .as_ref()
            .is_some_and(|options| value.as_str().is_some_and(|item| options.contains(&item))),
        _ => value.is_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn object_code_lists_reject_non_string_elements() {
        let field = FieldDescriptor::new("relatedObjects", FieldKind::List, "data").refs_objects();
        assert!(valid_field_value(&field, &json!(["RES-2024-001"])));
        assert!(valid_field_value(&field, &json!([])));
        assert!(!valid_field_value(&field, &json!(["RES-2024-001", 2])));
    }
}
