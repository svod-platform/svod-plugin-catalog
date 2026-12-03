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
fn is_staff(user: &AuthUser) -> bool {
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

fn has_published_access(obj: &RegistryObject, user: &AuthUser) -> bool {
    obj.published_version()
        .map(|v| can_see(user, v.visibility))
        .unwrap_or(false)
}

/// Объект виден: модератор/админ — всё; иначе — есть доступная опубликованная
/// версия ИЛИ пользователь владелец (видит свои неопубликованные).
pub fn object_visible(obj: &RegistryObject, user: &AuthUser, schema: &ObjectSchema) -> bool {
    full_access(obj, user, schema) || has_published_access(obj, user)
}

/// Версии, доступные пользователю: владельцу/модератору/админу — все;
/// прочим — только опубликованная (в пределах уровня видимости).
pub fn visible_versions(
    obj: &RegistryObject,
    user: &AuthUser,
    schema: &ObjectSchema,
) -> Vec<CardVersion> {
    if full_access(obj, user, schema) {
        return obj.versions.clone();
    }
    match obj.published_version() {
        Some(v) if can_see(user, v.visibility) => vec![v.clone()],
        _ => vec![],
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
