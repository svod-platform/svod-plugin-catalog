//! Доменные типы и порт хранилища каталога (объекты, версии, артефакты, замечания, аудит, делегирование доступа).
//!
//! Переехали из ядра (фаза 6, шаг 3): ядро — это словарь и загрузчик, доменные
//! типы и порты принадлежат тому, кто их определяет. Реализацию порта
//! регистрирует хост в реестре служб (`Platform`), плагин достаёт её по типу.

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

/// Тип объекта — СТРОКОВЫЙ идентификатор из схемы продукта (`ai_service`/`model`
/// у реестра ИИ, `article`/`monograph` у публикаций). Ядро типы не перечисляет:
/// их состав объявляет продукт (`ObjectSchema::object_types`), а валидацию при
/// создании объекта делает каталог. В JSON/БД — та же строка, что и раньше.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(transparent)]
pub struct ObjectType(pub String);

impl ObjectType {
    pub fn new(id: impl Into<String>) -> Self {
        ObjectType(id.into())
    }
    /// Строковый идентификатор типа (совпадает с id в схеме продукта и serde).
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

/// Статус версии карточки (единица автомата состояний).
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
    /// Человекочитаемая подпись (для аудита), в одном ряду с остальными
    /// перечислениями. Аудит пока RU-only — см. docs/roadmap.md.
    pub fn label(self) -> &'static str {
        match self {
            Visibility::Public => "Для всех",
            Visibility::Authenticated => "Для авторизованных",
            Visibility::InternalRestricted => "Ограниченный доступ",
            Visibility::AuthorAdminOnly => "Автор и администраторы",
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
    pub section: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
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
    /// ФИО актора, разрешённое по логину при показе (см. `created_by_name`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub actor_name: Option<String>,
    pub actor_role: String,
    pub occurred_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Версия, которой касается событие, — если оно про версию.
    ///
    /// Нужна для отсечения: `detail` содержит значения полей, а версии видны не
    /// всем, журнал же отдаётся всем, кому виден объект. У событий про объект
    /// целиком (создание, архивирование) версии нет, и это не пропуск.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub version_id: Option<Uuid>,
}

/// Версия карточки: генерик-поля жизненного цикла + ПРОДУКТОВЫЕ поля, которые
/// в JSON лежат на верхнем уровне рядом с ними. Состав продуктовых полей описан
/// эндпоинтом `GET /api/v1/schema` (он же — источник формы на фронте), поэтому
/// здесь они не перечислены.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CardVersion {
    pub id: Uuid,
    pub version_label: String,
    pub status: VersionStatus,
    pub visibility: Visibility,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub based_on_version_id: Option<Uuid>,
    /// Переводы свободнотекстовых полей версии (локаль → поле → значение).
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    #[schema(value_type = Object)]
    pub translations: Translations,
    pub created_by: String,
    /// ФИО автора, разрешённое по логину при ПОКАЗЕ. В базе не хранится: логин
    /// — устойчивая личность, а ФИО меняется (замужество, правка в MDM), и
    /// переписывать из-за этого историю нельзя. Пусто, если справочник людей
    /// человека не знает.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub created_by_name: Option<String>,
    #[schema(value_type = String, format = Date)]
    pub created_at: Date,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date)]
    pub published_at: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date)]
    pub archived_at: Option<Date>,
    pub artifacts: Vec<VersionArtifact>,
    pub notes: Vec<ReviewNote>,
    /// ПРОДУКТОВЫЕ поля версии (фаза 4, шаг 7): карта camelCase-имя → значение.
    /// Ядро их не перечисляет — состав объявляет схема продукта (`ObjectSchema`),
    /// хранятся они в JSONB-колонке `data` (шаг 5). `serde(flatten)` сохраняет
    /// ПРЕЖНЮЮ форму JSON: поля лежат на верхнем уровне версии, как и раньше,
    /// поэтому фронт и внешние потребители изменений не замечают.
    #[serde(flatten)]
    #[schema(ignore)]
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
    /// Кампус/институт (опционально) — из справочника `campus` (домен MDM
    /// «Кампусы/институты», ведётся вручную).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campus: Option<String>,
    pub owner: String,
    pub operational_status: OperationalStatus,
    pub visibility: Visibility,
    pub short_description: String,
    /// Двуязычная карточка: если true, заполнены переводы всех свободнотекстовых
    /// полей объекта ([`TRANSLATABLE_OBJECT_FIELDS`]) и версий.
    pub bilingual: bool,
    /// Переводы свободнотекстовых полей объекта (локаль → поле → значение).
    #[serde(default, skip_serializing_if = "Translations::is_empty")]
    #[schema(value_type = Object)]
    pub translations: Translations,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_published_version_id: Option<Uuid>,
    #[schema(value_type = String, format = Date)]
    pub created_at: Date,
    #[schema(value_type = String, format = Date)]
    pub updated_at: Date,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date)]
    pub archived_at: Option<Date>,
    pub versions: Vec<CardVersion>,
    pub audit: Vec<AuditEvent>,
}

