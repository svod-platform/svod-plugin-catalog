//! Видимость и права на объект каталога (переехало из ядра, фаза 6).
//!
//! Логика завязана на типы каталога (`RegistryObject`/`CardVersion`/
//! `VersionArtifact`), поэтому живёт здесь: ядро не должно знать доменную модель
//! конкретного блока. В ядре остались только `AuthUser` и `Role` — общие
//! примитивы личности (позже станут возможностями, объявляемыми проектом).
use crate::store::{CardVersion, RegistryObject, VersionArtifact, Visibility};
use svod_kernel::domain::access::AuthUser;
use svod_kernel::domain::schema::ObjectSchema;

fn visibility_rank(v: Visibility) -> u8 {
    match v {
        Visibility::Public => 0,
        Visibility::Authenticated => 1,
        Visibility::InternalRestricted => 2,
        Visibility::AuthorAdminOnly => 3,
    }
}

/// Достаточен ли уровень допуска пользователя для этого грифа.
///
/// Берём допуск у ПОЛЬЗОВАТЕЛЯ, а не у роли: модель ролей теперь принадлежит
/// приложению и приезжает вместе с личностью, а не спрашивается у процесса.
pub fn can_see(user: &AuthUser, v: Visibility) -> bool {
    user.clearance() >= visibility_rank(v)
}

/// Администратор/модератор видят рабочий контур целиком.
pub(crate) fn is_staff(user: &AuthUser) -> bool {
    user.can(crate::caps::MODERATE)
}

/// Пользователь причастен к объекту как владелец: создатель любой версии,
/// либо одна из организационных ролей (владелец объекта / бизнес- / технический
/// владелец). Орг-роли пока хранятся отображаемым именем — матчим по `user.name`
/// (промежуточно, до привязки орг-ролей к учётным записям).
pub fn owns(obj: &RegistryObject, user: &AuthUser, schema: &ObjectSchema) -> bool {
    if user.is_guest() {
        return false;
    }
    let by_name = |s: &str| !s.trim().is_empty() && s == user.name;
    // Владельческие поля версии объявляет схема продукта (`.owner()`): у реестра ИИ
    // это бизнес-/технический владелец, у другого продукта — свои. Ядро имён не знает.
    by_name(&obj.owner)
        || obj.versions.iter().any(|v| v.created_by == user.sub)
        || schema.fields.iter().filter(|f| f.owner).any(|f| {
            obj.versions.iter().any(|v| {
                v.data
                    .get(f.name)
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(by_name)
            })
        })
}

/// «Полный» доступ к содержимому объекта: модератор/админ или владелец.
pub fn full_access(obj: &RegistryObject, user: &AuthUser, schema: &ObjectSchema) -> bool {
    is_staff(user) || owns(obj, user, schema)
}

pub(crate) fn delegation_login(user: &AuthUser) -> Option<&str> {
    (!user.is_guest() && !user.sub.is_empty()).then_some(user.sub.as_str())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ObjectAccess {
    None,
    Published,
    Delegated,
    Full,
}

impl ObjectAccess {
    /// Соответствует SQL-предикату в `PgCatalog::list_summaries`.
    pub fn for_user(
        obj: &RegistryObject,
        user: &AuthUser,
        schema: &ObjectSchema,
        delegated: impl FnOnce() -> bool,
    ) -> Self {
        if full_access(obj, user, schema) {
            Self::Full
        } else if delegation_login(user).is_some() && delegated() {
            Self::Delegated
        } else if obj
            .published_version()
            .is_some_and(|v| can_see(user, v.visibility))
        {
            Self::Published
        } else {
            Self::None
        }
    }

    pub fn can_read(self) -> bool {
        self != Self::None
    }

    pub(crate) fn can_read_working(self) -> bool {
        matches!(self, Self::Full | Self::Delegated)
    }

    pub(crate) fn can_read_version(
        self,
        obj: &RegistryObject,
        user: &AuthUser,
        version: &CardVersion,
    ) -> bool {
        self == Self::Full
            || self == Self::Delegated && crate::lifecycle::is_editable(version.status)
            || self.can_read()
                && obj.current_published_version_id == Some(version.id)
                && can_see(user, version.visibility)
    }

    pub(crate) fn can_read_artifact(self, user: &AuthUser, artifact: &VersionArtifact) -> bool {
        self == Self::Full || can_see(user, artifact.visibility)
    }
}

/// Артефакты версии: при полном доступе — все; иначе — по уровню видимости.
pub fn visible_artifacts(v: &CardVersion, user: &AuthUser, full: bool) -> Vec<VersionArtifact> {
    if full {
        return v.artifacts.clone();
    }
    v.artifacts
        .iter()
        .filter(|a| can_see(user, a.visibility))
        .cloned()
        .collect()
}
