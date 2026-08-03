//! Обработчики карточек объектов учёта.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::Datelike;
use uuid::Uuid;

use super::{mutate, push_audit, today, view_for_user};
use crate::access;
use crate::dto::{CreateObjectRequest, ListQuery, ObjectSummary, UpdateObjectRequest};
use crate::store::{
    CardVersion, ObjectType, OperationalStatus, RegistryObject, VersionStatus, Visibility,
};
use svod_kernel::domain::models::{self};
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

#[utoipa::path(
    get, path = "/api/v1/objects", tag = "objects",
    description = "Каталог объектов: фильтры (тип, статус, публикация) и поиск; видимость по роли.",
    params(ListQuery),
    responses((status = 200, body = [ObjectSummary]), (status = 401))
)]
pub async fn list_objects(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Vec<ObjectSummary>>> {
    let all = cx.objects.list().await?;
    // Архивные объекты скрыты из каталога; показываем их только администратору,
    // и только когда он явно запросил (админ-раздел «Объекты»).
    let show_archived =
        q.include_archived == Some(true) && user.can(svod_kernel::authz::caps::ADMIN);
    let items = all
        .iter()
        .filter(|o| show_archived || o.archived_at.is_none())
        .filter(|o| access::object_visible(o, &user, &cx.schema))
        .filter(|o| q.object_type.as_ref().is_none_or(|t| &o.object_type == t))
        .filter(|o| q.status.is_none_or(|s| o.operational_status == s))
        .filter(|o| {
            q.published
                .is_none_or(|p| o.current_published_version_id.is_some() == p)
        })
        .filter(|o| match &q.q {
            None => true,
            Some(needle) => {
                let n = needle.to_lowercase();
                format!(
                    "{} {} {} {} {}",
                    o.name,
                    o.code,
                    o.owner,
                    o.department,
                    o.campus.as_deref().unwrap_or("")
                )
                .to_lowercase()
                .contains(&n)
            }
        })
        .map(|o| ObjectSummary::of(o, &cx.schema))
        .collect();
    Ok(Json(items))
}

/// Автогенерация человекочитаемого кода объекта: `ПРЕФИКС-ГГГГ-NNN`, где префикс
/// объявлен в схеме продукта (`SVC`/`MDL` у реестра ИИ, `ART`/`MON` у публикаций).
/// Порядковый номер — максимум среди существующих кодов того же префикса и года,
/// плюс один. Код не принимается от клиента и неизменяем.
async fn generate_object_code(
    cx: &CatalogCtx,
    object_type: &ObjectType,
    year: i32,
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
    description = "Создать объект учёта (author/admin).",
    request_body = CreateObjectRequest,
    responses((status = 201, body = RegistryObject), (status = 401), (status = 403), (status = 409))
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
        return Err(AppError::BadRequest("Наименование обязательно".into()));
    }
    // Тип объекта — строка из схемы продукта (раньше это гарантировал enum в DTO).
    if cx.schema.object_type(req.object_type.id()).is_none() {
        let known: Vec<&str> = cx.schema.object_types.iter().map(|t| t.id).collect();
        return Err(AppError::BadRequest(format!(
            "Неизвестный тип объекта «{}» (допустимые: {})",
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
            // Продуктовые поля пусты; бизнес-владельца преднаполняем владельцем
            // объекта (поле объявлено схемой продукта, ядро о нём не знает).
            if !req.owner.trim().is_empty() {
                v.set_field(
                    "businessOwner",
                    serde_json::Value::String(req.owner.clone()),
                );
            }
            v
        }],
        audit: vec![],
    };
    push_audit(&mut obj, "Создание объекта".into(), &user, None);
    cx.objects.insert(obj.clone()).await?;
    svod_kernel::events::publish(
        &cx.platform,
        svod_kernel::events::Event::broadcast(
            "object.created",
            obj.id,
            obj.code.clone(),
            format!("Создан объект {}", obj.code),
            user.name.clone(),
            super::now_str(),
        ),
    );
    Ok((StatusCode::CREATED, Json(obj)))
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}", tag = "objects",
    description = "Карточка объекта с версиями и артефактами (с учётом видимости).",
    params(("id" = Uuid, Path,)),
    responses((status = 200, body = RegistryObject), (status = 401), (status = 403), (status = 404))
)]
pub async fn get_object(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<RegistryObject>> {
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    if !access::object_visible(&obj, &user, &cx.schema) {
        return Err(AppError::Forbidden);
    }
    let mut view = view_for_user(&obj, &user, &cx.schema);
    super::resolve_names(&mut view, &cx.platform).await;
    Ok(Json(view))
}

#[utoipa::path(
    patch, path = "/api/v1/objects/{id}", tag = "objects",
    description = "Изменить поля объекта; смена эксплуатационного статуса — только admin.",
    params(("id" = Uuid, Path,)),
    request_body = UpdateObjectRequest,
    responses((status = 200, body = RegistryObject), (status = 401), (status = 403), (status = 404))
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
    let granted = super::delegated_users(&cx, id).await;
    mutate(&cx, id, |obj| {
        super::require_modify_access(obj, &user, &granted, &cx.schema)?;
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
        // Двуязычность: применяем флаг и сливаем переводы полей объекта.
        if let Some(v) = req.bilingual {
            obj.bilingual = v;
        }
        if let Some(tr) = req.translations {
            models::merge_translations(&mut obj.translations, tr);
        }
        // При двуязычной карточке английский вариант обязателен для каждого заполненного поля.
        if obj.bilingual {
            let pairs = [
                ("name", obj.name.as_str()),
                ("shortDescription", obj.short_description.as_str()),
            ];
            let miss = models::missing_en_translations(&pairs, &obj.translations, "en");
            if !miss.is_empty() {
                return Err(AppError::BadRequest(format!(
                    "При двуязычной карточке заполните английские варианты полей: {}",
                    miss.join(", ")
                )));
            }
        }
        if let Some(v) = req.visibility {
            let from = obj.visibility;
            obj.visibility = v;
            // Видимость объекта сама по себе доступа НЕ даёт: он считается по
            // опубликованной версии (`access::has_published_access`). Пока
            // менялось только поле объекта, администратор ставил «Для всех», у
            // остальных не менялось ничего, и никакого сообщения об этом не было.
            // Меняем то, что действительно решает.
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
                        "{} → {}; опубликованные версии: {}",
                        from.label(),
                        v.label(),
                        touched.join(", ")
                    )
                };
                push_audit(obj, "Изменение видимости".into(), &user, Some(detail));
            }
        }
        if let Some(v) = req.operational_status {
            let from = obj.operational_status;
            obj.operational_status = v;
            push_audit(
                obj,
                "Изменение эксплуатационного статуса объекта".into(),
                &user,
                Some(format!("{} → {}", from.label(), v.label())),
            );
        } else {
            push_audit(obj, "Изменение карточки объекта".into(), &user, None);
        }
        Ok(Json(obj.clone()))
    })
    .await
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/archive", tag = "objects",
    description = "Архивировать объект: убрать из каталога (обратимо). Только администратор.",
    params(("id" = Uuid, Path, description = "Идентификатор объекта")),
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
            push_audit(obj, "Архивирование объекта".into(), &user, None);
        }
        Ok(Json(obj.clone()))
    })
    .await
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/unarchive", tag = "objects",
    description = "Восстановить объект из архива (вернуть в каталог). Только администратор.",
    params(("id" = Uuid, Path, description = "Идентификатор объекта")),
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
            push_audit(obj, "Восстановление объекта из архива".into(), &user, None);
        }
        Ok(Json(obj.clone()))
    })
    .await
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}", tag = "objects",
    description = "Полное удаление объекта со всеми версиями/артефактами/аудитом (необратимо). Только администратор.",
    params(("id" = Uuid, Path, description = "Идентификатор объекта")),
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
