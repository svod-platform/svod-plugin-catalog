//! Domain types and the catalog storage port (objects, versions, artifacts, remarks, audit, access
//! delegation).
//!
//! The module gets the port implementation by type from the service registry (`Platform`).

use async_trait::async_trait;
use jiff::civil::{Date, date};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::{CatalogListQuery, CatalogPage, ListQuery};
use svod_kernel::domain::access::AuthUser;
use svod_kernel::domain::models::Translations;
use svod_kernel::domain::schema::ObjectSchema;
use svod_kernel::error::ApiResult;

/// Type identifier from `ObjectSchema::object_types`, such as `resource`. The catalog validates it
/// when creating an object. It is the same string in JSON and the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(transparent)]
pub struct ObjectType(pub String);

impl ObjectType {
    pub fn new(id: impl Into<String>) -> Self {
        ObjectType(id.into())
    }
    /// String type identifier (matches the ID in the product schema and serde).
    pub fn id(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OperationalStatus {
    Planned,
    InDevelopment,
    Pilot,
    Production,
    Suspended,
    Decommissioned,
    Archived,
}

/// Card version status (one state-machine unit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VersionStatus {
    Draft,
    Submitted,
    InReview,
    NeedsRework,
    Approved,
    Published,
    Archived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    Authenticated,
    InternalRestricted,
    AuthorAdminOnly,
}

impl Visibility {
    /// Display label for the audit log.
    pub fn label(self) -> &'static str {
        match self {
            Visibility::Public => "Everyone",
            Visibility::Authenticated => "Authenticated users",
            Visibility::InternalRestricted => "Restricted access",
            Visibility::AuthorAdminOnly => "Author and administrators",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactType {
    Documentation,
    Repository,
    ApiSpec,
    ModelCard,
    TestReport,
    Security,
    Metrics,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactState {
    Added,
    Active,
    Invalid,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoteState {
    Open,
    Resolved,
    Rejected,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VersionArtifact {
    pub id: Uuid,
    pub artifact_type: ArtifactType,
    pub title: String,
    pub url: String,
    pub visibility: Visibility,
    pub state: ArtifactState,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNote {
    pub id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub section: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub field: Option<String>,
    pub body: String,
    pub state: NoteState,
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: Uuid,
    pub action: String,
    pub actor_id: String,
    /// Actor’s full name, resolved from the login at display time (see `created_by_name`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub actor_name: Option<String>,
    pub actor_role: String,
    pub occurred_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub detail: Option<String>,
    /// The version the event concerns, if it concerns a version.
    ///
    /// Needed for filtering: `detail` contains field values, but versions are not visible to
    /// everyone, while the audit log is available to everyone who can see the object. Events about
    /// the object as a whole (creation, archiving) have no version; this is intentional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub version_id: Option<Uuid>,
}

/// Card version: generic lifecycle fields plus PRODUCT fields, stored at the top level of the JSON
/// alongside them. The product fields are defined by the `GET /api/v1/schema` endpoint (also the
/// source for the frontend form), so they are not listed here.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CardVersion {
    pub id: Uuid,
    pub version_label: String,
    pub status: VersionStatus,
    pub visibility: Visibility,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub based_on_version_id: Option<Uuid>,
    /// Translations for version free-text fields (locale → field → value).
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    #[schema(value_type = std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>, required = false)]
    pub translations: Translations,
    pub created_by: String,
    /// Author’s full name, resolved from the login at DISPLAY time. It is not stored in the
    /// database: the login is a stable identity, but the full name can change (marriage, an MDM
    /// correction), and the audit history must not be rewritten for that reason. Empty if the
    /// people directory has no record for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub created_by_name: Option<String>,
    #[schema(value_type = String, format = Date)]
    pub created_at: Date,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date, nullable = false)]
    pub published_at: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date, nullable = false)]
    pub archived_at: Option<Date>,
    pub artifacts: Vec<VersionArtifact>,
    pub notes: Vec<ReviewNote>,
    /// The application schema defines field names in camelCase. Values are stored in the `data`
    /// JSONB column, and `serde(flatten)` emits them at the version’s top level.
    #[serde(flatten)]
    pub data: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegistryObject {
    pub id: Uuid,
    pub code: String,
    pub object_type: ObjectType,
    pub name: String,
    pub department: String,
    /// Optional value from the `campus` directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub campus: Option<String>,
    pub owner: String,
    pub operational_status: OperationalStatus,
    pub visibility: Visibility,
    pub short_description: String,
    /// Bilingual card: if true, translations are populated for all free-text object fields
    /// ([`TRANSLATABLE_OBJECT_FIELDS`]) and versions.
    pub bilingual: bool,
    /// Translations of the object's free-text fields (locale → field → value).
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    #[schema(value_type = std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>, required = false)]
    pub translations: Translations,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub current_published_version_id: Option<Uuid>,
    #[schema(value_type = String, format = Date)]
    pub created_at: Date,
    #[schema(value_type = String, format = Date)]
    pub updated_at: Date,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date, nullable = false)]
    pub archived_at: Option<Date>,
    pub versions: Vec<CardVersion>,
    pub audit: Vec<AuditEvent>,
}

/// Personal access grant to edit an object (delegation).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ObjectAccessGrant {
    pub username: String,
    pub granted_by: String,
    pub granted_at: String,
}

