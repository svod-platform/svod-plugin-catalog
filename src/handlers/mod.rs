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
use jiff::civil::Date;
use svod_kernel::domain::schema::ObjectSchema;
use uuid::Uuid;

use crate::access as acl;

use crate::store::{AuditEvent, CardVersion, RegistryObject};
use svod_kernel::datetime::{now_str, server_now};
use svod_kernel::domain::access::AuthUser;
use svod_kernel::error::{ApiResult, AppError};

pub(crate) fn today() -> Date {
    server_now().date()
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
    push_version_audit(obj, action, user, detail, None)
}

/// Событие аудита, привязанное к версии.
///
/// Привязка обязательна, если `detail` содержит ЗНАЧЕНИЯ полей версии: журнал
/// отдаётся всем, кому виден объект, а версии видны не всем, и без привязки
/// отсечь такое событие не по чему (см. `redact_audit`).
pub(crate) fn push_version_audit(
    obj: &mut RegistryObject,
    action: String,
    user: &AuthUser,
    detail: Option<String>,
    version_id: Option<Uuid>,
) {
    obj.audit.insert(
        0,
        AuditEvent {
            actor_name: None,
            id: Uuid::new_v4(),
            action,
            actor_id: user.sub.clone(),
            actor_role: user.role_label().into(),
            occurred_at: now_str(),
            detail,
            version_id,
        },
    );
    obj.updated_at = today();
}

/// Убрать подробности событий по версиям, которых читателю не видно.
///
/// Само событие остаётся: скрывать факт правки незачем, да и невозможно — он и
/// так виден по соседним событиям. Скрывается только содержимое: «Назначение:
/// было → стало» пересказывает поля версии, до которых читателя не допустили.
pub(crate) fn redact_audit(obj: &mut RegistryObject, user: &AuthUser, schema: &ObjectSchema) {
    let visible: std::collections::HashSet<Uuid> = acl::visible_versions(obj, user, schema)
        .iter()
        .map(|v| v.id)
        .collect();
    for e in obj.audit.iter_mut() {
        if e.version_id.is_some_and(|id| !visible.contains(&id)) {
            e.detail = None;
        }
    }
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
/// Подставить ФИО по логинам: автор версии и актор в истории.
///
/// Хранится логин — он устойчив, а ФИО меняется (замужество, правка в MDM), и
/// переписывать из-за этого историю нельзя. Поэтому имя РАЗРЕШАЕТСЯ при показе:
/// один запрос к справочнику людей на объект, дальше сопоставление в памяти.
/// Кого справочник не знает (уволился, чужая система) — остаётся логин.
pub(crate) async fn resolve_names(obj: &mut RegistryObject, platform: &svod_kernel::AppState) {
    let Some(dir) = platform.get::<dyn svod_kernel::directory::Directory>() else {
        return;
    };
    let by_login: std::collections::HashMap<String, String> = dir
        .entries()
        .await
        .into_iter()
        .filter(|e| !e.name.trim().is_empty())
        .map(|e| (e.username, e.name))
        .collect();
    for v in obj.versions.iter_mut() {
        v.created_by_name = by_login.get(&v.created_by).cloned();
    }
    for a in obj.audit.iter_mut() {
        a.actor_name = by_login.get(&a.actor_id).cloned();
    }
}

pub(crate) struct VersionOutput {
    pub artifacts: bool,
    pub notes: bool,
}

impl VersionOutput {
    pub(crate) fn for_context(cx: &CatalogCtx) -> Self {
        Self {
            artifacts: cx.extension_enabled::<crate::CatalogArtifactsPlugin>(),
            notes: cx.extension_enabled::<crate::CatalogNotesPlugin>(),
        }
    }

    pub(crate) fn redact_version(&self, version: &mut CardVersion) {
        if !self.artifacts {
            version.artifacts.clear();
        }
        if !self.notes {
            version.notes.clear();
        }
    }

    pub(crate) fn object(&self, object: &RegistryObject) -> RegistryObject {
        let mut view = object.clone();
        if !self.artifacts || !self.notes {
            for version in &mut view.versions {
                self.redact_version(version);
            }
        }
        view
    }
}

pub(crate) fn view_for_user(
    obj: &RegistryObject,
    user: &AuthUser,
    cx: &CatalogCtx,
) -> RegistryObject {
    let schema = &cx.schema;
    let full = acl::full_access(obj, user, schema);
    let output = VersionOutput::for_context(cx);
    let mut copy = obj.clone();
    copy.versions = acl::visible_versions(obj, user, schema);
    for v in &mut copy.versions {
        if output.artifacts && !full {
            v.artifacts.retain(|a| acl::can_see(user, a.visibility));
        }
        output.redact_version(v);
    }
    // Журнал уезжает вместе с объектом, поэтому чистится здесь же, а не только
    // в GET .../audit: иначе подробности утекали бы вторым путём.
    redact_audit(&mut copy, user, schema);
    copy
}
