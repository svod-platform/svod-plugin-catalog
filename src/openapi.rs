//! Catalog route and DTO descriptions for OpenAPI.
//!
//! Routes and schemas are declared by whoever creates them; the host only combines them. A new
//! project builds the spec from its own plugins without changing shared code.
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    // A spec section describes whose routes they are; the host should not need to know the names of
    // other sections.
    tags(
        (name = "objects", description = "Catalog object cards"),
        (name = "versions", description = "Card versions and lifecycle"),
        (name = "audit", description = "Event log"),
        (name = "access", description = "Personal access to an object (delegation)"),
    ),
    paths(
        crate::handlers::objects::list_objects,
        crate::handlers::objects::list_catalog_objects,
        crate::handlers::objects::create_object,
        crate::handlers::objects::get_object,
        crate::handlers::objects::update_object,
        crate::handlers::objects::archive_object,
        crate::handlers::objects::unarchive_object,
        crate::handlers::objects::delete_object,
        crate::handlers::versions::create_version,
        crate::handlers::versions::get_version,
        crate::handlers::versions::update_version,
        crate::handlers::versions::delete_version,
        crate::handlers::moderation::get_audit,
        crate::handlers::moderation::attention,
        crate::handlers::access::list_all_access,
        crate::handlers::access::list_access,
        crate::handlers::access::grant_access,
        crate::handlers::access::revoke_access,
        crate::handlers::identity::list_identities,
        crate::handlers::identity::reassign_identity,
    ),
    components(schemas(
        // Role is a core type, but the spec gets it from whoever references it in their schema
        // (`AuditEvent`), not from the product shell.
        svod_kernel::domain::access::Role,
        crate::store::RegistryObject,
        crate::dto::ObjectDetail,
        crate::store::CardVersion,
        crate::store::VersionArtifact,
        crate::store::ReviewNote,
        crate::store::AuditEvent,
        crate::store::ObjectType,
        crate::store::OperationalStatus,
        crate::store::VersionStatus,
        crate::store::Visibility,
        crate::store::ArtifactType,
        crate::store::ArtifactState,
        crate::store::NoteState,
        crate::dto::AttentionItem,
        crate::dto::ObjectSummary,
        crate::dto::CatalogLocale,
        crate::dto::CatalogPage,
        crate::dto::CatalogSort,
        crate::dto::CreateObjectRequest,
        crate::dto::UpdateObjectRequest,
        crate::dto::UpdateVersionRequest,
        crate::dto::AccessEntry,
        crate::dto::ObjectAccessEntry,
        crate::dto::GrantAccessRequest,
        crate::handlers::identity::IdentitySummary,
        crate::handlers::identity::ReassignReq,
        crate::handlers::identity::ReassignResult,
    ))
)]
pub(crate) struct CoreApi;

#[derive(OpenApi)]
#[openapi(
    paths(
        crate::handlers::versions::version_action,
        crate::handlers::moderation::moderation_queue
    ),
    components(schemas(
        crate::dto::ModerationItem,
        crate::dto::NoteInput,
        crate::dto::ActionRequest,
        crate::lifecycle::VersionAction,
    ))
)]
pub(crate) struct ModerationApi;

#[derive(OpenApi)]
#[openapi(
    tags((name = "requests", description = "Card change requests")),
    paths(
        crate::handlers::requests::create_request,
        crate::handlers::requests::list_requests,
        crate::handlers::requests::queue,
        crate::handlers::requests::decide,
    ),
    components(schemas(
        crate::store::ChangeRequest,
        crate::store::ChangeRequestKind,
        crate::store::ChangeRequestStatus,
        crate::handlers::requests::CreateRequestBody,
        crate::handlers::requests::DecisionBody,
    ))
)]
pub(crate) struct RequestsApi;

#[derive(OpenApi)]
#[openapi(
    tags((name = "notes", description = "Review comments and results")),
    paths(crate::handlers::notes::add_note, crate::handlers::notes::resolve_note),
    components(schemas(crate::dto::CreateNoteRequest))
)]
pub(crate) struct NotesApi;

#[derive(OpenApi)]
#[openapi(
    tags((name = "artifacts", description = "Related version artifacts (links)")),
    paths(
        crate::handlers::artifacts::add_artifact,
        crate::handlers::artifacts::check_links,
        crate::handlers::artifacts::delete_artifact,
    ),
    components(schemas(crate::dto::CreateArtifactRequest, crate::handlers::artifacts::ArtifactLinkCheck))
)]
pub(crate) struct ArtifactsApi;

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use serde_json::to_value;

    #[test]
    fn catalog_lifecycle_dates_are_date_only_in_json() -> serde_json::Result<()> {
        let mut object = crate::seed::seed().remove(0);
        let leap_day = date(2024, 2, 29);
        object.created_at = leap_day;
        object.updated_at = date(2024, 3, 1);
        object.archived_at = Some(date(2024, 3, 1));
        let version = &mut object.versions[0];
        version.created_at = leap_day;
        version.published_at = Some(leap_day);
        version.archived_at = None;

        let value = to_value(&object)?;
        assert_eq!(value["createdAt"], "2024-02-29");
        assert_eq!(value["updatedAt"], "2024-03-01");
        assert_eq!(value["archivedAt"], "2024-03-01");
        let version = &value["versions"][0];
        assert_eq!(version["createdAt"], "2024-02-29");
        assert_eq!(version["publishedAt"], "2024-02-29");
        assert!(version.get("archivedAt").is_none());
        Ok(())
    }

    #[test]
    fn catalog_lifecycle_dates_keep_required_and_optional_openapi_types() -> anyhow::Result<()> {
        let api = to_value(CoreApi::openapi())?;
        let schemas = &api["components"]["schemas"];
        for (dto, field, required) in [
            ("RegistryObject", "createdAt", true),
            ("RegistryObject", "updatedAt", true),
            ("RegistryObject", "archivedAt", false),
            ("CardVersion", "createdAt", true),
            ("CardVersion", "publishedAt", false),
            ("CardVersion", "archivedAt", false),
        ] {
            let schema = &schemas[dto];
            let property = &schema["properties"][field];
            assert_eq!(property["format"], "date", "{dto}.{field}");
            assert_eq!(property["type"], "string", "{dto}.{field}");
            assert_eq!(
                schema["required"]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("missing {dto}.required"))?
                    .iter()
                    .any(|value| value == field),
                required,
                "{dto}.{field}",
            );
        }
        Ok(())
    }
}