pub enum ObjectList<'a> {
    Legacy(&'a ListQuery),
    Catalog(&'a CatalogListQuery),
}

/// Sub-port: objects/catalog (object aggregate: object + versions + artifacts + comments + audit).
#[async_trait]
pub trait ObjectRepo: Send + Sync {
    async fn list(&self) -> ApiResult<Vec<RegistryObject>>;
    /// Only the data needed to list objects; does not read the full aggregate.
    async fn list_summaries(
        &self,
        user: &AuthUser,
        schema: &ObjectSchema,
        list: ObjectList<'_>,
    ) -> ApiResult<CatalogPage>;
    async fn get(&self, id: Uuid) -> ApiResult<Option<RegistryObject>>;
    async fn code_exists(&self, code: &str) -> ApiResult<bool>;
    /// Only codes with the specified prefix, such as `RES-2026-`. Used to compute the next sequence
    /// number without loading objects.
    async fn codes_with_prefix(&self, prefix: &str) -> ApiResult<Vec<String>>;
    async fn insert(&self, obj: RegistryObject) -> ApiResult<()>;
    /// Replace the entire aggregate (object + versions/artifacts/comments/audit).
    async fn save(&self, obj: RegistryObject) -> ApiResult<()>;
    /// Delete an object and cascade to its versions, artifacts, comments, audit records, and access
    /// grants. Returns `true` if the object existed. For the admin section only.
    async fn delete_object(&self, id: Uuid) -> ApiResult<bool>;
}

/// Sub-port: personal object access and identity migration (these operations affect versions,
/// comments, audit, and access, so they share a port). What the requester wants changed. A
/// published version is immutable, and not everyone can edit artifacts or visibility. Until now, a
/// user had to contact an administrator, with no record of the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeRequestKind {
    /// Edit fields of a published version (resulting in a new version).
    Version,
    /// Add, replace, or remove an artifact.
    Artifact,
    /// Change the card's visibility.
    Visibility,
    /// Change a version's status (for example, restore it from the archive).
    State,
}

impl ChangeRequestKind {
    pub fn label(self) -> &'static str {
        match self {
            ChangeRequestKind::Version => "Edit version",
            ChangeRequestKind::Artifact => "Artifacts",
            ChangeRequestKind::Visibility => "Visibility",
            ChangeRequestKind::State => "Version status",
        }
    }
}

/// Request status. `Applied` is distinct from `Approved`: approving and applying are separate
/// events, and `Approved` alone does not show whether the change was applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeRequestStatus {
    Open,
    Approved,
    Rejected,
    Applied,
}

