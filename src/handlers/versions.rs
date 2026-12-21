//! Обработчики версий карточек и переходов жизненного цикла.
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

/// Параметр создания версии: `?major=true` — мажорный бамп (несовместимые
/// изменения), иначе минорный инкремент.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[serde(rename_all = "camelCase")]
pub struct NewVersionQuery {
    #[serde(default)]
    pub major: bool,
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/versions", tag = "versions",
    description = "Создать новую версию (правки опубликованного — только через новую версию).",
    params(("id" = Uuid, Path,), NewVersionQuery),
    responses((status = 201, body = CardVersion), (status = 401), (status = 403), (status = 404))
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
        // Автор новой версии получает права владельца, которых персональный грант не даёт.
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
            format!("Создание версии {}", label),
            &user,
            Some(format!("на основе {base_label}")),
        );
        Ok((StatusCode::CREATED, Json(v)))
    })
    .await
}

#[utoipa::path(
    delete, path = "/api/v1/objects/{id}/versions/{version_id}", tag = "versions",
    description = "Удалить версию-черновик.",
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
        // Только автор версии или администратор.
        if !user.can(svod_kernel::authz::caps::ADMIN) && v.created_by != user.sub {
            return Err(AppError::Forbidden);
        }
        // Удалять можно только рабочие версии — черновик / на доработку
        // (опубликованные и архивные хранят историю, на проверке — у модератора).
        if !matches!(v.status, VersionStatus::Draft | VersionStatus::NeedsRework) {
            return Err(AppError::Conflict(
                "Удалять можно только версии в статусе «черновик» или «на доработку»".into(),
            ));
        }
        if obj.versions.len() <= 1 {
            return Err(AppError::Conflict(
                "Нельзя удалить единственную версию объекта".into(),
            ));
        }
        let label = v.version_label.clone();
        obj.versions.retain(|x| x.id != vid);
        push_audit(obj, format!("Удаление версии {}", label), &user, None);
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}/versions/{version_id}", tag = "versions",
    description = "Версия со сведениями и артефактами (фильтр артефактов по видимости).",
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
    description = "Править версию (только в статусах «черновик»/«на доработку»).",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    request_body = UpdateVersionRequest,
    responses((status = 200, body = CardVersion), (status = 401), (status = 403), (status = 404), (status = 409))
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
        // Что было до правки — снимаем ДО применения: сравнивать после уже не с
        // чем, а хранить полную копию версии ради этого незачем.
        let mut changes: Vec<crate::audit_diff::FieldChange> = Vec::new();
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if !is_editable(v.status) {
                return Err(AppError::Conflict(
                    "Версию можно редактировать только в статусах «черновик» или «на доработку»"
                        .into(),
                ));
            }
            // Продуктовые поля патчатся обобщённо по схеме: DTO их не перечисляет,
            // неизвестные схеме ключи отвергаются, а тип значения сверяется с kind
            // (раньше это гарантировали типы полей DTO).
            {
                let sc = &cx.schema;
                for (name, val) in &req.data {
                    let Some(fd) = sc.field(name) else {
                        return Err(AppError::BadRequest(format!("Неизвестное поле «{name}»")));
                    };
                    if !valid_field_value(fd, val) {
                        return Err(AppError::BadRequest(format!(
                            "Недопустимое значение поля «{}»",
                            fd.label_ru
                        )));
                    }
                    let before = v.get_field(name);
                    if &before != val {
                        if fd.owner && access == ObjectAccess::Delegated {
                            return Err(AppError::Forbidden);
                        }
                        changes.push(crate::audit_diff::FieldChange {
                            label: fd.label_ru.to_string(),
                            before: crate::audit_diff::value_str(&before),
                            after: crate::audit_diff::value_str(val),
                        });
                    }
                    v.set_field(name, val.clone());
                }
            }
            if let Some(tr) = req.translations {
                // Перевод — такое же содержимое карточки: читатель английской
                // версии видит его вместо русского текста, и правка одного
                // перевода в журнале обязана быть видна.
                for (locale, field, before, after) in
                    crate::audit_diff::translation_changes(&v.translations, &tr)
                {
                    let label = cx
                        .schema
                        .field(&field)
                        .map(|f| f.label_ru.to_string())
                        .unwrap_or(field);
                    // Единственная альтернативная локаль сейчас — английская;
                    // для любой другой честнее показать код, чем угадывать.
                    let lang = if locale == "en" {
                        "английский"
                    } else {
                        &locale
                    };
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
                    label: "Видимость версии".into(),
                    before: v.visibility.label().into(),
                    after: x.label().into(),
                });
                v.visibility = x;
            }
            label = v.version_label.clone();
        }
        push_version_audit(
            obj,
            format!("Изменение версии {}", label),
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
    description = "Переход жизненного цикла версии (submit/approve/publish/…); права и валидация — на сервере.",
    params(("id" = Uuid, Path,), ("version_id" = Uuid, Path,)),
    request_body = ActionRequest,
    responses(
        (status = 200, body = CardVersion),
        (status = 401), (status = 403), (status = 404), (status = 409),
        (status = 422, description = "Не заполнены обязательные поля", body = svod_kernel::error::ErrorBody)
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
        // Статус до перехода — для записи «было → стало» в аудит.
        let from_status = obj
            .version(vid)
            .filter(|v| access.can_read_version(obj, &user, v))
            .ok_or(AppError::NotFound)?
            .status;
        // 1. Проверки допустимости перехода (immutable)
        {
            let v = obj.version(vid).ok_or(AppError::NotFound)?;
            if !s.from.contains(&v.status) {
                return Err(AppError::Conflict(
                    "Недопустимый переход для текущего статуса версии".into(),
                ));
            }
            if !s.caps.iter().any(|c| user.can(c)) {
                return Err(AppError::Forbidden);
            }
            if action == VersionAction::Restore && v.published_at.is_none() {
                return Err(AppError::Conflict(
                    "Восстановить публикацию можно только для ранее опубликованной версии".into(),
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
        // Причину возврата сохраняем и без расширения замечаний.
        let mut detail = format!("{} → {}", from_status.label(), s.to.label());
        if s.requires_note {
            let note = req
                .note
                .as_ref()
                .filter(|n| !n.body.trim().is_empty())
                .ok_or_else(|| {
                    AppError::BadRequest("Для возврата на доработку требуется замечание".into())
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
        // 3. Побочные эффекты публикации/снятия с публикации на уровне объекта
        let now = today();
        // Возврат из архива публикует ту же версию заново, поэтому побочные
        // эффекты у него те же, что у публикации: прежняя опубликованная уходит
        // в архив, указатель объекта переносится. Иначе объект остался бы без
        // опубликованной версии, то есть невидимым, — а действие называется
        // «Вернуть из архива».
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
        // 4. Применение статуса к версии
        {
            let v = obj.version_mut(vid).ok_or(AppError::NotFound)?;
            if action == VersionAction::Publish {
                v.published_at = Some(now);
            }
            if s.to == VersionStatus::Archived {
                v.archived_at = Some(now);
            }
            // Возврат из архива снимает отметку об архивации: иначе версия
            // числилась бы опубликованной и одновременно заархивированной, а
            // дата архивации осталась бы от снятия с публикации. Дату первой
            // публикации не трогаем — она про то, когда карточку выпустили.
            if action == VersionAction::Restore {
                v.archived_at = None;
            }
            v.status = s.to;
        }
        // 5. Аудит + событие (live-updates) с персональной адресацией
        let mut version = obj.version(vid).ok_or(AppError::NotFound)?.clone();
        output.redact_for_user(&mut version, &user, access);
        let audit_action = format!("{} — версия {}", s.label, version.version_label);
        if s.requires_note && !output.notes {
            push_version_audit(obj, audit_action, &user, Some(detail), Some(vid));
        } else {
            push_audit(obj, audit_action, &user, Some(detail));
        }

        // авторы объекта (для уведомлений о смене статуса их карточки)
        let mut authors: Vec<String> = obj.versions.iter().map(|v| v.created_by.clone()).collect();
        authors.sort();
        authors.dedup();
        // В уведомлении человеку нужно НАЗВАНИЕ: код вроде SVC-2026-002 ничего
        // не говорит тому, кто не держит реестр в голове. Код оставляем в
        // скобках — по нему ищут и на него ссылаются в переписке.
        let title = if obj.name.trim().is_empty() {
            obj.code.clone()
        } else {
            format!("«{}» ({})", obj.name.trim(), obj.code)
        };
        let (audience_roles, audience_users, message) = match action {
            VersionAction::Submit => (
                vec!["moderator".to_string(), "admin".to_string()],
                vec![],
                format!("Новая версия на проверку: {title}"),
            ),
            VersionAction::Return => (vec![], authors, format!("{title} возвращён на доработку")),
            VersionAction::Approve => (vec![], authors, format!("{title} согласован")),
            VersionAction::Publish => (vec![], authors, format!("{title} опубликован")),
            VersionAction::Unpublish => (vec![], authors, format!("{title} снят с публикации")),
            _ => (vec![], vec![], format!("{title} — {}", s.label)),
        };
        let ev = svod_kernel::events::Event {
            kind: "version.status".into(),
            object_id: obj.id,
            version_id: Some(vid),
            code: obj.code.clone(),
            message,
            actor: user.name.clone(),
            occurred_at: super::now_str(),
            audience_roles,
            audience_users,
            // Якорь ядра 0.1.3 («что именно произошло внутри объекта»): у каталога
            // вложенных сущностей нет, событие и так адресует версию.
            anchor: None,
        };
        Ok((version, ev))
    })
    .await?;

    // Сохраняем персональные уведомления (история колокольчика), затем публикуем
    // событие в шину live-обновлений. Порядок: запись истории не должна терять
    // событие, поэтому персист — до broadcast. Материализация — за швом ядра
    // (`events::notify`): реализацию регистрирует продукт (адресаты/почта).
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