/// Грант персонального доступа на редактирование объекта (делегирование).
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

/// Суб-порт: объекты/каталог (агрегат объект+версии+артефакты+замечания+аудит).
#[async_trait]
pub trait ObjectRepo: Send + Sync {
    async fn list(&self) -> ApiResult<Vec<RegistryObject>>;
    /// Только то, что нужно для выдачи списка; не читает содержимое агрегата целиком.
    async fn list_summaries(
        &self,
        user: &AuthUser,
        schema: &ObjectSchema,
        list: ObjectList<'_>,
    ) -> ApiResult<CatalogPage>;
    async fn get(&self, id: Uuid) -> ApiResult<Option<RegistryObject>>;
    async fn code_exists(&self, code: &str) -> ApiResult<bool>;
    /// Коды объектов, начинающиеся с `prefix` (например, `SVC-2026-`). Грузит только
    /// строки-коды, а не весь агрегат — для генерации следующего порядкового номера.
    async fn codes_with_prefix(&self, prefix: &str) -> ApiResult<Vec<String>>;
    async fn insert(&self, obj: RegistryObject) -> ApiResult<()>;
    /// Полная перезапись агрегата (объект + версии/артефакты/замечания/аудит).
    async fn save(&self, obj: RegistryObject) -> ApiResult<()>;
    /// Полное удаление объекта (каскадом — версии/артефакты/замечания/аудит/доступы).
    /// Возвращает `true`, если объект существовал. Только для админ-раздела.
    async fn delete_object(&self, id: Uuid) -> ApiResult<bool>;
}

/// Суб-порт: персональный доступ к объекту + миграция идентичности (эти операции
/// затрагивают версии/замечания/аудит/доступ, поэтому в одном порту).
/// Что именно просят изменить. Опубликованная версия неизменна, артефакты и
/// видимость правит не всякий — до сих пор человеку оставалось написать
/// администратору, и след этого нигде не оставался.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeRequestKind {
    /// Правка полей опубликованной версии (по итогу — новая версия).
    Version,
    /// Добавить/заменить/снять артефакт.
    Artifact,
    /// Сменить видимость карточки.
    Visibility,
    /// Сменить состояние версии (например, вернуть из архива).
    State,
}

impl ChangeRequestKind {
    pub fn label(self) -> &'static str {
        match self {
            ChangeRequestKind::Version => "Правка версии",
            ChangeRequestKind::Artifact => "Артефакты",
            ChangeRequestKind::Visibility => "Видимость",
            ChangeRequestKind::State => "Состояние версии",
        }
    }
}

/// Состояние запроса. `Applied` отдельно от `Approved`: одобрить и применить —
/// разные события, и по одному «одобрено» нельзя понять, довели ли дело.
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
            ChangeRequestStatus::Open => "Открыт",
            ChangeRequestStatus::Approved => "Одобрен",
            ChangeRequestStatus::Rejected => "Отклонён",
            ChangeRequestStatus::Applied => "Применён",
        }
    }
}

/// Запрос на изменение карточки.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequest {
    pub id: Uuid,
    pub object_id: Uuid,
    /// Версия, к которой относится запрос (у видимости объекта её нет).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_id: Option<Uuid>,
    pub kind: ChangeRequestKind,
    /// Подробности просьбы: состав зависит от вида. Схема продукта их не
    /// описывает — модератор читает их глазами, а применяет штатным действием.
    #[schema(value_type = Object)]
    pub payload: serde_json::Map<String, serde_json::Value>,
    /// Обоснование: без него модератор не может решить, а заявитель — вспомнить.
    pub reason: String,
    pub status: ChangeRequestStatus,
    pub requested_by: String,
    pub requested_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_note: Option<String>,
}

