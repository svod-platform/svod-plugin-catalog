//! Описание поверхности плагина для OpenAPI (фаза 6, шаг 7).
//!
//! Пути и схемы объявляет тот, кто их создаёт, а хост только склеивает: новый
//! проект собирает спеку из своих плагинов, не правя общий код.
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    // Раздел спеки описывает тот, чьи это маршруты: хост не должен знать
    // названия чужих разделов.
    tags(
        (name = "objects", description = "Карточки объектов учёта"),
        (name = "versions", description = "Версии карточек и жизненный цикл"),
        (name = "artifacts", description = "Связанные артефакты версии (ссылки)"),
        (name = "notes", description = "Замечания и результаты проверки"),
        (name = "audit", description = "Журнал событий"),
        (name = "access", description = "Персональный доступ к объекту (делегирование)"),
        (name = "requests", description = "Запросы на изменение карточки"),
    ),
    paths(
        crate::handlers::objects::list_objects,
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
        crate::handlers::versions::version_action,
        crate::handlers::artifacts::add_artifact,
        crate::handlers::artifacts::check_links,
        crate::handlers::artifacts::delete_artifact,
        crate::handlers::notes::add_note,
        crate::handlers::notes::resolve_note,
        crate::handlers::moderation::get_audit,
        crate::handlers::moderation::moderation_queue,
        crate::handlers::moderation::attention,
        crate::handlers::access::list_all_access,
        crate::handlers::access::list_access,
        crate::handlers::access::grant_access,
        crate::handlers::access::revoke_access,
        crate::handlers::identity::list_identities,
        crate::handlers::identity::reassign_identity,
        crate::handlers::requests::create_request,
        crate::handlers::requests::list_requests,
        crate::handlers::requests::queue,
        crate::handlers::requests::decide,
    ),
    components(schemas(
        // Роль — тип ядра, но в спеку её приносит тот, чья схема на неё
        // ссылается (`AuditEvent`), а не оболочка продукта.
        svod_kernel::domain::access::Role,
        crate::store::RegistryObject,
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
        crate::store::ChangeRequest,
        crate::store::ChangeRequestKind,
        crate::store::ChangeRequestStatus,
        crate::handlers::requests::CreateRequestBody,
        crate::handlers::requests::DecisionBody,
        crate::dto::ObjectSummary,
        crate::dto::ModerationItem,
        crate::dto::CreateObjectRequest,
        crate::dto::UpdateObjectRequest,
        crate::dto::UpdateVersionRequest,
        crate::dto::NoteInput,
        crate::dto::ActionRequest,
        crate::dto::CreateArtifactRequest,
        crate::dto::CreateNoteRequest,
        crate::dto::AccessEntry,
        crate::dto::ObjectAccessEntry,
        crate::dto::GrantAccessRequest,
        crate::lifecycle::VersionAction,
        crate::handlers::identity::IdentitySummary,
        crate::handlers::identity::ReassignReq,
        crate::handlers::identity::ReassignResult,
    ))
)]
pub struct PluginApi;
