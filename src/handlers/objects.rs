//! Handlers for tracked object records.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use uuid::Uuid;

use super::{
    VersionOutput, load_visible_object, mutate, mutate_with_access, push_audit, today,
    view_for_user,
};
use crate::access::ObjectAccess;
use crate::dto::{
    CatalogListQuery, CatalogPage, CreateObjectRequest, ListQuery, ObjectDetail, ObjectSummary,
    UpdateObjectRequest,
};
use crate::store::{
    CardVersion, ObjectList, ObjectType, OperationalStatus, RegistryObject, VersionStatus,
    Visibility,
};
use svod_kernel::domain::models::{self};
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

#[utoipa::path(
    get, path = "/api/v1/objects", tag = "objects",
    description = "Object catalog: filters (type, status, publication) and search; visibility depends on role.",
    params(ListQuery),
    responses(
        (status = 200, body = [ObjectSummary]),
        (status = 400, description = "Invalid filter", body = String, content_type = "text/plain"),
        (status = 401)
    )
)]
pub async fn list_objects(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Vec<ObjectSummary>>> {
    let page = cx
        .objects
        .list_summaries(&user, &cx.schema, ObjectList::Legacy(&q))
        .await?;
    Ok(Json(page.items))
}

#[utoipa::path(
    get, path = "/api/v1/catalog/objects", tag = "objects",
    description = "Catalog with search, filters, and pagination. Pass `export=true` to export all matches.",
    params(CatalogListQuery),
    responses(
        (status = 200, body = CatalogPage),
        (status = 400, description = "Invalid filter", body = String, content_type = "text/plain"),
        (status = 401)
    )
)]
pub async fn list_catalog_objects(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Query(q): Query<CatalogListQuery>,
) -> ApiResult<Json<CatalogPage>> {
    let page = cx
        .objects
        .list_summaries(&user, &cx.schema, ObjectList::Catalog(&q))
        .await?;
    Ok(Json(page))
}

