//! Catalog object visibility and access rights.
//!
//! This logic depends on catalog types (`RegistryObject`/`CardVersion`/ `VersionArtifact`), so it
//! belongs here: the kernel should not know a specific block's domain model. Only `AuthUser` and
//! `Role` remain in the kernel as shared identity primitives; later, these will become capabilities
//! declared by the project.
use crate::store::{AccessRepo, CardVersion, RegistryObject, VersionArtifact, Visibility};
use svod_kernel::domain::access::AuthUser;
use svod_kernel::domain::schema::ObjectSchema;
use svod_kernel::error::ApiResult;

fn visibility_rank(v: Visibility) -> u8 {
    match v {
        Visibility::Public => 0,
        Visibility::Authenticated => 1,
        Visibility::InternalRestricted => 2,
        Visibility::AuthorAdminOnly => 3,
    }
}

/// Is the user's clearance level sufficient for this marking?
///
/// Use the clearance from the USER, not the role: the role model now belongs to the application and
/// comes with the identity, rather than being queried from the process.
pub fn can_see(user: &AuthUser, v: Visibility) -> bool {
    user.clearance() >= visibility_rank(v)
}

/// Administrators and moderators can see the entire working area.
pub(crate) fn is_staff(user: &AuthUser) -> bool {
    user.can(crate::caps::MODERATE)
}

/// The user is associated with the object as an owner: they created any version, or hold one of the
/// organizational roles (object owner, business owner, or technical owner). Organizational roles
/// are currently stored as display names; match against `user.name` as an interim measure, until
/// organizational roles are linked to user accounts.
pub fn owns(obj: &RegistryObject, user: &AuthUser, schema: &ObjectSchema) -> bool {
    if user.is_guest() {
        return false;
    }
    let by_name = |s: &str| !s.trim().is_empty() && s == user.name;
    // Owner fields are defined by the object schema via `.owner()`.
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

/// “Full” access to an object's contents: moderator/admin or owner.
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
    /// Matches the SQL visibility predicate in `PgCatalog::list_summaries`.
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

    pub(crate) async fn with_grants(
        obj: &RegistryObject,
        user: &AuthUser,
        schema: &ObjectSchema,
        grants: &dyn AccessRepo,
    ) -> ApiResult<Self> {
        let base = Self::for_user(obj, user, schema, || false);
        if base != Self::Full
            && let Some(login) = delegation_login(user)
            && grants.has_object_access(obj.id, login).await?
        {
            return Ok(Self::Delegated);
        }
        Ok(base)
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

/// Version artifacts: all with full access; otherwise, filtered by visibility level.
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
