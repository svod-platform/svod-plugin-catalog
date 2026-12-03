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

use axum::routing::{delete, get, post};
use svod_kernel::platform::Port;

use svod_kernel::AppState;
use svod_kernel::domain::schema::ObjectSchema;
use svod_kernel::plugin::{Plugin, PluginManifest};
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

/// Плагин каталога. Базовая машинерия продукта — включён по умолчанию;
/// выключать имеет смысл только в сборке без каталога вообще.
pub struct CatalogPlugin;

#[async_trait::async_trait]
impl Plugin for CatalogPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: "catalog",
            version: env!("CARGO_PKG_VERSION"),
            kernel: "0.3",
            name: "Каталог",
            deps: &[],
            default_enabled: true,
            requires: &[
                Storage::NAME,
                <dyn store::ObjectRepo as Port>::NAME,
                <dyn store::AccessRepo as Port>::NAME,
            ],
            provides: &[],
            features: &["objects"],
        }
    }

    /// Свои таблицы каталога — свои реализации портов (и демо-наполнение).
    async fn provide_ports(
        &self,
        platform: &mut svod_kernel::platform::Platform,
    ) -> anyhow::Result<()> {
        let storage = platform.require::<Storage>();
        pg::provide(&storage, platform).await?;
        // Значения «из жизни» для справочников и перенос авторства знает тот,
        // кто владеет объектами, — каталог. Кладём источники в реестр рядом со
        // своими портами (раньше это были глобальные провайдеры процесса).
        let objects = platform.require::<dyn store::ObjectRepo>();
        platform.provide::<dyn svod_kernel::suggestions::Suggestions>(Arc::new(
            CatalogSuggestions { objects },
        ));
        let grants = platform.require::<dyn store::AccessRepo>();
        platform.provide::<dyn svod_kernel::authorship::Authorship>(Arc::new(CatalogAuthorship {
            grants,
        }));
        Ok(())
    }

    fn openapi(&self) -> Option<utoipa::openapi::OpenApi> {
        Some(<openapi::PluginApi as utoipa::OpenApi>::openapi())
    }

    /// Свои таблицы плагин привозит с собой.
    fn migrations(&self) -> &'static [svod_kernel::migrations::Migration] {
        schema_sql::MIGRATIONS
    }

    fn routes(&self) -> axum::Router<AppState> {
        use handlers::{
            access, artifacts, identity, moderation, notes, objects, requests, versions,
        };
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
            .route(
                "/objects/{id}/versions/{version_id}/actions",
                post(versions::version_action),
            )
            .route(
                "/objects/{id}/versions/{version_id}/artifacts",
                post(artifacts::add_artifact),
            )
            .route(
                "/objects/{id}/versions/{version_id}/artifacts/check",
                post(artifacts::check_links),
            )
            .route(
                "/objects/{id}/versions/{version_id}/artifacts/{artifact_id}",
                delete(artifacts::delete_artifact),
            )
            .route(
                "/objects/{id}/versions/{version_id}/notes",
                post(notes::add_note),
            )
            .route(
                "/objects/{id}/versions/{version_id}/notes/{note_id}/resolve",
                post(notes::resolve_note),
            )
            .route("/moderation", get(moderation::moderation_queue))
            .route("/attention", get(moderation::attention))
            .route(
                "/objects/{id}/requests",
                get(requests::list_requests).post(requests::create_request),
            )
            .route("/requests", get(requests::queue))
            .route("/requests/{request_id}/decision", post(requests::decide))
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

/// Подсказки значений: что уже встречается в карточках.
struct CatalogSuggestions {
    objects: Arc<dyn store::ObjectRepo>,
}

#[async_trait::async_trait]
impl svod_kernel::suggestions::Suggestions for CatalogSuggestions {
    async fn values(&self, kind: &str) -> Vec<String> {
        let objs = self.objects.list().await.unwrap_or_default();
        let mut v: Vec<String> = match kind {
            "department" => objs.iter().map(|o| o.department.clone()).collect(),
            "owner" => objs.iter().map(|o| o.owner.clone()).collect(),
            "campus" => objs.iter().filter_map(|o| o.campus.clone()).collect(),
            "object" => objs.iter().map(|o| o.code.clone()).collect(),
            other => objs
                .iter()
                .flat_map(|o| o.versions.iter())
                .filter_map(|ver| {
                    let field = match other {
                        "deployment_zone" => "deploymentZone",
                        "model_class" => "modelClass",
                        _ => return None,
                    };
                    ver.get_field(field).as_str().map(str::to_string)
                })
                .collect(),
        };
        v.retain(|s| !s.trim().is_empty());
        v.sort();
        v.dedup();
        v
    }
}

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