impl ChangeRequestStatus {
    pub fn label(self) -> &'static str {
        match self {
            ChangeRequestStatus::Open => "Open",
            ChangeRequestStatus::Approved => "Approved",
            ChangeRequestStatus::Rejected => "Rejected",
            ChangeRequestStatus::Applied => "Applied",
        }
    }
}

/// Request to change a card.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequest {
    pub id: Uuid,
    pub object_id: Uuid,
    /// The version the request applies to (object visibility requests have no version).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub version_id: Option<Uuid>,
    pub kind: ChangeRequestKind,
    /// Request details; fields depend on the request type. The product schema does not describe
    /// them: a moderator reviews them manually and applies the change using the standard action.
    pub payload: serde_json::Map<String, serde_json::Value>,
    /// Reason: the moderator needs it to decide, and the requester needs it to remember why.
    pub reason: String,
    pub status: ChangeRequestStatus,
    pub requested_by: String,
    pub requested_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub decided_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub decided_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub decision_note: Option<String>,
}

/// Change requests use a separate port, not the object aggregate: the moderator queue queries
/// requests by status across all objects. Storing requests in each card would require reading the
/// entire registry every time the queue is displayed.
#[async_trait]
pub trait ChangeRequestRepo: Send + Sync {
    /// Create a request.
    async fn create_request(&self, req: ChangeRequest) -> ApiResult<ChangeRequest>;
    /// Requests for an object (newest first).
    async fn list_requests(&self, object_id: Uuid) -> ApiResult<Vec<ChangeRequest>>;
    /// Open requests across all objects—the moderator queue (newest first).
    async fn open_requests(&self) -> ApiResult<Vec<ChangeRequest>>;
    /// Get a request by ID.
    async fn get_request(&self, id: Uuid) -> ApiResult<Option<ChangeRequest>>;
    /// Request decision. `None` means the request does not exist.
    async fn decide_request(
        &self,
        id: Uuid,
        status: ChangeRequestStatus,
        decided_by: &str,
        note: Option<&str>,
    ) -> ApiResult<Option<ChangeRequest>>;
}

#[async_trait]
pub trait AccessRepo: Send + Sync {
    /// Check whether this login has a personal grant for the object.
    async fn has_object_access(&self, object_id: Uuid, login: &str) -> ApiResult<bool>;
    /// Personal access grants for an object (newest first).
    async fn list_object_access(&self, object_id: Uuid) -> ApiResult<Vec<ObjectAccessGrant>>;
    /// All grants at once, for the admin overview.
    ///
    /// A separate method avoids iterating over objects and calling `list_object_access`: there are
    /// over 600 objects, so that approach would make as many queries for one screen.
    async fn list_all_access(&self) -> ApiResult<Vec<(Uuid, ObjectAccessGrant)>>;
    /// Grant access (idempotent).
    async fn grant_object_access(
        &self,
        object_id: Uuid,
        username: &str,
        granted_by: &str,
    ) -> ApiResult<()>;
    /// Revoke access. Returns `true` if the grant existed.
    async fn revoke_object_access(&self, object_id: Uuid, username: &str) -> ApiResult<bool>;

    /// Move data from login `from` to `to` after an account change: version and comment authorship,
    /// audit actor, and personal access. Returns the number of affected version records.
    async fn reassign_identity(&self, from: &str, to: &str) -> ApiResult<u64>;
}

/// Pairs of (field key, base value) for translatable version fields, as defined by the product
/// schema. The core does not know the field set: descriptors declare it (`translatable`,
/// `only_for`), and values are read generically through [`CardVersion::get_field`].
pub fn version_translatable_pairs(
    schema: &svod_kernel::domain::schema::ObjectSchema,
    object_type: &ObjectType,
    v: &CardVersion,
) -> Vec<(&'static str, String)> {
    schema
        .translatable_for(object_type.id())
        .into_iter()
        .map(|name| {
            let val = match v.get_field(name) {
                serde_json::Value::String(s) => s,
                // An unset field means “empty”; otherwise, `Null` would produce the string "null",
                // requiring translation for an unfilled field.
                serde_json::Value::Null => String::new(),
                // Lists use the same format as in the editor: comma-separated values. Calling
                // `to_string()` on an empty list would produce "[]", a nonempty string, and require
                // translation for an unfilled field.
                serde_json::Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                other => other.to_string(),
            };
            (name, val)
        })
        .collect()
}