/// Хранение запросов на изменение — отдельный порт, а не часть агрегата объекта:
/// очередь модератора читает их по статусу через все объекты, и складывать их в
/// карточку означало бы вычитывать реестр целиком на каждый показ очереди.
#[async_trait]
pub trait ChangeRequestRepo: Send + Sync {
    /// Создать запрос.
    async fn create_request(&self, req: ChangeRequest) -> ApiResult<ChangeRequest>;
    /// Запросы по объекту (свежие сначала).
    async fn list_requests(&self, object_id: Uuid) -> ApiResult<Vec<ChangeRequest>>;
    /// Открытые запросы по всем объектам — очередь модератора (свежие сначала).
    async fn open_requests(&self) -> ApiResult<Vec<ChangeRequest>>;
    /// Запрос по идентификатору.
    async fn get_request(&self, id: Uuid) -> ApiResult<Option<ChangeRequest>>;
    /// Решение по запросу. `None` — запроса нет.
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
    /// Есть ли персональный грант для конкретного логина.
    async fn has_object_access(&self, object_id: Uuid, login: &str) -> ApiResult<bool>;
    /// Гранты персонального доступа объекта (свежие сначала).
    async fn list_object_access(&self, object_id: Uuid) -> ApiResult<Vec<ObjectAccessGrant>>;
    /// Все гранты сразу — для сводки в администрировании.
    ///
    /// Отдельный метод, а не обход объектов с вызовом `list_object_access`:
    /// объектов шестьсот с лишним, и поштучный обход означал бы столько же
    /// запросов ради одного экрана.
    async fn list_all_access(&self) -> ApiResult<Vec<(Uuid, ObjectAccessGrant)>>;
    /// Выдать доступ (идемпотентно).
    async fn grant_object_access(
        &self,
        object_id: Uuid,
        username: &str,
        granted_by: &str,
    ) -> ApiResult<()>;
    /// Отозвать доступ. true — если был.
    async fn revoke_object_access(&self, object_id: Uuid, username: &str) -> ApiResult<bool>;

    /// Перенести идентичность `from` → `to` (миграция локального логина в ЕЛК):
    /// автор версий/замечаний, актор аудита, персональный доступ. Возвращает число
    /// затронутых записей версий.
    async fn reassign_identity(&self, from: &str, to: &str) -> ApiResult<u64>;
}

/// Пары (ключ поля, базовое RU-значение) переводимых полей версии — ПО СХЕМЕ
/// продукта. Ядро не знает набор полей: он объявлен дескрипторами (`translatable`,
/// `only_for`), а значения читаются обобщённо через [`CardVersion::get_field`].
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
                // Поле не задано — «пусто» (иначе Null дал бы строку "null",
                // и незаполненное поле требовало бы перевода).
                serde_json::Value::Null => String::new(),
                // Список — в том же виде, в каком его правят: значения через
                // запятую. Через `to_string()` пустой список давал бы "[]" —
                // непустую строку, и незаполненное поле требовало бы перевода.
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
    /// Человекочитаемая подпись (для аудита). Аудит пока RU-only — структурная
    /// локализация запланирована (см. docs/roadmap.md, нюанс i18n на сервере).
    pub fn label(self) -> &'static str {
        match self {
            OperationalStatus::Planned => "Планируется",
            OperationalStatus::InDevelopment => "Разработка",
            OperationalStatus::Pilot => "Пилот",
            OperationalStatus::Production => "Эксплуатация",
            OperationalStatus::Suspended => "Приостановлен",
            OperationalStatus::Decommissioned => "Выведен",
            OperationalStatus::Archived => "Архив",
        }
    }
}

impl VersionStatus {
    /// Человекочитаемая подпись статуса версии (для аудита).
    pub fn label(self) -> &'static str {
        match self {
            VersionStatus::Draft => "Черновик",
            VersionStatus::Submitted => "На проверке",
            VersionStatus::InReview => "Проверка",
            VersionStatus::NeedsRework => "На доработку",
            VersionStatus::Approved => "Согласовано",
            VersionStatus::Published => "Опубликовано",
            VersionStatus::Archived => "Архив",
        }
    }
}

impl Default for CardVersion {
    /// Пустая версия: генерик-поля — нейтральные заглушки (перекрываются
    /// вызывающим), продуктовых полей нет вовсе (`data` пуста).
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
    /// Значение продуктового поля по camelCase-имени (обобщённый доступ для
    /// схема-движка: динамическая форма, валидация, хранение). Неизвестное имя
    /// или отсутствующий ключ → `Null`.
    pub fn get_field(&self, name: &str) -> serde_json::Value {
        self.data
            .get(name)
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    }

    /// Записать продуктовое поле по имени. `Null` удаляет ключ (поле «не задано»).
    /// Возвращает `true` — набор полей задаёт схема продукта, а не ядро, поэтому
    /// отказывать по имени здесь нечему (валидация — по схеме, в каталоге).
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
