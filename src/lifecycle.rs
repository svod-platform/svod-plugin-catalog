//! Автомат состояний версии карточки и серверная валидация (концепция §2.7, §9).
//! Зеркалит airegistry-frontend/src/lifecycle.ts.
use crate::store::{CardVersion, ObjectType, VersionStatus};
use serde::{Deserialize, Serialize};
use svod_kernel::domain::access::AuthUser;
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VersionAction {
    Submit,
    Withdraw,
    StartReview,
    Return,
    Approve,
    Publish,
    Unpublish,
    Archive,
    Restore,
}

pub struct ActionSpec {
    pub label: &'static str,
    pub from: &'static [VersionStatus],
    pub to: VersionStatus,
    /// Возможности, любая из которых даёт право на переход (роли объявляет проект).
    pub caps: &'static [&'static str],
    pub requires_note: bool,
    pub requires_validation: bool,
}

use VersionStatus::*;

pub fn spec(action: VersionAction) -> ActionSpec {
    match action {
        VersionAction::Submit => ActionSpec {
            label: "Передать на проверку",
            from: &[Draft, NeedsRework],
            to: Submitted,
            caps: &[crate::caps::CREATE],
            requires_note: false,
            requires_validation: true,
        },
        VersionAction::Withdraw => ActionSpec {
            label: "Отозвать с проверки",
            from: &[Submitted],
            to: Draft,
            caps: &[crate::caps::CREATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::StartReview => ActionSpec {
            label: "Начать проверку",
            from: &[Submitted],
            to: InReview,
            caps: &[crate::caps::MODERATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Return => ActionSpec {
            label: "Вернуть на доработку",
            from: &[InReview],
            to: NeedsRework,
            caps: &[crate::caps::MODERATE],
            requires_note: true,
            requires_validation: false,
        },
        VersionAction::Approve => ActionSpec {
            label: "Согласовать",
            from: &[InReview],
            to: Approved,
            caps: &[crate::caps::MODERATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Publish => ActionSpec {
            label: "Опубликовать",
            from: &[Approved],
            to: Published,
            caps: &[crate::caps::MODERATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Unpublish => ActionSpec {
            label: "Снять с публикации",
            from: &[Published],
            to: Archived,
            caps: &[svod_kernel::authz::caps::ADMIN],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Archive => ActionSpec {
            label: "Архивировать версию",
            from: &[Draft, NeedsRework, Approved],
            to: Archived,
            caps: &[svod_kernel::authz::caps::ADMIN],
            requires_note: false,
            requires_validation: false,
        },
        // Обратный ход для «Снять с публикации». Без него архив был дверью без
        // ручки с той стороны: снятая по ошибке версия возвращалась только
        // правкой в базе — а «Снять с публикации» стоит рядом с обычными
        // действиями и звучит обратимо.
        VersionAction::Restore => ActionSpec {
            label: "Вернуть из архива",
            from: &[Archived],
            to: Published,
            caps: &[svod_kernel::authz::caps::ADMIN],
            requires_note: false,
            requires_validation: false,
        },
    }
}

pub fn is_editable(status: VersionStatus) -> bool {
    matches!(status, VersionStatus::Draft | VersionStatus::NeedsRework)
}

/// Доступные действия для статуса и пользователя (используется фронтом/будущим
/// эндпоинтом).
#[allow(dead_code)]
pub fn available_actions(status: VersionStatus, user: &AuthUser) -> Vec<VersionAction> {
    use VersionAction::*;
    [
        Submit,
        Withdraw,
        StartReview,
        Return,
        Approve,
        Publish,
        Unpublish,
        Archive,
        Restore,
    ]
    .into_iter()
    .filter(|a| {
        let s = spec(*a);
        s.from.contains(&status) && s.caps.iter().any(|c| user.can(c))
    })
    .collect()
}

/// Проверка обязательных полей перед передачей версии на проверку.
///
/// Набор обязательных полей и их метки берутся из СХЕМЫ продукта (`schema`):
/// поле обязательно, если его `required_for` содержит тип объекта. При двуязычной
/// карточке (`bilingual`) английские варианты заполненных переводимых полей версии
/// также обязательны. Проверка «пусто» — через `CardVersion::is_field_blank` (шаг 3
/// обобщит её на JSONB `data`).
pub fn missing_required_fields(
    schema: &svod_kernel::domain::schema::ObjectSchema,
    object_type: ObjectType,
    bilingual: bool,
    v: &CardVersion,
) -> Vec<String> {
    let type_id = object_type.id().to_string();
    let type_id = type_id.as_str();
    let mut miss: Vec<String> = schema
        .fields
        .iter()
        .filter(|f| f.required_for.contains(&type_id) && v.is_field_blank(f.name))
        .map(|f| f.label_ru.to_string())
        .collect();
    // При двуязычной карточке английский вариант обязателен для каждого ЗАПОЛНЕННОГО
    // переводимого поля версии.
    if bilingual {
        let pairs = crate::store::version_translatable_pairs(schema, &object_type, v);
        for f in svod_kernel::domain::models::missing_en_translations(&pairs, &v.translations, "en")
        {
            miss.push(format!("{} (англ.)", schema.label_of(f)));
        }
    }
    miss
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_only_in_draft_and_rework() {
        assert!(is_editable(VersionStatus::Draft));
        assert!(is_editable(VersionStatus::NeedsRework));
        assert!(!is_editable(VersionStatus::Published));
        assert!(!is_editable(VersionStatus::InReview));
    }

    #[test]
    fn submit_requires_validation_and_author_role() {
        let s = spec(VersionAction::Submit);
        assert_eq!(s.to, VersionStatus::Submitted);
        assert!(s.requires_validation);
        // Переход требует ВОЗМОЖНОСТИ, а не конкретной роли: какие роли её получат,
        // решает проект (модель ролей в реестре служб).
        assert_eq!(s.caps, &[crate::caps::CREATE]);
    }

    #[test]
    fn return_requires_note() {
        assert!(spec(VersionAction::Return).requires_note);
    }

    /// Роли объявляет проект, поэтому тест каталога заводит свою минимальную
    /// модель: важно не «кто такой автор», а что переход требует возможности.
    fn model() -> std::sync::Arc<svod_kernel::authz::RoleModel> {
        use svod_kernel::authz::{RoleDef, RoleModel};
        std::sync::Arc::new(RoleModel {
            roles: vec![
                RoleDef {
                    id: "guest",
                    label_ru: "Гость",
                    label_en: "Guest",
                    caps: &[],
                    clearance: 0,
                },
                RoleDef {
                    id: "reader",
                    label_ru: "Читатель",
                    label_en: "Reader",
                    caps: &[],
                    clearance: 1,
                },
                RoleDef {
                    id: "author",
                    label_ru: "Автор",
                    label_en: "Author",
                    caps: &[crate::caps::CREATE],
                    clearance: 2,
                },
                RoleDef {
                    id: "moderator",
                    label_ru: "Модератор",
                    label_en: "Moderator",
                    caps: &[crate::caps::MODERATE],
                    clearance: 2,
                },
            ],
            anonymous: "guest",
            default: "reader",
        })
    }

    /// Пользователь с ролью в этой модели.
    fn user(role: &str) -> AuthUser {
        AuthUser {
            // Стабильный идентификатор личности (ядро 0.1.3). В проверке
            // жизненного цикла важна роль, а не личность, поэтому тот же «u».
            uid: "u".into(),
            sub: "u".into(),
            name: "Пользователь".into(),
            role: svod_kernel::domain::access::Role::new(role),
            model: Some(model()),
        }
    }

    #[test]
    fn available_actions_by_status_and_role() {
        // Автор в черновике может отправить на проверку, но не согласовать.
        let a = available_actions(VersionStatus::Draft, &user("author"));
        assert!(a.contains(&VersionAction::Submit));
        assert!(!a.contains(&VersionAction::Approve));
        // Модератор на проверке: согласовать и вернуть.
        let m = available_actions(VersionStatus::InReview, &user("moderator"));
        assert!(m.contains(&VersionAction::Approve));
        assert!(m.contains(&VersionAction::Return));
        // Гость и читатель — никаких действий.
        assert!(available_actions(VersionStatus::Draft, &user("guest")).is_empty());
        assert!(available_actions(VersionStatus::InReview, &user("reader")).is_empty());
    }

    // Тесты `missing_required_fields` (зависят от схемы продукта) вынесены в
    // `airegistry-api/tests/validation.rs`, где доступна `ai_schema`.
}