impl std::fmt::Display for ObjectType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl OperationalStatus {
    /// Display label for the audit log.
    pub fn label(self) -> &'static str {
        match self {
            OperationalStatus::Planned => "Planned",
            OperationalStatus::InDevelopment => "Development",
            OperationalStatus::Pilot => "Pilot",
            OperationalStatus::Production => "In service",
            OperationalStatus::Suspended => "Suspended",
            OperationalStatus::Decommissioned => "Retired",
            OperationalStatus::Archived => "Archived",
        }
    }
}

impl VersionStatus {
    /// Human-readable version status label (for audit).
    pub fn label(self) -> &'static str {
        match self {
            VersionStatus::Draft => "Draft",
            VersionStatus::Submitted => "Under review",
            VersionStatus::InReview => "Review",
            VersionStatus::NeedsRework => "Needs revision",
            VersionStatus::Approved => "Approved",
            VersionStatus::Published => "Published",
            VersionStatus::Archived => "Archived",
        }
    }
}

impl Default for CardVersion {
    /// Empty version: generic fields use neutral placeholders (overridden by the caller); product
    /// fields are absent (`data` is empty).
    fn default() -> Self {
        CardVersion {
            created_by_name: None,
            id: Uuid::nil(),
            version_label: String::new(),
            status: VersionStatus::Draft,
            visibility: Visibility::Public,
            based_on_version_id: None,
            translations: Translations::default(),
            created_by: String::new(),
            created_at: date(1970, 1, 1),
            published_at: None,
            archived_at: None,
            artifacts: Vec::new(),
            notes: Vec::new(),
            data: serde_json::Map::new(),
        }
    }
}

impl CardVersion {
    /// Get a product field by its camelCase name (generic access for the schema engine: dynamic
    /// forms, validation, storage). Unknown name or missing key → `Null`.
    pub fn get_field(&self, name: &str) -> serde_json::Value {
        self.data
            .get(name)
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    }

    /// Set a product field by name. `Null` removes the key (field is “unset”). Returns `true`: the
    /// product schema, not the core, defines the field set, so there is no name to reject here
    /// (validation is handled by the schema in the catalog).
    pub fn set_field(&mut self, name: &str, val: serde_json::Value) -> bool {
        if val.is_null() {
            self.data.remove(name);
        } else {
            self.data.insert(name.to_string(), val);
        }
        true
    }

    pub fn is_field_blank(&self, name: &str) -> bool {
        match self.get_field(name) {
            serde_json::Value::Null => true,
            serde_json::Value::String(s) => s.trim().is_empty(),
            serde_json::Value::Array(a) => a.is_empty(),
            _ => false,
        }
    }
}

impl RegistryObject {
    pub fn version(&self, id: Uuid) -> Option<&CardVersion> {
        self.versions.iter().find(|v| v.id == id)
    }
    pub fn version_mut(&mut self, id: Uuid) -> Option<&mut CardVersion> {
        self.versions.iter_mut().find(|v| v.id == id)
    }
    pub fn published_version(&self) -> Option<&CardVersion> {
        self.current_published_version_id
            .and_then(|id| self.version(id))
    }

    pub(crate) fn visibility_with_version(&self, face: Option<&CardVersion>) -> Visibility {
        face.map_or(self.visibility, |v| v.visibility)
    }
}

svod_kernel::port!(dyn ObjectRepo, "ObjectRepo");

svod_kernel::port!(dyn AccessRepo, "AccessRepo");
svod_kernel::port!(dyn ChangeRequestRepo, "ChangeRequestRepo");
