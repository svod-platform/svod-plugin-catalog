//! HTTP catalog handlers (thin controllers), grouped by resource. Shared lifecycle helpers live
//! here and are used by submodules.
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

use crate::access::ObjectAccess;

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
    let access = ObjectAccess::with_grants(&obj, user, &cx.schema, cx.grants.as_ref()).await?;
    if !access.can_read() {
        return Err(AppError::Forbidden);
    }
    Ok((obj, access))
}

/// Check working access before saving. Handlers still enforce their own capability checks.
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

/// Audit event associated with a version.
///
/// The association is required if `detail` contains VERSION field values: the log is returned to
/// everyone who can see the object, but not everyone can see every version. Without the
/// association, there is no way to filter such an event (see `redact_audit`).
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

/// Keep audit events, but hide details that would expose fields from inaccessible versions.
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

/// Load the aggregate, apply the mutation, and save. If the closure fails, do not write.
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

/// Next version label. `major=false` increments the minor version from the highest version
/// (`X.Y → X.(Y+1)`); `major=true` performs a major bump (`→ (maxMajor+1).0`) for breaking changes.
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

/// Resolve full names for version authors and audit actors.
///
/// Store the login: it is stable, while a full name can change (marriage, MDM update), and history
/// must not be rewritten for that reason. So resolve names when displaying: one people-directory
/// request per object, then match in memory. If the directory has no record for someone (they left
/// or belong to another system), keep the login.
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
    // The audit log is also part of the object response.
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
