//! HTTP-обработчики каталога (тонкие контроллеры), сгруппированы по ресурсам.
//! Общие помощники жизненного цикла — здесь, используются подмодулями.
pub mod access;
pub mod artifacts;
pub mod identity;
pub mod moderation;
pub mod notes;
pub mod objects;
pub mod requests;
pub mod versions;

use crate::CatalogCtx;
use chrono::{Local, NaiveDate};
use svod_kernel::domain::schema::ObjectSchema;
use uuid::Uuid;

use crate::access as acl;

use crate::store::{AuditEvent, CardVersion, RegistryObject};
use svod_kernel::domain::access::AuthUser;
use svod_kernel::error::{ApiResult, AppError};

pub(crate) fn today() -> NaiveDate {
    Local::now().date_naive()
}

pub(crate) fn now_str() -> String {
    Local::now().format("%d.%m.%Y, %H:%M:%S").to_string()
}

/// Гейт на изменение объекта: модератор/админ (staff), владелец (`access::owns`)
/// или пользователь с выданным персональным доступом (`granted` — логины из
/// `object_access`).
pub(crate) fn require_modify_access(
    obj: &RegistryObject,
    user: &AuthUser,
    granted: &[String],
    schema: &ObjectSchema,
) -> ApiResult<()> {
    if acl::full_access(obj, user, schema) || granted.iter().any(|u| u == &user.sub) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

/// Логины с выданным персональным доступом к объекту (для гейта). Best-effort.
pub(crate) async fn delegated_users(cx: &CatalogCtx, id: Uuid) -> Vec<String> {
    cx.grants
        .list_object_access(id)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|g| g.username)
        .collect()
}

pub(crate) fn push_audit(
    obj: &mut RegistryObject,
    action: String,
    user: &AuthUser,
    detail: Option<String>,
) {
    obj.audit.insert(
        0,
        AuditEvent {
            id: Uuid::new_v4(),
            action,
            actor_id: user.sub.clone(),
            actor_role: user.role_label().into(),
            occurred_at: now_str(),
            detail,
        },
    );
    obj.updated_at = today();
}

/// Загрузить агрегат, выполнить мутацию, сохранить. На ошибке замыкания — без записи.
pub(crate) async fn mutate<T>(
    cx: &CatalogCtx,
    id: Uuid,
    f: impl FnOnce(&mut RegistryObject) -> ApiResult<T>,
) -> ApiResult<T> {
    let mut obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    let out = f(&mut obj)?;
    cx.objects.save(obj).await?;
    Ok(out)
}

/// Следующая метка версии. `major=false` — минорный инкремент от наибольшей
/// версии (`X.Y → X.(Y+1)`); `major=true` — мажорный бамп (`→ (maxMajor+1).0`)
/// для несовместимых изменений (контракт сервиса / новая архитектура модели).
pub(crate) fn next_label(versions: &[CardVersion], major: bool) -> String {
    let (mut top_major, mut top_minor, mut max_major) = (0u32, 0u32, 0u32);
    for v in versions {
        let mut it = v.version_label.split('.');
        if let (Some(a), Some(b)) = (it.next(), it.next())
            && let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>())
        {
            max_major = max_major.max(a);
            if a > top_major || (a == top_major && b > top_minor) {
                top_major = a;
                top_minor = b;
            }
        }
    }
    if major {
        format!("{}.0", max_major + 1)
    } else {
        format!("{}.{}", top_major, top_minor + 1)
    }
}

/// Карточка с учётом видимости и владельца (фильтрация версий и артефактов).
pub(crate) fn view_for_user(
    obj: &RegistryObject,
    user: &AuthUser,
    schema: &ObjectSchema,
) -> RegistryObject {
    let full = acl::full_access(obj, user, schema);
    let mut copy = obj.clone();
    copy.versions = acl::visible_versions(obj, user, schema);
    for v in copy.versions.iter_mut() {
        v.artifacts = acl::visible_artifacts(v, user, full);
    }
    copy
}
