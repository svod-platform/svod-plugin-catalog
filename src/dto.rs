//! Объекты запросов/ответов каталога (utoipa-схемы).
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
    /// Фильтр по типу объекта
    pub object_type: Option<ObjectType>,
    /// Фильтр по эксплуатационному статусу
    pub status: Option<OperationalStatus>,
    /// Только опубликованные (true) / неопубликованные (false)
    pub published: Option<bool>,
    /// Полнотекстовый поиск по названию, коду, владельцу, подразделению
    pub q: Option<String>,
    /// Показывать архивные объекты (только администратору; для админ-раздела «Объекты»)
    pub include_archived: Option<bool>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct CatalogListQuery {
    /// Поиск по названию (в том числе переводу), коду, владельцу, подразделению и кампусу.
    pub q: Option<String>,
    pub object_type: Option<ObjectType>,
    pub status: Option<OperationalStatus>,
    pub published: Option<bool>,
    pub campus: Option<String>,
    pub department: Option<String>,
    /// Действующая видимость: опубликованной версии, иначе последней версии или объекта.
    pub visibility: Option<Visibility>,
    /// Язык выдачи и сортировки по названию. По умолчанию `ru`.
    pub locale: Option<CatalogLocale>,
    /// Порядок выдачи. По умолчанию по названию.
    pub sort: Option<CatalogSort>,
    /// Сколько совпадений пропустить. По умолчанию 0.
    pub offset: Option<usize>,
    /// Размер страницы. По умолчанию 24, ограничивается диапазоном от 1 до 100.
    pub limit: Option<i64>,
    /// Вернуть все совпадения, не применяя `offset` и `limit`.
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
    /// Количество совпадений до разбивки на страницы.
    pub total: usize,
    /// Подразделения по всем доступным неархивным объектам, до фильтрации.
    pub departments: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ObjectDetail {
    #[serde(flatten)]
    pub object: RegistryObject,
    /// Текущий пользователь получил доступ по персональному гранту.
    #[serde(default)]
    pub delegated_access: bool,
}

/// Краткая карточка для списка каталога.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ObjectSummary {
    pub id: Uuid,
    pub code: String,
    pub object_type: ObjectType,
    pub name: String,
    pub bilingual: bool,
    #[serde(skip_serializing_if = "Translations::is_empty")]
    #[schema(value_type = Object)]
    pub translations: Translations,
    pub department: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campus: Option<String>,
    pub owner: String,
    pub operational_status: OperationalStatus,
    pub visibility: Visibility,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub technical_owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_version_label: Option<String>,
    pub version_count: usize,
    /// Объект в архиве (скрыт из каталога; виден только в админ-разделе «Объекты»).
    pub archived: bool,
}

impl ObjectSummary {
    pub fn of(o: &RegistryObject, schema: &ObjectSchema) -> Self {
        // Технический владелец — поле версии; берём из опубликованной, иначе из последней.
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
            // ДЕЙСТВУЮЩАЯ видимость, а не объявленная у объекта. Доступ считается
            // по опубликованной версии (см. `access::ObjectAccess`), и
            // список каталога показывал одно, а работало другое: администратор
            // менял видимость объекта, у остальных не менялось ничего.
            visibility: o.visibility_with_version(face),
            // «Ответственный» для списка каталога: последнее из полей, помеченных в
            // схеме как владельческие (у реестра ИИ это технический владелец).
            // Имён продуктовых полей каталог не знает — берёт их из схемы.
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

/// Элемент очереди модерации: объект + версия на проверке.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModerationItem {
    pub object: ObjectSummary,
    pub version: CardVersion,
}

/// Карточка, где ссылочное поле заполнено не кодом реестра.
///
/// Это не ошибка сама по себе: внешнюю модель карточкой заводить незачем. Но
/// отличить «внешняя зависимость» от «код с опечаткой» машина не может —
/// поэтому список показывается человеку, а не чинится автоматически.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttentionItem {
    pub object: ObjectSummary,
    /// Значения, для которых карточки в реестре нет: «поле: значение».
    pub values: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateObjectRequest {
    pub object_type: ObjectType,
    // Код объекта не принимается от клиента — генерируется на сервере
    // (SVC-ГГГГ-NNN / MDL-ГГГГ-NNN) и неизменяем после создания.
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
    // Двуязычность: флаг и переводы полей объекта (локаль → поле → значение).
    pub bilingual: Option<bool>,
    #[schema(value_type = Option<std::collections::HashMap<String, std::collections::HashMap<String, String>>>)]
    pub translations: Option<Translations>,
}

#[derive(Debug, Deserialize, ToSchema)]
/// Патч версии: видимость/переводы + продуктовые поля на верхнем уровне
/// (их состав описан `GET /api/v1/schema`; неизвестные схеме ключи → 400).
#[serde(rename_all = "camelCase")]
pub struct UpdateVersionRequest {
    /// Видимость версии (генерик — часть ACL, не продуктовое поле).
    pub visibility: Option<Visibility>,
    /// Переводы свободнотекстовых полей (локаль → поле → значение).
    #[schema(value_type = Object)]
    pub translations: Option<Translations>,
    /// ПРОДУКТОВЫЕ поля версии: карта camelCase-имя → значение (фаза 4, шаг 7).
    /// Набор задаёт схема продукта, поэтому DTO их не перечисляет; неизвестные
    /// схеме ключи отвергаются. `serde(flatten)` сохраняет прежнюю форму запроса
    /// (поля на верхнем уровне) — фронт не меняется.
    #[serde(flatten)]
    #[schema(ignore)]
    pub data: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteInput {
    pub section: Option<String>,
    pub body: String,
}

/// Запрос на выполнение действия жизненного цикла версии.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActionRequest {
    pub action: VersionAction,
    /// Замечание (обязательно для действия `return`).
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

/// Запись персонального доступа для UI (логин + отображаемое имя + кто/когда выдал).
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccessEntry {
    pub username: String,
    pub name: String,
    pub granted_by: String,
    pub granted_at: String,
}

/// Персональный доступ вместе с объектом, на который он выдан.
///
/// Отдельный вид, а не `AccessEntry` с припиской: администратору нужна СВОДКА —
/// кому что выдано по всему реестру. На карточке объект известен из адреса, а в
/// сводке его надо назвать.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ObjectAccessEntry {
    pub object_id: Uuid,
    pub username: String,
    pub name: String,
    pub granted_by: String,
    pub granted_at: String,
}

/// Выдача персонального доступа.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GrantAccessRequest {
    pub username: String,
}
