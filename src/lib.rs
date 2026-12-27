//! Catalog of objects, versions, moderation, artifacts, comments, access, and audit. The
//! application schema describes version fields; `CardVersion.data` stores their values.
//!
//! The catalog uses core ports to access the user directory, deliver notifications, and validate
//! links.
/// Capabilities checked by the catalog. The project decides which roles receive them.
mod audit_diff;
mod listing;
pub mod pg;
mod schema_sql;
pub mod seed;
pub mod caps {
    /// Create objects and versions.
    pub const CREATE: &str = "object.create";
    /// Moderate: review, approve, publish, and return.
    pub const MODERATE: &str = "object.moderate";
}

pub mod access;
pub mod dto;
pub mod handlers;
pub mod lifecycle;
pub mod openapi;
pub mod store;

#[cfg(test)]
mod tests;

use axum::routing::{delete, get, post};
use svod_kernel::platform::Port;

use svod_kernel::AppState;
use svod_kernel::domain::schema::ObjectSchema;
use svod_kernel::plugin::{Plugin, PluginDep, PluginManifest};
use svod_kernel::storage::Storage;

use std::sync::Arc;

use axum::extract::FromRef;

use crate::store::{AccessRepo, ObjectRepo};

/// Plugin context: only its OWN ports, not “the entire storage.” Built once from the service
/// registry; handlers receive it through `FromRef`.
#[derive(Clone)]
pub struct CatalogCtx {
    pub objects: Arc<dyn ObjectRepo>,
    pub grants: Arc<dyn AccessRepo>,
    /// Change requests have a separate port: the moderator queue reads them by status across all
    /// objects, and storing them in the card aggregate would mean reading the entire registry every
    /// time the queue is displayed.
    pub requests: Arc<dyn crate::store::ChangeRequestRepo>,
    /// Application state: the catalog uses platform seams (the people directory); these are
    /// registry services, not global providers.
    pub platform: AppState,
    /// Product field schema: card fields, ownership fields, and translatability. It comes from the
    /// service registry, not a global; otherwise, two products in one process share a schema, and
    /// code silently assumes there are no fields before the schema is installed.
    pub schema: Arc<ObjectSchema>,
}

impl FromRef<AppState> for CatalogCtx {
    fn from_ref(p: &AppState) -> Self {
        CatalogCtx {
            objects: p.require::<dyn ObjectRepo>(),
            grants: p.require::<dyn AccessRepo>(),
            requests: p.require::<dyn crate::store::ChangeRequestRepo>(),
            schema: p.require::<ObjectSchema>(),
            platform: p.clone(),
        }
    }
}

/// Objects, versions, links, audit, and personal access without extensions.
pub struct CatalogPlugin {
    _private: (),
}

svod_kernel::port!(CatalogPlugin, "CatalogCore");

const OBJECT_CREATED: svod_kernel::events::SystemTopic = svod_kernel::events::SystemTopic {
    source: "svod.catalog",
    topic: "object.created",
    version: 1,
};

impl CatalogPlugin {
    pub const fn core() -> Self {
        Self { _private: () }
    }
}

impl CatalogCtx {
    pub(crate) fn extension_enabled<T: Port>(&self) -> bool {
        self.platform.get::<T>().is_some()
    }
}

struct LiveObjects {
    objects: Arc<dyn ObjectRepo>,
    grants: Arc<dyn AccessRepo>,
    schema: Arc<ObjectSchema>,
}

#[async_trait::async_trait]
impl svod_kernel::events::LiveObjectAccess for LiveObjects {
    async fn visible(
        &self,
        user: &svod_kernel::domain::access::AuthUser,
        object: uuid::Uuid,
        version: Option<uuid::Uuid>,
    ) -> svod_kernel::error::ApiResult<bool> {
        let Some(obj) = self.objects.get(object).await? else {
            return Ok(false);
        };
        let access =
            access::ObjectAccess::with_grants(&obj, user, &self.schema, self.grants.as_ref())
                .await?;
        Ok(access.can_read()
            && (access == access::ObjectAccess::Full
                || version.is_none_or(|id| {
                    obj.version(id)
                        .is_some_and(|v| access.can_read_version(&obj, user, v))
                })))
    }
}

