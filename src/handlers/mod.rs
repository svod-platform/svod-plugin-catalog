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
use uuid::Uuid;

use crate::access::{self as acl, ObjectAccess};

use crate::store::{AuditEvent, CardVersion, RegistryObject};
use svod_kernel::datetime::{now_str, server_now};
use svod_kernel::domain::access::AuthUser;
use svod_kernel::error::{ApiResult, AppError};

pub(crate) fn today() -> Date {
    server_now().date()
}

pub(crate) async fn load_visible_object(
    cx: &CatalogCtx,
    id: Uuid,
    user: &AuthUser,
) -> ApiResult<(RegistryObject, ObjectAccess)> {
    let obj = cx.objects.get(id).await?.ok_or(AppError::NotFound)?;
    let access = match ObjectAccess::for_user(&obj, user, &cx.schema, || false) {
        ObjectAccess::Full => ObjectAccess::Full,
        base => match acl::delegation_login(user) {
            Some(login) if cx.grants.has_object_access(id, login).await? => ObjectAccess::Delegated,
            _ => base,
        },
    };
    if !access.can_read() {
        return Err(AppError::Forbidden);
    }
    Ok((obj, access))
}

/// Проверка права на рабочую карточку не подменяет проверки роли в обработчиках.
pub(crate) async fn mutate_with_access<T>(
    cx: &CatalogCtx,
    id: Uuid,
    user: &AuthUser,
    f: impl FnOnce(&mut RegistryObject, ObjectAccess) -> ApiResult<T>,
) -> ApiResult<T> {
    let (mut obj, access) = load_visible_object(cx, id, user).await?;
    if !access.can_read_working() {
        return Err(AppError::Forbidden);
    }
    let out = f(&mut obj, access)?;
    cx.objects.save(obj).await?;
    Ok(out)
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
pub(crate) fn redact_audit(obj: &mut RegistryObject, user: &AuthUser, access: ObjectAccess) {
    let visible: std::collections::HashSet<Uuid> = obj
        .versions
        .iter()
        .filter(|version| access.can_read_version(obj, user, version))
        .map(|v| v.id)
        .collect();
    for e in &mut obj.audit {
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

    pub(crate) fn redact_for_user(
        &self,
        version: &mut CardVersion,
        user: &AuthUser,
        access: ObjectAccess,
    ) {
        self.redact_version(version);
        if self.artifacts && access != ObjectAccess::Full {
            version
                .artifacts
                .retain(|a| access.can_read_artifact(user, a));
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
    mut obj: RegistryObject,
    user: &AuthUser,
    cx: &CatalogCtx,
    access: ObjectAccess,
) -> RegistryObject {
    let output = VersionOutput::for_context(cx);
    redact_audit(&mut obj, user, access);
    if access != ObjectAccess::Full {
        let mut versions = std::mem::take(&mut obj.versions);
        versions.retain(|v| access.can_read_version(&obj, user, v));
        obj.versions = versions;
        if obj.published_version().is_none() {
            obj.current_published_version_id = None;
        }
    }
    for v in &mut obj.versions {
        output.redact_for_user(v, user, access);
    }
    obj
}
