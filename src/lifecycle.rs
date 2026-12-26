//! Transitions between version states and server-side field validation.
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
    /// Capabilities, any one of which grants permission to transition (the project declares roles).
    pub caps: &'static [&'static str],
    pub requires_note: bool,
    pub requires_validation: bool,
}

use VersionStatus::*;

pub fn spec(action: VersionAction) -> ActionSpec {
    match action {
        VersionAction::Submit => ActionSpec {
            label: "Submit for review",
            from: &[Draft, NeedsRework],
            to: Submitted,
            caps: &[crate::caps::CREATE],
            requires_note: false,
            requires_validation: true,
        },
        VersionAction::Withdraw => ActionSpec {
            label: "Withdraw from review",
            from: &[Submitted],
            to: Draft,
            caps: &[crate::caps::CREATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::StartReview => ActionSpec {
            label: "Start review",
            from: &[Submitted],
            to: InReview,
            caps: &[crate::caps::MODERATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Return => ActionSpec {
            label: "Return for revision",
            from: &[InReview],
            to: NeedsRework,
            caps: &[crate::caps::MODERATE],
            requires_note: true,
            requires_validation: false,
        },
        VersionAction::Approve => ActionSpec {
            label: "Approve",
            from: &[InReview],
            to: Approved,
            caps: &[crate::caps::MODERATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Publish => ActionSpec {
            label: "Publish",
            from: &[Approved],
            to: Published,
            caps: &[crate::caps::MODERATE],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Unpublish => ActionSpec {
            label: "Unpublish",
            from: &[Published],
            to: Archived,
            caps: &[svod_kernel::authz::caps::ADMIN],
            requires_note: false,
            requires_validation: false,
        },
        VersionAction::Archive => ActionSpec {
            label: "Archive version",
            from: &[Draft, NeedsRework, Approved],
            to: Archived,
            caps: &[svod_kernel::authz::caps::ADMIN],
            requires_note: false,
            requires_validation: false,
        },
        // Reverse transition for “Unpublish.” Without it, the archive was a door with no handle on
        // the other side: a version unpublished by mistake could only be restored by editing the
        // database, even though “Unpublish” sits alongside ordinary actions and sounds reversible.
        VersionAction::Restore => ActionSpec {
            label: "Restore from archive",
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

/// Available actions for a status and user (used by the frontend/future endpoint).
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

/// Validate required fields before submitting a version for review.
///
/// The required fields and their labels come from the product SCHEMA (`schema`): a field is
/// required if its `required_for` contains the object type. For a bilingual card (`bilingual`),
/// English variants are also required for translated version fields that have values.
/// `CardVersion::is_field_blank` checks for empty values.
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
        .map(|f| f.display_label().to_string())
        .collect();
    // For a bilingual card, the English variant is required for every FILLED translated version
    // field.
    if bilingual {
        let pairs = crate::store::version_translatable_pairs(schema, &object_type, v);
        for f in svod_kernel::domain::models::missing_en_translations(&pairs, &v.translations, "en")
        {
            miss.push(format!("{} (English)", schema.label_of(f)));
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
        // A transition requires a CAPABILITY, not a specific role: the project decides which roles
        // receive it (the role model is in the service registry).
        assert_eq!(s.caps, &[crate::caps::CREATE]);
    }

    #[test]
    fn return_requires_note() {
        assert!(spec(VersionAction::Return).requires_note);
    }

    /// The project declares roles, so the catalog test defines its own minimal model: what matters
    /// is not “who is the author,” but that the transition requires a capability.
    fn model() -> std::sync::Arc<svod_kernel::authz::RoleModel> {
        use svod_kernel::authz::{RoleDef, RoleModel};
        std::sync::Arc::new(RoleModel {
            roles: vec![
                RoleDef {
                    id: "guest",
                    label_ru: "Guest",
                    label_en: "Guest",
                    caps: &[],
                    clearance: 0,
                },
                RoleDef {
                    id: "reader",
                    label_ru: "Reader",
                    label_en: "Reader",
                    caps: &[],
                    clearance: 1,
                },
                RoleDef {
                    id: "author",
                    label_ru: "Author",
                    label_en: "Author",
                    caps: &[crate::caps::CREATE],
                    clearance: 2,
                },
                RoleDef {
                    id: "moderator",
                    label_ru: "Moderator",
                    label_en: "Moderator",
                    caps: &[crate::caps::MODERATE],
                    clearance: 2,
                },
            ],
            anonymous: "guest",
            default: "reader",
        })
    }

    /// A user with a role in this model.
    fn user(role: &str) -> AuthUser {
        AuthUser {
            // Stable identity identifier (core 0.1.3). Lifecycle checks care about the role, not
            // the identity, so use the same “u”.
            uid: "u".into(),
            sub: "u".into(),
            name: "User".into(),
            role: svod_kernel::domain::access::Role::new(role),
            model: Some(model()),
        }
    }

    #[test]
    fn available_actions_by_status_and_role() {
        // An author can submit a draft for review, but cannot approve it.
        let a = available_actions(VersionStatus::Draft, &user("author"));
        assert!(a.contains(&VersionAction::Submit));
        assert!(!a.contains(&VersionAction::Approve));
        // A moderator can approve or return an item under review.
        let m = available_actions(VersionStatus::InReview, &user("moderator"));
        assert!(m.contains(&VersionAction::Approve));
        assert!(m.contains(&VersionAction::Return));
        // Guests and readers have no actions.
        assert!(available_actions(VersionStatus::Draft, &user("guest")).is_empty());
        assert!(available_actions(VersionStatus::InReview, &user("reader")).is_empty());
    }
}