#[async_trait::async_trait]
impl Plugin for CatalogPlugin {
    fn wire(&self, state: &AppState) {
        OBJECT_CREATED.declare(state, || {
            serde_json::json!({
                "type": "object", "required": ["objectId"], "additionalProperties": false,
                "properties": {"objectId": {"type": "string", "format": "uuid"}}
            })
        });
    }

    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: "catalog",
            version: env!("CARGO_PKG_VERSION"),
            kernel: "0.4",
            name: "Catalog",
            deps: &[],
            default_enabled: true,
            requires: &[
                Storage::NAME,
                <dyn store::ObjectRepo as Port>::NAME,
                <dyn store::AccessRepo as Port>::NAME,
                <dyn store::ChangeRequestRepo as Port>::NAME,
                ObjectSchema::NAME,
            ],
            provides: &[
                Self::NAME,
                <dyn svod_kernel::events::LiveObjectAccess>::NAME,
            ],
            features: &["objects"],
        }
    }

    async fn provide_ports(
        &self,
        platform: &mut svod_kernel::platform::Platform,
    ) -> anyhow::Result<()> {
        let storage = platform.require::<Storage>();
        pg::provide(&storage, platform).await?;
        let grants = platform.require::<dyn store::AccessRepo>();
        platform.provide::<dyn svod_kernel::authorship::Authorship>(Arc::new(CatalogAuthorship {
            grants,
        }));
        platform.provide::<dyn svod_kernel::events::LiveObjectAccess>(Arc::new(LiveObjects {
            objects: platform.require::<dyn ObjectRepo>(),
            grants: platform.require::<dyn AccessRepo>(),
            schema: platform.require::<ObjectSchema>(),
        }));
        platform.provide(Arc::new(Self::core()));
        Ok(())
    }

    fn openapi(&self) -> Option<utoipa::openapi::OpenApi> {
        Some(<openapi::CoreApi as utoipa::OpenApi>::openapi())
    }

    /// The plugin brings its own tables.
    fn migrations(&self) -> &'static [svod_kernel::migrations::Migration] {
        schema_sql::MIGRATIONS
    }

    fn routes(&self) -> axum::Router<AppState> {
        use handlers::{access, identity, moderation, objects, versions};
        axum::Router::new()
            .route("/catalog/objects", get(objects::list_catalog_objects))
            .route(
                "/objects",
                get(objects::list_objects).post(objects::create_object),
            )
            .route(
                "/objects/{id}",
                get(objects::get_object)
                    .patch(objects::update_object)
                    .delete(objects::delete_object),
            )
            .route("/objects/{id}/archive", post(objects::archive_object))
            .route("/objects/{id}/unarchive", post(objects::unarchive_object))
            .route("/objects/{id}/audit", get(moderation::get_audit))
            // Access summary across the entire registry (administration). A separate path, not an
            // object-level extension: this is owner access, while that is administrator access.
            .route("/access", get(access::list_all_access))
            .route(
                "/objects/{id}/access",
                get(access::list_access).post(access::grant_access),
            )
            .route(
                "/objects/{id}/access/{username}",
                delete(access::revoke_access),
            )
            .route("/objects/{id}/versions", post(versions::create_version))
            .route(
                "/objects/{id}/versions/{version_id}",
                get(versions::get_version)
                    .patch(versions::update_version)
                    .delete(versions::delete_version),
            )
            .route("/attention", get(moderation::attention))
            // Reassigning card ownership: an operation ON catalog OBJECTS, so it belongs here, not
            // in the authentication plugin (the shared storage aggregate hid the coupling).
            .route("/admin/identities", get(identity::list_identities))
            .route(
                "/admin/identity/reassign",
                post(identity::reassign_identity),
            )
    }
}

const CATALOG: PluginDep = PluginDep {
    id: "catalog",
    version: "0.5",
};

macro_rules! catalog_extension {
    ($plugin:ident, $id:literal, $name:literal, $api:ident, $routes:expr) => {
        pub struct $plugin;

        svod_kernel::port!($plugin, $id);

        #[async_trait::async_trait]
        impl Plugin for $plugin {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: $id,
                    version: env!("CARGO_PKG_VERSION"),
                    kernel: "0.4",
                    name: $name,
                    deps: &[CATALOG],
                    default_enabled: true,
                    requires: &[CatalogPlugin::NAME],
                    provides: &[Self::NAME],
                    features: &[],
                }
            }

            async fn provide_ports(
                &self,
                platform: &mut svod_kernel::platform::Platform,
            ) -> anyhow::Result<()> {
                anyhow::ensure!(
                    platform.get::<CatalogPlugin>().is_some(),
                    "Connect CatalogPlugin::core() before extending “{}”",
                    $id,
                );
                platform.provide(Arc::new(Self));
                Ok(())
            }

            fn openapi(&self) -> Option<utoipa::openapi::OpenApi> {
                Some(<openapi::$api as utoipa::OpenApi>::openapi())
            }

            fn routes(&self) -> axum::Router<AppState> {
                $routes
            }
        }
    };
}

catalog_extension!(
    CatalogModerationPlugin,
    "catalog-moderation",
    "Version moderation",
    ModerationApi,
    axum::Router::new()
        .route("/moderation", get(handlers::moderation::moderation_queue))
        .route(
            "/objects/{id}/versions/{version_id}/actions",
            post(handlers::versions::version_action),
        )
);

catalog_extension!(
    CatalogRequestsPlugin,
    "catalog-requests",
    "Change request approvals",
    RequestsApi,
    axum::Router::new()
        .route(
            "/objects/{id}/requests",
            get(handlers::requests::list_requests).post(handlers::requests::create_request),
        )
        .route("/requests", get(handlers::requests::queue))
        .route(
            "/requests/{request_id}/decision",
            post(handlers::requests::decide)
        )
);

catalog_extension!(
    CatalogNotesPlugin,
    "catalog-notes",
    "Version comments",
    NotesApi,
    axum::Router::new()
        .route(
            "/objects/{id}/versions/{version_id}/notes",
            post(handlers::notes::add_note),
        )
        .route(
            "/objects/{id}/versions/{version_id}/notes/{note_id}/resolve",
            post(handlers::notes::resolve_note),
        )
);

catalog_extension!(
    CatalogArtifactsPlugin,
    "catalog-artifacts",
    "Version artifacts",
    ArtifactsApi,
    axum::Router::new()
        .route(
            "/objects/{id}/versions/{version_id}/artifacts",
            post(handlers::artifacts::add_artifact),
        )
        .route(
            "/objects/{id}/versions/{version_id}/artifacts/check",
            post(handlers::artifacts::check_links),
        )
        .route(
            "/objects/{id}/versions/{version_id}/artifacts/{artifact_id}",
            delete(handlers::artifacts::delete_artifact),
        )
);

/// Ownership transfer: objects move with a person when their identity changes.
struct CatalogAuthorship {
    grants: Arc<dyn store::AccessRepo>,
}

#[async_trait::async_trait]
impl svod_kernel::authorship::Authorship for CatalogAuthorship {
    async fn reassign(&self, from: String, to: String) -> u64 {
        self.grants.reassign_identity(&from, &to).await.unwrap_or(0)
    }
}
