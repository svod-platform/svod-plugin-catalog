//! Запросы на изменение карточки.
//!
//! Опубликованная версия неизменна, артефакты и видимость правит не всякий, а
//! из архива до недавнего не было выхода. На практике это означало: человек
//! видит устаревшую карточку и идёт искать администратора в мессенджере. След
//! такой просьбы не оставался нигде — ни у заявителя, ни в истории объекта.
//!
//! Здесь просьба становится записью: кто, чего хочет, зачем, и что решил
//! модератор. Применяет решение по-прежнему штатное действие (новая версия,
//! смена видимости, возврат из архива) — запрос не подменяет собой редактор, а
//! ведёт учёт.
use crate::CatalogCtx;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use uuid::Uuid;

use super::push_audit;
use crate::access;
use crate::store::{ChangeRequest, ChangeRequestKind, ChangeRequestStatus};
use svod_kernel::error::{ApiResult, AppError};
use svod_kernel::session::CurrentUser;

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateRequestBody {
    pub kind: ChangeRequestKind,
    /// Версия, к которой относится просьба (у видимости объекта её нет).
    #[serde(default)]
    pub version_id: Option<Uuid>,
    /// Подробности: состав зависит от вида, модератор читает их глазами.
    #[serde(default)]
    pub payload: serde_json::Map<String, serde_json::Value>,
    pub reason: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DecisionBody {
    /// Одобрить или отклонить. Применение — отдельное действие.
    pub approve: bool,
    #[serde(default)]
    pub note: Option<String>,
}

#[utoipa::path(
    post, path = "/api/v1/objects/{id}/requests", tag = "requests",
    description = "Запросить изменение карточки (доступно всем, кто видит объект).",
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
    // Без обоснования модератор не может решить, а заявитель через месяц не
    // вспомнит, чего хотел.
    if reason.is_empty() {
        return Err(AppError::BadRequest(
            "Укажите, что и зачем нужно изменить".into(),
        ));
    }
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    // Право на просьбу = право видеть карточку. В этом весь смысл: человек со
    // стороны замечает устаревшие сведения и может сказать об этом, не
    // разыскивая администратора. Решение остаётся за модератором.
    if !access::object_visible(&obj, &user, &cx.schema) {
        return Err(AppError::Forbidden);
    }
    if let Some(vid) = req.version_id
        && obj.version(vid).is_none()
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

    // Запрос попадает в историю объекта: иначе «почему это поменяли» опять
    // выяснялось бы по переписке.
    super::mutate(&cx, id, |o| {
        push_audit(
            o,
            format!("Запрос изменения — {}", created.kind.label()),
            &user,
            Some(reason.to_string()),
        );
        Ok(())
    })
    .await?;

    let ev = svod_kernel::events::Event {
        kind: "request.created".into(),
        object_id: id,
        version_id: created.version_id,
        code: obj.code.clone(),
        message: format!(
            "Запрос изменения ({}): {}",
            created.kind.label(),
            title_of(&obj)
        ),
        actor: user.name.clone(),
        occurred_at: super::now_str(),
        audience_roles: vec!["moderator".into(), "admin".into()],
        audience_users: vec![],
        // Якорь ядра 0.1.3 («что именно произошло внутри объекта»): у каталога
        // вложенных сущностей нет, событие и так адресует версию.
        anchor: None,
    };
    svod_kernel::events::publish(&cx.platform, ev);

    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    get, path = "/api/v1/objects/{id}/requests", tag = "requests",
    description = "Запросы по объекту (свежие сначала).",
    params(("id" = Uuid, Path,)),
    responses((status = 200, body = Vec<ChangeRequest>), (status = 401), (status = 403), (status = 404))
)]
pub async fn list_requests(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<ChangeRequest>>> {
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    if !access::object_visible(&obj, &user, &cx.schema) {
        return Err(AppError::Forbidden);
    }
    let all = cx.requests.list_requests(id).await?;
    // Модератор и причастные видят все запросы; остальные — только свои. Чужая
    // просьба может содержать сведения, которых человек знать не должен.
    let full = access::full_access(&obj, &user, &cx.schema) || user.can(crate::caps::MODERATE);
    Ok(Json(if full {
        all
    } else {
        all.into_iter()
            .filter(|r| r.requested_by == user.sub)
            .collect()
    }))
}

#[utoipa::path(
    get, path = "/api/v1/requests", tag = "requests",
    description = "Очередь открытых запросов (модератор/администратор).",
    responses((status = 200, body = Vec<ChangeRequest>), (status = 401))
)]
pub async fn queue(
    State(cx): State<CatalogCtx>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<ChangeRequest>>> {
    // Пустая очередь, а не отказ: раздел просто нечего показывать тому, кто не
    // модератор, — так же ведёт себя очередь проверки.
    if !user.can(crate::caps::MODERATE) {
        return Ok(Json(vec![]));
    }
    Ok(Json(cx.requests.open_requests().await?))
}

#[utoipa::path(
    post, path = "/api/v1/requests/{request_id}/decision", tag = "requests",
    description = "Решение по запросу: одобрить или отклонить (модератор/администратор).",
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
    // Повторное решение по уже решённому — конфликт, а не тихая перезапись:
    // иначе второй модератор молча отменял бы вывод первого.
    if existing.status != ChangeRequestStatus::Open {
        return Err(AppError::Conflict(format!(
            "Запрос уже обработан: {}",
            existing.status.label()
        )));
    }
    let note = body
        .note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // Отказ без объяснения — худшее, что можно ответить на просьбу.
    if !body.approve && note.is_none() {
        return Err(AppError::BadRequest("При отказе укажите причину".into()));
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
            push_audit(
                x,
                format!("{} запрос — {}", status.label(), decided.kind.label()),
                &user,
                note.map(str::to_string),
            );
            Ok(())
        })
        .await?;
        let ev = svod_kernel::events::Event {
            kind: "request.decided".into(),
            object_id: decided.object_id,
            version_id: decided.version_id,
            code,
            message: format!("{}: запрос {}", title_of(o), status.label().to_lowercase()),
            actor: user.name.clone(),
            occurred_at: super::now_str(),
            audience_roles: vec![],
            // Адресно заявителю: он единственный, кто ждёт этого ответа.
            audience_users: vec![decided.requested_by.clone()],
            // Якорь ядра 0.1.3 («что именно произошло внутри объекта»): у каталога
            // вложенных сущностей нет, событие и так адресует версию.
            anchor: None,
        };
        svod_kernel::events::publish(&cx.platform, ev);
    }
    Ok(Json(decided))
}

/// Название объекта для уведомления, код — в скобках. Код вроде SVC-2026-002
/// ничего не говорит тому, кто не держит реестр в голове.
fn title_of(o: &crate::store::RegistryObject) -> String {
    if o.name.trim().is_empty() {
        o.code.clone()
    } else {
        format!("«{}» ({})", o.name.trim(), o.code)
    }
}