/// An object code has the form `PREFIX-YYYY-NNN`. The schema defines the prefix; for a resource, it
/// is `RES`. The sequence number is one greater than the highest existing code with the same prefix
/// and year. Clients cannot provide or change the code.
async fn generate_object_code(
    cx: &CatalogCtx,
    object_type: &ObjectType,
    year: i16,
) -> ApiResult<String> {
    let prefix = cx
        .schema
        .object_type(object_type.id())
        .map(|t| t.code_prefix)
        .unwrap_or("OBJ");
    let head = format!("{prefix}-{year}-");
    let next = cx
        .objects
        .codes_with_prefix(&head)
        .await?
        .iter()
        .filter_map(|c| c.strip_prefix(&head))
        .filter_map(|tail| tail.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    Ok(format!("{head}{next:03}"))
}

#[utoipa::path(
    post, path = "/api/v1/objects", tag = "objects",
    description = "Create a tracked object (author/admin).",
    request_body = CreateObjectRequest,
    responses(
        (status = 201, body = RegistryObject),
        (status = 400, description = "Invalid JSON or object fields",
            content((String = "text/plain"), (svod_kernel::error::ErrorBody = "application/json"))),
        (status = 401), (status = 403), (status = 409)
    )
)]
pub async fn create_object(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Json(req): Json<CreateObjectRequest>,
) -> ApiResult<(StatusCode, Json<RegistryObject>)> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    if req.name.trim().is_empty() {
        return Err(AppError::BadRequest("Name is required".into()));
    }
    // Object type—a string from the application schema (previously enforced by an enum in the DTO).
    if cx.schema.object_type(req.object_type.id()).is_none() {
        let known: Vec<&str> = cx.schema.object_types.iter().map(|t| t.id).collect();
        return Err(AppError::BadRequest(format!(
            "Unknown object type “{}” (allowed: {})",
            req.object_type.id(),
            known.join(", ")
        )));
    }
    let now = today();
    let code = generate_object_code(&cx, &req.object_type, now.year()).await?;
    let mut obj = RegistryObject {
        id: Uuid::new_v4(),
        code,
        object_type: req.object_type,
        name: req.name,
        department: req.department,
        campus: req.campus.filter(|s| !s.trim().is_empty()),
        owner: if req.owner.trim().is_empty() {
            user.name.clone()
        } else {
            req.owner.clone()
        },
        operational_status: OperationalStatus::Planned,
        visibility: Visibility::AuthorAdminOnly,
        short_description: req.short_description,
        bilingual: false,
        translations: Default::default(),
        current_published_version_id: None,
        created_at: now,
        updated_at: now,
        archived_at: None,
        versions: vec![{
            let mut v = CardVersion {
                id: Uuid::new_v4(),
                version_label: "0.1".into(),
                status: VersionStatus::Draft,
                visibility: Visibility::AuthorAdminOnly,
                created_by: user.sub.clone(),
                created_at: now,
                ..Default::default()
            };
            // If the schema contains `businessOwner`, populate it with the object owner.
            if !req.owner.trim().is_empty() && cx.schema.field("businessOwner").is_some() {
                v.set_field(
                    "businessOwner",
                    serde_json::Value::String(req.owner.clone()),
                );
            }
            v
        }],
        audit: vec![],
    };
    push_audit(&mut obj, "Create object".into(), &user, None);
    cx.objects.insert(obj.clone()).await?;
    if let Err(error) = crate::OBJECT_CREATED
        .emit(
            &cx.platform,
            Some(obj.id.to_string()),
            serde_json::json!({"objectId": obj.id}),
        )
        .await
    {
        tracing::error!(%error, "Failed to publish object.created");
    }
    svod_kernel::events::publish(
        &cx.platform,
        svod_kernel::events::Event::broadcast(
            "object.created",
            obj.id,
            obj.code.clone(),
            format!("Object {} created", obj.code),
            user.name.clone(),
            super::now_str(),
        ),
    );
    Ok((StatusCode::CREATED, Json(obj)))
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}", tag = "objects",
    description = "Object record with versions and artifacts (visibility applied).",
    params(("id" = Uuid, Path,)),
    responses((status = 200, body = ObjectDetail), (status = 401), (status = 403), (status = 404))
)]
pub async fn get_object(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<ObjectDetail>> {
    let (obj, access) = load_visible_object(&cx, id, &user).await?;
    let mut object = view_for_user(obj, &user, &cx, access);
    super::resolve_names(&mut object, &cx.platform).await;
    Ok(Json(ObjectDetail {
        object,
        delegated_access: access == ObjectAccess::Delegated,
    }))
}

#[utoipa::path(
    patch, path = "/api/v1/objects/{id}", tag = "objects",
    description = "Update object fields; only an admin can change the operational status.",
    params(("id" = Uuid, Path,)),
    request_body = UpdateObjectRequest,
    responses(
        (status = 200, body = RegistryObject),
        (status = 400, description = "Invalid UUID, JSON, or object fields",
            content((String = "text/plain"), (svod_kernel::error::ErrorBody = "application/json"))),
        (status = 401), (status = 403), (status = 404)
    )
)]
pub async fn update_object(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateObjectRequest>,
) -> ApiResult<Json<RegistryObject>> {
    if !user.can(crate::caps::CREATE) {
        return Err(AppError::Forbidden);
    }
    if req.operational_status.is_some() && !user.can(svod_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    mutate_with_access(&cx, id, &user, |obj, access| {
        if access == ObjectAccess::Delegated
            && (req.owner.as_ref().is_some_and(|owner| owner != &obj.owner)
                || req
                    .visibility
                    .is_some_and(|visibility| visibility != obj.visibility))
        {
            return Err(AppError::Forbidden);
        }
        if let Some(v) = req.name {
            obj.name = v;
        }
        if let Some(v) = req.department {
            obj.department = v;
        }
        if let Some(v) = req.campus {
            obj.campus = (!v.trim().is_empty()).then_some(v);
        }
        if let Some(v) = req.owner {
            obj.owner = v;
        }
        if let Some(v) = req.short_description {
            obj.short_description = v;
        }
        // Bilingual support: apply the flag and merge object field translations.
        if let Some(v) = req.bilingual {
            obj.bilingual = v;
        }
        if let Some(tr) = req.translations {
            models::merge_translations(&mut obj.translations, tr);
        }
        // For a bilingual object record, every populated field must have an English version.
        if obj.bilingual {
            let pairs = [
                ("name", obj.name.as_str()),
                ("shortDescription", obj.short_description.as_str()),
            ];
            let miss = models::missing_en_translations(&pairs, &obj.translations, "en");
            if !miss.is_empty() {
                return Err(AppError::BadRequest(format!(
                    "For a bilingual record, fill in the English versions of these fields: {}",
                    miss.join(", ")
                )));
            }
        }
        if let Some(v) = req.visibility
            && access == ObjectAccess::Full
        {
            let from = obj.visibility;
            obj.visibility = v;
            // Readers' access depends on the published version's visibility, not this default.
            let mut touched = Vec::new();
            for ver in obj.versions.iter_mut() {
                if ver.status == VersionStatus::Published && ver.visibility != v {
                    ver.visibility = v;
                    touched.push(ver.version_label.clone());
                }
            }
            if from != v || !touched.is_empty() {
                let detail = if touched.is_empty() {
                    format!("{} → {}", from.label(), v.label())
                } else {
                    format!(
                        "{} → {}; published versions: {}",
                        from.label(),
                        v.label(),
                        touched.join(", ")
                    )
                };
                push_audit(obj, "Change visibility".into(), &user, Some(detail));
            }
        }
        if let Some(v) = req.operational_status {
            let from = obj.operational_status;
            obj.operational_status = v;
            push_audit(
                obj,
                "Change object operational status".into(),
                &user,
                Some(format!("{} → {}", from.label(), v.label())),
            );
        } else {
            push_audit(obj, "Change object record".into(), &user, None);
        }
        Ok(Json(view_for_user(obj.clone(), &user, &cx, access)))
    })
    .await
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/archive", tag = "objects",
    description = "Archive an object: remove it from the catalog (reversible). Administrator only.",
    params(("id" = Uuid, Path, description = "Object ID")),
    responses((status = 200, body = RegistryObject), (status = 403), (status = 404))
)]
pub async fn archive_object(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RegistryObject>> {
    if !user.can(svod_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    let now = today();
    mutate(&cx, id, |obj| {
        if obj.archived_at.is_none() {
            obj.archived_at = Some(now);
            push_audit(obj, "Archive object".into(), &user, None);
        }
        Ok(Json(VersionOutput::for_context(&cx).object(obj)))
    })
    .await
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/unarchive", tag = "objects",
    description = "Restore an object from the archive (return it to the catalog). Administrator only.",
    params(("id" = Uuid, Path, description = "Object ID")),
    responses((status = 200, body = RegistryObject), (status = 403), (status = 404))
)]
pub async fn unarchive_object(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RegistryObject>> {
    if !user.can(svod_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    mutate(&cx, id, |obj| {
        if obj.archived_at.is_some() {
            obj.archived_at = None;
            push_audit(obj, "Restore object from archive".into(), &user, None);
        }
        Ok(Json(VersionOutput::for_context(&cx).object(obj)))
    })
    .await
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}", tag = "objects",
    description = "Permanently delete an object with all its versions, artifacts, and audit history (irreversible). Administrator only.",
    params(("id" = Uuid, Path, description = "Object ID")),
    responses((status = 204), (status = 403), (status = 404))
)]
pub async fn delete_object(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    if !user.can(svod_kernel::authz::caps::ADMIN) {
        return Err(AppError::Forbidden);
    }
    if cx.objects.delete_object(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::NotFound)
    }
}
