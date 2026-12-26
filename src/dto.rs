//! Catalog request/response objects (utoipa schemas).
use crate::lifecycle::VersionAction;
use crate::store::{
    ArtifactType, CardVersion, ObjectType, OperationalStatus, RegistryObject, Visibility,
};
use serde::{Deserialize, Serialize};
use svod_kernel::domain::models::Translations;
use svod_kernel::domain::schema::ObjectSchema;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Filter by object type
    pub object_type: Option<ObjectType>,
    /// Filter by operational status
    pub status: Option<OperationalStatus>,
    /// Published only (`true`) / unpublished only (`false`)
    pub published: Option<bool>,
    /// Full-text search by name, code, owner, or department
    pub q: Option<String>,
    /// Show archived objects (admins only; for the “Objects” admin section)
    pub include_archived: Option<bool>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct CatalogListQuery {
    /// Search by name and its translation, code, owner, department, and the `campus` field.
    pub q: Option<String>,
    pub object_type: Option<ObjectType>,
    pub status: Option<OperationalStatus>,
    pub published: Option<bool>,
    pub campus: Option<String>,
    pub department: Option<String>,
    /// Effective visibility: from the published version, or otherwise from the latest version or
    /// object.
    pub visibility: Option<Visibility>,
    /// Language for results and name sorting. Defaults to `ru`.
    pub locale: Option<CatalogLocale>,
    /// Result order. Defaults to name.
    pub sort: Option<CatalogSort>,
    /// Number of matches to skip. Defaults to 0.
    pub offset: Option<usize>,
    /// Page size. Defaults to 24 and is clamped to the range 1–100.
    pub limit: Option<i64>,
    /// Return all matches without applying `offset` or `limit`.
    pub export: Option<bool>,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogLocale {
    Ru,
    En,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSort {
    Name,
    Status,
    Versions,
    Code,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CatalogPage {
    pub items: Vec<ObjectSummary>,
    /// Total number of matches before pagination.
    pub total: usize,
    /// Departments across all available, non-archived objects, before filtering.
    pub departments: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDetail {
    #[serde(flatten)]
    pub object: RegistryObject,
    /// Whether the current user has access through a personal grant.
    #[serde(default)]
    pub delegated_access: bool,
}

/// Compact record for the catalog list.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ObjectSummary {
    pub id: Uuid,
    pub code: String,
    pub object_type: ObjectType,
    pub name: String,
    pub bilingual: bool,
    #[serde(skip_serializing_if = "Translations::is_empty")]
    #[schema(value_type = std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>, required = false)]
    pub translations: Translations,
    pub department: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub campus: Option<String>,
    pub owner: String,
    pub operational_status: OperationalStatus,
    pub visibility: Visibility,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub technical_owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub published_version_label: Option<String>,
    pub version_count: usize,
    /// Archived object (hidden from the catalog; visible only in the “Objects” admin section).
    pub archived: bool,
}

impl ObjectSummary {
    pub fn of(o: &RegistryObject, schema: &ObjectSchema) -> Self {
        // Version fields come from the published version, or from the latest version if none is
        // published.
        let published = o.published_version();
        let face = published.or_else(|| o.versions.last());
        Self::with_versions(o, schema, published, face, o.versions.len())
    }

    pub(crate) fn with_versions(
        o: &RegistryObject,
        schema: &ObjectSchema,
        published: Option<&CardVersion>,
        face: Option<&CardVersion>,
        version_count: usize,
    ) -> Self {
        ObjectSummary {
            id: o.id,
            code: o.code.clone(),
            object_type: o.object_type.clone(),
            name: o.name.clone(),
            bilingual: o.bilingual,
            translations: o.translations.clone(),
            department: o.department.clone(),
            campus: o.campus.clone(),
            owner: o.owner.clone(),
            operational_status: o.operational_status,
            // A visible version's marking takes precedence over the object's default.
            visibility: o.visibility_with_version(face),
            // The catalog list shows the latest owner field from the object schema.
            technical_owner: face.and_then(|v| {
                schema
                    .fields
                    .iter()
                    .rev()
                    .find(|f| f.owner)
                    .and_then(|f| v.data.get(f.name)?.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
            }),
            published_version_label: published.map(|v| v.version_label.clone()),
            version_count,
            archived: o.archived_at.is_some(),
        }
    }
}

/// Moderation queue item: object plus version under review.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModerationItem {
    pub object: ObjectSummary,
    pub version: CardVersion,
}

/// A link to an object whose code is not found in the catalog. An external dependency cannot be
/// distinguished automatically from a typo, so the user must verify the value.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttentionItem {
    pub object: ObjectSummary,
    /// Unresolved links in the format “field: value”.
    pub values: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateObjectRequest {
    pub object_type: ObjectType,
    // The server assigns the code when creating an object. The client cannot change it.
    pub name: String,
    pub department: String,
    #[serde(default)]
    pub campus: Option<String>,
    pub owner: String,
    #[serde(default)]
    pub short_description: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateObjectRequest {
    pub name: Option<String>,
    pub department: Option<String>,
    pub campus: Option<String>,
    pub owner: Option<String>,
    pub short_description: Option<String>,
    pub operational_status: Option<OperationalStatus>,
    pub visibility: Option<Visibility>,
    // Bilingual support: flag and translations of object fields (locale → field → value).
    pub bilingual: Option<bool>,
    #[schema(value_type = Option<std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>>)]
    pub translations: Option<Translations>,
}

#[derive(Debug, Deserialize, ToSchema)]
/// Version patch: visibility/translations plus product fields at the top level (their set is
/// described by `GET /api/v1/schema`; keys not in the schema → 400).
#[serde(rename_all = "camelCase")]
pub struct UpdateVersionRequest {
    /// Version visibility (generic—it is part of ACL, not a product field).
    pub visibility: Option<Visibility>,
    /// Translations of free-text fields (locale → field → value).
    #[schema(value_type = Option<std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>>)]
    pub translations: Option<Translations>,
    /// Version fields defined by the application schema: camelCase name and value. The product
    /// schema defines the set, so the DTO does not enumerate them; keys not in the schema are
    /// rejected. `serde(flatten)` preserves the existing request shape (fields at the top level),
    /// so the frontend does not change.
    #[serde(flatten)]
    pub data: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteInput {
    pub section: Option<String>,
    pub body: String,
}

/// Request to perform a version lifecycle action.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActionRequest {
    pub action: VersionAction,
    /// Note (required for the `return` action).
    pub note: Option<NoteInput>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateArtifactRequest {
    pub artifact_type: ArtifactType,
    pub title: String,
    pub url: String,
    pub visibility: Visibility,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateNoteRequest {
    pub section: Option<String>,
    pub body: String,
}

/// Personal access entry for the UI (login, display name, and who granted it and when).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccessEntry {
    pub username: String,
    pub name: String,
    pub granted_by: String,
    pub granted_at: String,
}

/// Personal access entry together with the object it applies to.
///
/// A separate view, not an `AccessEntry` with an extra field: administrators need a SUMMARY of who
/// has access to what across the registry. On an object page, the object is known from the URL; in
/// the summary, it must be named.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ObjectAccessEntry {
    pub object_id: Uuid,
    pub username: String,
    pub name: String,
    pub granted_by: String,
    pub granted_at: String,
}

/// Grant personal access.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GrantAccessRequest {
    pub username: String,
}
