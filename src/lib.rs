//! `svod-plugin-catalog` — ядро каталога платформы (фаза 4, шаг 6).
//!
//! Общая машинерия учётной карточки для ЛЮБОГО продукта: объекты, версии,
//! жизненный цикл и модерация, артефакты, замечания, персональный доступ, аудит.
//! Конкретные ПОЛЯ объекта крейт не знает — их описывает продуктовая схема
//! (`kernel::domain::schema`), а хранятся они в обобщённом `CardVersion.data`
//! (шаг 5). Поэтому реестр публикаций сядет на этот же крейт, поменяв только схему.
//!
//! Продуктовые зависимости вынесены за швы ядра (шаг 6a): справочник учёток —
//! `kernel::directory`, материализация уведомлений — `kernel::events::notify`,
//! проверка ссылок — `kernel::linkcheck`.
/// Возможности, которые проверяет каталог. Проект решает, каким ролям их выдать.
mod audit_diff;
mod listing;
pub mod pg;
mod schema_sql;
pub mod seed;
pub mod caps {
    /// Заводить объекты и версии.
    pub const CREATE: &str = "object.create";
    /// Модерировать: проверять, согласовывать, публиковать, возвращать.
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

/// Контекст плагина: только СВОИ порты, а не «всё хранилище».
/// Собирается из реестра служб один раз; хендлеры получают его через `FromRef`.
#[derive(Clone)]
pub struct CatalogCtx {
    pub objects: Arc<dyn ObjectRepo>,
    pub grants: Arc<dyn AccessRepo>,
    /// Запросы на изменение — отдельный порт: очередь модератора читает их по
    /// статусу через все объекты, и держать их в агрегате карточки означало бы
    /// вычитывать реестр целиком на каждый показ очереди.
    pub requests: Arc<dyn crate::store::ChangeRequestRepo>,
    /// Состояние приложения: каталог обращается к швам платформы (справочник
    /// людей) — они службы реестра, а не глобальные провайдеры.
    pub platform: AppState,
    /// Схема полей продукта: состав полей карточки, владельческие поля,
    /// переводимость. Берётся из реестра служб, а не из глобала — иначе два
    /// продукта в одном процессе делят одну схему, а код до её установки молча
    /// считает, что полей нет.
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

/// Объекты, версии, связи, аудит и персональный доступ без расширений.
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
            name: "Каталог",
            deps: &[],
            default_enabled: true,
            requires: &[
                Storage::NAME,
                <dyn store::ObjectRepo as Port>::NAME,
                <dyn store::AccessRepo as Port>::NAME,
                <dyn store::ChangeRequestRepo as Port>::NAME,
                ObjectSchema::NAME,
            ],
            provides: &[Self::NAME],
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
        platform.provide(Arc::new(Self::core()));
        Ok(())
    }

    fn openapi(&self) -> Option<utoipa::openapi::OpenApi> {
        Some(<openapi::CoreApi as utoipa::OpenApi>::openapi())
    }

    /// Свои таблицы плагин привозит с собой.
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
            // Сводка доступов по всему реестру (администрирование). Отдельный
            // путь, а не расширение объектного: там доступ владельца, здесь —
            // администратора.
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
            // Переназначение авторства карточек: операция НАД ОБЪЕКТАМИ каталога,
            // поэтому живёт здесь, а не в плагине аутентификации (сцепку прятал
            // общий агрегат хранилища).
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
                    "Подключите CatalogPlugin::core() перед расширением «{}»",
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
    "Модерация версий",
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
    "Согласование запросов на изменение",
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
    "Замечания к версиям",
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
    "Артефакты версий",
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

/// Перенос авторства: объекты переезжают за человеком при смене личности.
struct CatalogAuthorship {
    grants: Arc<dyn store::AccessRepo>,
}

#[async_trait::async_trait]
impl svod_kernel::authorship::Authorship for CatalogAuthorship {
    async fn reassign(&self, from: String, to: String) -> u64 {
        self.grants.reassign_identity(&from, &to).await.unwrap_or(0)
    }
}
