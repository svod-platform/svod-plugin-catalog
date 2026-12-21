//! Хранение каталога: объекты, версии карточек, артефакты, замечания
//! модерации, журнал изменений и точечные доступы. Свои таблицы, свои запросы.
//!
//! Каталог — общий блок платформы, но не обязательный: проект может не иметь
//! карточек вовсе. Поэтому и порты, и обе реализации принадлежат ему, а не
//! оболочке продукта, где они лежали вперемешку с учётками и очередью MDM.
//!
//! Агрегат (объект + его версии + артефакты + замечания + аудит) пишется и
//! перечитывается целиком — это одна область согласованности, и разносить её
//! между плагинами нельзя.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use diesel::OptionalExtension;
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};
use jiff::{Timestamp, civil::Date};
use uuid::Uuid;

use svod_kernel::datetime::utc_rfc3339;
use svod_kernel::domain::access::AuthUser;
use svod_kernel::domain::schema::ObjectSchema;
use svod_kernel::error::ApiResult;
use svod_kernel::storage::{
    PgPool, Storage, dec, internal, json_to_trans, trans_to_json, try_enc as enc,
};
use svod_kernel::suggestions::Suggestions;

use crate::access::{self, ObjectAccess};
use crate::dto::CatalogPage;
use crate::store::{
    AccessRepo, AuditEvent, CardVersion, ChangeRequest, ChangeRequestRepo, ChangeRequestStatus,
    ObjectAccessGrant, ObjectList, ObjectRepo, RegistryObject, ReviewNote, VersionArtifact,
    Visibility,
};

mod suggestions;

diesel::table! {
registry_objects (id) {
    id -> Uuid,
    code -> Text,
    object_type -> Text,
    name -> Text,
    department -> Text,
    owner -> Text,
    operational_status -> Text,
    visibility -> Text,
    short_description -> Text,
    current_published_version_id -> Nullable<Uuid>,
    created_at -> Date,
    updated_at -> Date,
    archived_at -> Nullable<Date>,
    bilingual -> Bool,
    translations -> Jsonb,
    campus -> Nullable<Text>,
}
}

diesel::table! {
card_versions (id) {
    id -> Uuid,
    object_id -> Uuid,
    seq -> Int4,
    version_label -> Text,
    status -> Text,
    visibility -> Text,
    based_on_version_id -> Nullable<Uuid>,
    created_by -> Text,
    created_at -> Date,
    published_at -> Nullable<Date>,
    archived_at -> Nullable<Date>,
    translations -> Jsonb,
    data -> Jsonb,
}
}

diesel::table! {
version_artifacts (id) {
    id -> Uuid,
    version_id -> Uuid,
    seq -> Int4,
    artifact_type -> Text,
    title -> Text,
    url -> Text,
    visibility -> Text,
    state -> Text,
}
}

diesel::table! {
version_notes (id) {
    id -> Uuid,
    version_id -> Uuid,
    seq -> Int4,
    section -> Nullable<Text>,
    field -> Nullable<Text>,
    body -> Text,
    state -> Text,
    created_by -> Text,
    created_at -> Text,
}
}

diesel::table! {
audit_events (id) {
    id -> Uuid,
    object_id -> Uuid,
    seq -> Int4,
    action -> Text,
    actor_id -> Text,
    actor_role -> Text,
    occurred_at -> Text,
    detail -> Nullable<Text>,
    version_id -> Nullable<Uuid>,
}
}

diesel::table! {
object_access (object_id, username) {
    object_id -> Uuid,
    username -> Text,
    granted_by -> Text,
    granted_at -> Timestamptz,
}
}

diesel::table! {
change_requests (id) {
    id -> Uuid,
    object_id -> Uuid,
    version_id -> Nullable<Uuid>,
    kind -> Text,
    payload -> Jsonb,
    reason -> Text,
    status -> Text,
    requested_by -> Text,
    requested_at -> Timestamptz,
    decided_by -> Nullable<Text>,
    decided_at -> Nullable<Timestamptz>,
    decision_note -> Nullable<Text>,
}
}

// ── Строки таблиц ────────────────────────────────────────────────────────────
// AsChangeset нужен для обновления по конфликту: карточка обновляется, а не
// удаляется и вставляется заново (см. write_aggregate).
#[derive(Queryable, Selectable, Insertable, AsChangeset)]
#[diesel(table_name = registry_objects, check_for_backend(diesel::pg::Pg))]
struct ObjRow {
    id: Uuid,
    code: String,
    object_type: String,
    name: String,
    department: String,
    owner: String,
    operational_status: String,
    visibility: String,
    short_description: String,
    current_published_version_id: Option<Uuid>,
    created_at: Date,
    updated_at: Date,
    archived_at: Option<Date>,
    bilingual: bool,
    translations: serde_json::Value,
    campus: Option<String>,
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = card_versions, check_for_backend(diesel::pg::Pg))]
struct VerRow {
    id: Uuid,
    object_id: Uuid,
    seq: i32,
    version_label: String,
    status: String,
    visibility: String,
    based_on_version_id: Option<Uuid>,
    created_by: String,
    created_at: Date,
    published_at: Option<Date>,
    archived_at: Option<Date>,
    translations: serde_json::Value,
    /// Обобщённое хранилище продуктовых полей версии (camelCase → значение), фаза 4
    /// шаг 5. Единственный источник продуктовых полей: пишется [`version_data`] из
    /// `CardVersion::get_field`, читается через `set_field` (см. `assemble`).
    data: serde_json::Value,
}

// Объект, версия, метка, статус, видимость, автор и значения владельческих полей.
type SummaryVersionRow = (
    Uuid,
    Uuid,
    String,
    String,
    String,
    String,
    Vec<Option<serde_json::Value>>,
);

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = version_artifacts, check_for_backend(diesel::pg::Pg))]
struct ArtRow {
    id: Uuid,
    version_id: Uuid,
    seq: i32,
    artifact_type: String,
    title: String,
    url: String,
    visibility: String,
    state: String,
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = version_notes, check_for_backend(diesel::pg::Pg))]
struct NoteRow {
    id: Uuid,
    version_id: Uuid,
    seq: i32,
    section: Option<String>,
    field: Option<String>,
    body: String,
    state: String,
    created_by: String,
    created_at: String,
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = audit_events, check_for_backend(diesel::pg::Pg))]
struct AuditRow {
    id: Uuid,
    object_id: Uuid,
    seq: i32,
    action: String,
    actor_id: String,
    actor_role: String,
    occurred_at: String,
    detail: Option<String>,
    version_id: Option<Uuid>,
}

/// Строка персонального доступа.
#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = object_access, check_for_backend(diesel::pg::Pg))]
struct AccessRow {
    object_id: Uuid,
    username: String,
    granted_by: String,
    granted_at: Timestamp,
}

/// Строка запроса на изменение.
#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = change_requests, check_for_backend(diesel::pg::Pg))]
struct ReqRow {
    id: Uuid,
    object_id: Uuid,
    version_id: Option<Uuid>,
    kind: String,
    payload: serde_json::Value,
    reason: String,
    status: String,
    requested_by: String,
    requested_at: Timestamp,
    decided_by: Option<String>,
    decided_at: Option<Timestamp>,
    decision_note: Option<String>,
}

fn to_request(r: ReqRow) -> ApiResult<ChangeRequest> {
    Ok(ChangeRequest {
        id: r.id,
        object_id: r.object_id,
        version_id: r.version_id,
        kind: dec(&r.kind)?,
        payload: match r.payload {
            serde_json::Value::Object(m) => m,
            // Не объект — считаем пустым: подробности просьбы не настолько
            // важны, чтобы из-за них не показать сам запрос модератору.
            _ => serde_json::Map::new(),
        },
        reason: r.reason,
        status: dec(&r.status)?,
        requested_by: r.requested_by,
        requested_at: utc_rfc3339(r.requested_at),
        decided_by: r.decided_by,
        decided_at: r.decided_at.map(utc_rfc3339),
        decision_note: r.decision_note,
    })
}

// ── domain -> rows ───────────────────────────────────────────────────────────
fn obj_row(o: &RegistryObject) -> ApiResult<ObjRow> {
    Ok(ObjRow {
        id: o.id,
        code: o.code.clone(),
        object_type: enc(&o.object_type)?,
        name: o.name.clone(),
        department: o.department.clone(),
        campus: o.campus.clone(),
        owner: o.owner.clone(),
        operational_status: enc(&o.operational_status)?,
        visibility: enc(&o.visibility)?,
        short_description: o.short_description.clone(),
        current_published_version_id: o.current_published_version_id,
        created_at: o.created_at,
        updated_at: o.updated_at,
        archived_at: o.archived_at,
        bilingual: o.bilingual,
        translations: trans_to_json(&o.translations),
    })
}

/// Продуктовые поля версии как JSONB-карта camelCase → значение (для колонки `data`,
/// фаза 4 шаг 5). Имена берём из продуктовой схемы, значения — из обобщённого
/// `CardVersion::get_field`. Имена берём из ЗАРЕГИСТРИРОВАННОЙ схемы продукта —
/// одинаково для реестра ИИ и публикаций.
/// Продуктовые поля версии для колонки `data`.
///
/// Со схемой продукта — нормализуем: пишем ровно объявленный набор полей, чтобы
/// мусор из запроса не оседал в базе. БЕЗ схемы пишем как есть: раньше здесь
/// возвращался пустой объект, то есть запись карточки МОЛЧА теряла все
/// продуктовые поля, если схема ещё не поднята (порядок инициализации — вопрос
/// хоста, а хранилище не должно от него зависеть таким образом).
fn version_data(v: &CardVersion, schema: Option<&ObjectSchema>) -> serde_json::Value {
    let Some(schema) = schema else {
        return serde_json::Value::Object(v.data.clone());
    };
    let map: serde_json::Map<String, serde_json::Value> = schema
        .fields
        .iter()
        .map(|f| (f.name.to_string(), v.get_field(f.name)))
        .collect();
    serde_json::Value::Object(map)
}

fn all_rows(
    o: &RegistryObject,
    schema: Option<&ObjectSchema>,
) -> ApiResult<(Vec<VerRow>, Vec<ArtRow>, Vec<NoteRow>, Vec<AuditRow>)> {
    let mut vers = Vec::new();
    let mut arts = Vec::new();
    let mut notes = Vec::new();
    for (vi, v) in o.versions.iter().enumerate() {
        vers.push(VerRow {
            id: v.id,
            object_id: o.id,
            seq: vi as i32,
            version_label: v.version_label.clone(),
            status: enc(&v.status)?,
            visibility: enc(&v.visibility)?,
            based_on_version_id: v.based_on_version_id,
            created_by: v.created_by.clone(),
            created_at: v.created_at,
            published_at: v.published_at,
            archived_at: v.archived_at,
            translations: trans_to_json(&v.translations),
            // Продуктовые поля — единым JSONB (типизированные колонки дропнуты, шаг 5c).
            data: version_data(v, schema),
        });
        for (ai, a) in v.artifacts.iter().enumerate() {
            arts.push(ArtRow {
                id: a.id,
                version_id: v.id,
                seq: ai as i32,
                artifact_type: enc(&a.artifact_type)?,
                title: a.title.clone(),
                url: a.url.clone(),
                visibility: enc(&a.visibility)?,
                state: enc(&a.state)?,
            });
        }
        for (ni, n) in v.notes.iter().enumerate() {
            notes.push(NoteRow {
                id: n.id,
                version_id: v.id,
                seq: ni as i32,
                section: n.section.clone(),
                field: n.field.clone(),
                body: n.body.clone(),
                state: enc(&n.state)?,
                created_by: n.created_by.clone(),
                created_at: n.created_at.clone(),
            });
        }
    }
    let audit = o
        .audit
        .iter()
        .enumerate()
        .map(|(i, e)| AuditRow {
            id: e.id,
            object_id: o.id,
            seq: i as i32,
            action: e.action.clone(),
            actor_id: e.actor_id.clone(),
            actor_role: e.actor_role.clone(),
            occurred_at: e.occurred_at.clone(),
            detail: e.detail.clone(),
            version_id: e.version_id,
        })
        .collect();
    Ok((vers, arts, notes, audit))
}

// ── rows -> domain ───────────────────────────────────────────────────────────
fn to_artifact(r: ArtRow) -> ApiResult<VersionArtifact> {
    Ok(VersionArtifact {
        id: r.id,
        artifact_type: dec(&r.artifact_type)?,
        title: r.title,
        url: r.url,
        visibility: dec(&r.visibility)?,
        state: dec(&r.state)?,
    })
}

fn to_note(r: NoteRow) -> ApiResult<ReviewNote> {
    Ok(ReviewNote {
        id: r.id,
        section: r.section,
        field: r.field,
        body: r.body,
        state: dec(&r.state)?,
        created_by: r.created_by,
        created_at: r.created_at,
    })
}

fn to_audit(r: AuditRow) -> ApiResult<AuditEvent> {
    Ok(AuditEvent {
        actor_name: None,
        id: r.id,
        action: r.action,
        actor_id: r.actor_id,
        actor_role: r.actor_role,
        occurred_at: r.occurred_at,
        detail: r.detail,
        version_id: r.version_id,
    })
}

fn assemble(
    o: ObjRow,
    vers: Vec<VerRow>,
    mut arts: HashMap<Uuid, Vec<VersionArtifact>>,
    mut notes: HashMap<Uuid, Vec<ReviewNote>>,
    audit: Vec<AuditEvent>,
) -> ApiResult<RegistryObject> {
    let mut versions = Vec::with_capacity(vers.len());
    for v in vers {
        // Фаза 4, шаг 5b: продуктовые поля версии восстанавливаются из обобщённого JSONB
        // `data` через `set_field`; из колонок берутся только генерик-поля (идентификатор/
        // метка/статус/видимость/владельцы/зона/даты/переводы). Типизированные продуктовые
        // колонки больше не читаются (дропаются на шаге 5c), но пишутся (dual-write в 5a).
        let mut cv = CardVersion {
            id: v.id,
            version_label: v.version_label,
            status: dec(&v.status)?,
            visibility: dec(&v.visibility)?,
            based_on_version_id: v.based_on_version_id,
            translations: json_to_trans(&v.translations),
            created_by: v.created_by,
            created_at: v.created_at,
            published_at: v.published_at,
            archived_at: v.archived_at,
            artifacts: arts.remove(&v.id).unwrap_or_default(),
            notes: notes.remove(&v.id).unwrap_or_default(),
            ..Default::default()
        };
        if let serde_json::Value::Object(map) = v.data {
            for (k, val) in map {
                cv.set_field(&k, val);
            }
        }
        versions.push(cv);
    }
    assemble_object(o, versions, audit)
}

fn assemble_object(
    o: ObjRow,
    versions: Vec<CardVersion>,
    audit: Vec<AuditEvent>,
) -> ApiResult<RegistryObject> {
    Ok(RegistryObject {
        id: o.id,
        code: o.code,
        object_type: dec(&o.object_type)?,
        name: o.name,
        department: o.department,
        campus: o.campus,
        owner: o.owner,
        operational_status: dec(&o.operational_status)?,
        visibility: dec(&o.visibility)?,
        short_description: o.short_description,
        bilingual: o.bilingual,
        translations: json_to_trans(&o.translations),
        current_published_version_id: o.current_published_version_id,
        created_at: o.created_at,
        updated_at: o.updated_at,
        archived_at: o.archived_at,
        versions,
        audit,
    })
}

fn group<T, K: std::hash::Hash + Eq>(items: Vec<(K, T)>) -> HashMap<K, Vec<T>> {
    let mut m: HashMap<K, Vec<T>> = HashMap::new();
    for (k, v) in items {
        m.entry(k).or_default().push(v);
    }
    m
}

/// Каталог в Postgres.
pub struct PgCatalog {
    pool: PgPool,
    /// Схема продукта: по ней нормализуется набор продуктовых полей версии.
    /// Опциональна — без неё поля пишутся как есть (терять их нельзя).
    schema: Option<Arc<ObjectSchema>>,
}

impl PgCatalog {
    async fn is_empty(&self) -> ApiResult<bool> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let count: i64 = registry_objects::table
            .count()
            .get_result(&mut *conn)
            .await
            .map_err(internal)?;
        Ok(count == 0)
    }

    /// Записать агрегат целиком (при `replace` — с заменой прежних строк).
    async fn write_aggregate(&self, obj: RegistryObject, replace: bool) -> ApiResult<()> {
        let o = obj_row(&obj)?;
        let (vers, arts, notes, audit) = all_rows(&obj, self.schema.as_deref())?;
        let oid = obj.id;
        let mut conn = self.pool.get().await.map_err(internal)?;
        // diesel-async 0.9: transaction принимает нативное async-замыкание (AsyncFnOnce).
        (*conn)
            .transaction::<(), diesel::result::Error, _>(async move |conn| {
                // Карточка ОБНОВЛЯЕТСЯ, а не удаляется и создаётся заново.
                //
                // Раньше здесь стояло `delete` строки объекта — и всё, что
                // ссылается на неё с `ON DELETE CASCADE`, сносилось при каждом
                // сохранении. Запрос на изменение исчезал через миллисекунды
                // после создания: обработчик пишет событие в историю, это
                // сохранение карточки, каскад сносит запрос. Персональные
                // доступы (`object_access`) теряли строки ровно так же — просто
                // этого никто не связывал с правкой карточки.
                //
                // Дочерние строки версий/артефактов/замечаний/истории по-прежнему
                // переписываются целиком: они и есть содержимое агрегата.
                if replace {
                    diesel::delete(audit_events::table.filter(audit_events::object_id.eq(oid)))
                        .execute(conn)
                        .await?;
                    let vids: Vec<Uuid> = card_versions::table
                        .filter(card_versions::object_id.eq(oid))
                        .select(card_versions::id)
                        .load(conn)
                        .await?;
                    if !vids.is_empty() {
                        diesel::delete(
                            version_notes::table
                                .filter(version_notes::version_id.eq_any(vids.clone())),
                        )
                        .execute(conn)
                        .await?;
                        diesel::delete(
                            version_artifacts::table
                                .filter(version_artifacts::version_id.eq_any(vids)),
                        )
                        .execute(conn)
                        .await?;
                    }
                    diesel::delete(card_versions::table.filter(card_versions::object_id.eq(oid)))
                        .execute(conn)
                        .await?;
                }
                diesel::insert_into(registry_objects::table)
                    .values(&o)
                    .on_conflict(registry_objects::id)
                    .do_update()
                    .set(&o)
                    .execute(conn)
                    .await?;
                if !vers.is_empty() {
                    diesel::insert_into(card_versions::table)
                        .values(&vers)
                        .execute(conn)
                        .await?;
                }
                if !arts.is_empty() {
                    diesel::insert_into(version_artifacts::table)
                        .values(&arts)
                        .execute(conn)
                        .await?;
                }
                if !notes.is_empty() {
                    diesel::insert_into(version_notes::table)
                        .values(&notes)
                        .execute(conn)
                        .await?;
                }
                if !audit.is_empty() {
                    diesel::insert_into(audit_events::table)
                        .values(&audit)
                        .execute(conn)
                        .await?;
                }
                Ok(())
            })
            .await
            .map_err(internal)
    }
}

#[async_trait]
impl ObjectRepo for PgCatalog {
    async fn list(&self) -> ApiResult<Vec<RegistryObject>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let objs: Vec<ObjRow> = registry_objects::table
            .select(ObjRow::as_select())
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        let oids: Vec<Uuid> = objs.iter().map(|o| o.id).collect();

        let vers: Vec<VerRow> = card_versions::table
            .filter(card_versions::object_id.eq_any(&oids))
            .select(VerRow::as_select())
            .order((card_versions::object_id, card_versions::seq.asc()))
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        let vids: Vec<Uuid> = vers.iter().map(|v| v.id).collect();

        let arts: Vec<ArtRow> = version_artifacts::table
            .filter(version_artifacts::version_id.eq_any(&vids))
            .select(ArtRow::as_select())
            .order((version_artifacts::version_id, version_artifacts::seq.asc()))
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        let notes: Vec<NoteRow> = version_notes::table
            .filter(version_notes::version_id.eq_any(&vids))
            .select(NoteRow::as_select())
            .order((version_notes::version_id, version_notes::seq.asc()))
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        let audit: Vec<AuditRow> = audit_events::table
            .filter(audit_events::object_id.eq_any(&oids))
            .select(AuditRow::as_select())
            .order((audit_events::object_id, audit_events::seq.asc()))
            .load(&mut *conn)
            .await
            .map_err(internal)?;

        let arts_pairs: Vec<(Uuid, VersionArtifact)> = arts
            .into_iter()
            .map(|r| {
                let vid = r.version_id;
                to_artifact(r).map(|a| (vid, a))
            })
            .collect::<ApiResult<_>>()?;
        let notes_pairs: Vec<(Uuid, ReviewNote)> = notes
            .into_iter()
            .map(|r| {
                let vid = r.version_id;
                to_note(r).map(|n| (vid, n))
            })
            .collect::<ApiResult<_>>()?;
        let mut arts_map = group(arts_pairs);
        let mut notes_map = group(notes_pairs);

        let mut audit_by_obj: HashMap<Uuid, Vec<AuditEvent>> = HashMap::new();
        for r in audit {
            let oid = r.object_id;
            audit_by_obj.entry(oid).or_default().push(to_audit(r)?);
        }
        let mut vers_by_obj: HashMap<Uuid, Vec<VerRow>> = HashMap::new();
        for v in vers {
            vers_by_obj.entry(v.object_id).or_default().push(v);
        }

        let mut out = Vec::with_capacity(objs.len());
        for o in objs {
            let oid = o.id;
            let vlist = vers_by_obj.remove(&oid).unwrap_or_default();
            let vids: Vec<Uuid> = vlist.iter().map(|v| v.id).collect();
            let mut a_sub = HashMap::new();
            let mut n_sub = HashMap::new();
            for vid in &vids {
                if let Some(x) = arts_map.remove(vid) {
                    a_sub.insert(*vid, x);
                }
                if let Some(x) = notes_map.remove(vid) {
                    n_sub.insert(*vid, x);
                }
            }
            let aud = audit_by_obj.remove(&oid).unwrap_or_default();
            out.push(assemble(o, vlist, a_sub, n_sub, aud)?);
        }
        Ok(out)
    }

    async fn list_summaries(
        &self,
        user: &AuthUser,
        schema: &ObjectSchema,
        list: ObjectList<'_>,
    ) -> ApiResult<CatalogPage> {
        use diesel::dsl::sql;
        use diesel::sql_types::{Array, Bool, Jsonb, Nullable, Text};

        let show_archived = list.show_archived(user);
        let owner_fields = schema.owner_fields();
        let staff = access::is_staff(user);
        let login = access::delegation_login(user);
        let visible_grades = [
            Visibility::Public,
            Visibility::Authenticated,
            Visibility::InternalRestricted,
            Visibility::AuthorAdminOnly,
        ]
        .iter()
        .filter(|&&v| access::can_see(user, v))
        .map(enc)
        .collect::<ApiResult<Vec<_>>>()?;
        let granted = || {
            sql::<Bool>(
                "EXISTS (SELECT 1 FROM object_access \
                 WHERE object_access.object_id = registry_objects.id AND object_access.username = ",
            )
            .bind::<Nullable<Text>, _>(login)
            .sql(")")
        };
        let (objs, vers) = {
            let mut conn = self.pool.get().await.map_err(internal)?;
            // Объекты, версии и гранты читаются из одного снимка.
            conn.build_transaction()
                .repeatable_read()
                .read_only()
                .run::<_, diesel::result::Error, _>(async |conn| {
                    let mut query = registry_objects::table.into_boxed();
                    if !show_archived {
                        query = query.filter(registry_objects::archived_at.is_null());
                    }
                    // Отсекаем невидимые карточки сразу: поиск, сортировка, фасеты
                    // и страницы ниже работают только с разрешённым набором.
                    if !staff {
                        let published = sql::<Bool>(
                            "EXISTS (SELECT 1 FROM card_versions AS published \
                             WHERE published.object_id = registry_objects.id \
                             AND published.id = registry_objects.current_published_version_id \
                             AND published.visibility = ANY(",
                        )
                        .bind::<Array<Text>, _>(&visible_grades)
                        .sql("))");
                        if user.is_guest() {
                            query = query.filter(published);
                        } else {
                            let name_matches = !user.name.trim().is_empty();
                            let owned = sql::<Bool>("((")
                                .bind::<Bool, _>(name_matches)
                                .sql(" AND registry_objects.owner = ")
                                .bind::<Text, _>(user.name.as_str())
                                .sql(") OR EXISTS (SELECT 1 FROM card_versions AS owned \
                                      WHERE owned.object_id = registry_objects.id AND (owned.created_by = ")
                                .bind::<Text, _>(user.sub.as_str())
                                .sql(" OR (")
                                .bind::<Bool, _>(name_matches)
                                .sql(" AND EXISTS (SELECT 1 FROM unnest(")
                                .bind::<Array<Text>, _>(owner_fields.as_slice())
                                .sql(") AS fields(field) WHERE owned.data -> fields.field = to_jsonb(")
                                .bind::<Text, _>(user.name.as_str())
                                .sql("::text))))))");
                            query = query.filter(published.or(owned).or(granted()));
                        }
                    }
                    let objs: Vec<(ObjRow, bool)> =
                        query.select((ObjRow::as_select(), granted())).load(conn).await?;
                    if objs.is_empty() {
                        return Ok((objs, Vec::new()));
                    }
                    let ids: Vec<_> = objs.iter().map(|(o, _)| o.id).collect();
                    let owners = sql::<Array<Nullable<Jsonb>>>(
                        "ARRAY(SELECT card_versions.data -> field FROM unnest(",
                    )
                    .bind::<Array<Text>, _>(owner_fields.as_slice())
                    .sql(") WITH ORDINALITY AS fields(field, ord) ORDER BY ord)");
                    let vers: Vec<SummaryVersionRow> = card_versions::table
                        .filter(card_versions::object_id.eq_any(ids))
                        .select((
                            card_versions::object_id,
                            card_versions::id,
                            card_versions::version_label,
                            card_versions::status,
                            card_versions::visibility,
                            card_versions::created_by,
                            owners,
                        ))
                        .order((card_versions::object_id, card_versions::seq.asc()))
                        .load(conn)
                        .await?;
                    Ok((objs, vers))
                })
                .await
                .map_err(internal)?
        };

        // Неполные агрегаты остаются внутри этого метода. Они содержат только
        // данные для проверки доступа и построения ObjectSummary.
        let mut versions: HashMap<Uuid, Vec<CardVersion>> = HashMap::new();
        for (object_id, id, version_label, status, visibility, created_by, owners) in vers {
            let data = owner_fields
                .iter()
                .zip(owners)
                .filter_map(|(&field, value)| {
                    let value = value?;
                    value.is_string().then(|| (field.to_owned(), value))
                })
                .collect();
            versions.entry(object_id).or_default().push(CardVersion {
                id,
                version_label,
                status: dec(&status)?,
                visibility: dec(&visibility)?,
                created_by,
                data,
                ..Default::default()
            });
        }
        let objects = objs
            .into_iter()
            .map(|(o, granted)| {
                let versions = versions.remove(&o.id).unwrap_or_default();
                let obj = assemble_object(o, versions, Vec::new())?;
                let access = ObjectAccess::for_user(&obj, user, schema, || granted);
                Ok((obj, access))
            })
            .collect::<ApiResult<Vec<_>>>()?;
        list.read(objects.iter().map(|(o, access)| (o, *access)), user, schema)
    }

    async fn get(&self, id: Uuid) -> ApiResult<Option<RegistryObject>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let obj: Option<ObjRow> = registry_objects::table
            .find(id)
            .select(ObjRow::as_select())
            .first(&mut *conn)
            .await
            .optional()
            .map_err(internal)?;
        let Some(obj) = obj else { return Ok(None) };

        let vers: Vec<VerRow> = card_versions::table
            .filter(card_versions::object_id.eq(id))
            .select(VerRow::as_select())
            .order(card_versions::seq.asc())
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        let vids: Vec<Uuid> = vers.iter().map(|v| v.id).collect();

        let arts: Vec<ArtRow> = version_artifacts::table
            .filter(version_artifacts::version_id.eq_any(&vids))
            .select(ArtRow::as_select())
            .order((version_artifacts::version_id, version_artifacts::seq.asc()))
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        let notes: Vec<NoteRow> = version_notes::table
            .filter(version_notes::version_id.eq_any(&vids))
            .select(NoteRow::as_select())
            .order((version_notes::version_id, version_notes::seq.asc()))
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        let audit: Vec<AuditRow> = audit_events::table
            .filter(audit_events::object_id.eq(id))
            .select(AuditRow::as_select())
            .order(audit_events::seq.asc())
            .load(&mut *conn)
            .await
            .map_err(internal)?;

        let arts_map = group(
            arts.into_iter()
                .map(|r| {
                    let vid = r.version_id;
                    to_artifact(r).map(|a| (vid, a))
                })
                .collect::<ApiResult<Vec<_>>>()?,
        );
        let notes_map = group(
            notes
                .into_iter()
                .map(|r| {
                    let vid = r.version_id;
                    to_note(r).map(|n| (vid, n))
                })
                .collect::<ApiResult<Vec<_>>>()?,
        );
        let audit: Vec<AuditEvent> = audit.into_iter().map(to_audit).collect::<ApiResult<_>>()?;

        Ok(Some(assemble(obj, vers, arts_map, notes_map, audit)?))
    }

    async fn code_exists(&self, code: &str) -> ApiResult<bool> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let n: i64 = registry_objects::table
            .filter(registry_objects::code.eq(code))
            .count()
            .get_result(&mut *conn)
            .await
            .map_err(internal)?;
        Ok(n > 0)
    }

    async fn codes_with_prefix(&self, prefix: &str) -> ApiResult<Vec<String>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        // Префиксы генерируются нами (`SVC-2026-`/`MDL-2026-`) и не содержат
        // спецсимволов LIKE (%/_), поэтому шаблон безопасно склеивается напрямую.
        let pattern = format!("{prefix}%");
        let codes: Vec<String> = registry_objects::table
            .filter(registry_objects::code.like(pattern))
            .select(registry_objects::code)
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        Ok(codes)
    }

    async fn insert(&self, obj: RegistryObject) -> ApiResult<()> {
        self.write_aggregate(obj, false).await
    }

    async fn save(&self, obj: RegistryObject) -> ApiResult<()> {
        self.write_aggregate(obj, true).await
    }

    async fn delete_object(&self, id: Uuid) -> ApiResult<bool> {
        // Дочерние таблицы (версии/артефакты/замечания/аудит/доступы) — ON DELETE CASCADE.
        let mut conn = self.pool.get().await.map_err(internal)?;
        let n = diesel::delete(registry_objects::table.find(id))
            .execute(&mut *conn)
            .await
            .map_err(internal)?;
        Ok(n > 0)
    }
}

#[async_trait]
impl ChangeRequestRepo for PgCatalog {
    async fn create_request(&self, req: ChangeRequest) -> ApiResult<ChangeRequest> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let row: ReqRow = diesel::insert_into(change_requests::table)
            .values((
                change_requests::id.eq(req.id),
                change_requests::object_id.eq(req.object_id),
                change_requests::version_id.eq(req.version_id),
                change_requests::kind.eq(enc(&req.kind)?),
                change_requests::payload.eq(serde_json::Value::Object(req.payload.clone())),
                change_requests::reason.eq(&req.reason),
                change_requests::status.eq(enc(&req.status)?),
                change_requests::requested_by.eq(&req.requested_by),
            ))
            .returning(ReqRow::as_select())
            .get_result(&mut *conn)
            .await
            .map_err(internal)?;
        to_request(row)
    }

    async fn list_requests(&self, object_id: Uuid) -> ApiResult<Vec<ChangeRequest>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let rows: Vec<ReqRow> = change_requests::table
            .filter(change_requests::object_id.eq(object_id))
            .select(ReqRow::as_select())
            .order(change_requests::requested_at.desc())
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        rows.into_iter().map(to_request).collect()
    }

    async fn open_requests(&self) -> ApiResult<Vec<ChangeRequest>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let rows: Vec<ReqRow> = change_requests::table
            .filter(change_requests::status.eq(enc(&ChangeRequestStatus::Open)?))
            .select(ReqRow::as_select())
            .order(change_requests::requested_at.desc())
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        rows.into_iter().map(to_request).collect()
    }

    async fn get_request(&self, id: Uuid) -> ApiResult<Option<ChangeRequest>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let row: Option<ReqRow> = change_requests::table
            .find(id)
            .select(ReqRow::as_select())
            .first(&mut *conn)
            .await
            .optional()
            .map_err(internal)?;
        row.map(to_request).transpose()
    }

    async fn decide_request(
        &self,
        id: Uuid,
        status: ChangeRequestStatus,
        decided_by: &str,
        note: Option<&str>,
    ) -> ApiResult<Option<ChangeRequest>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let row: Option<ReqRow> = diesel::update(change_requests::table.find(id))
            .set((
                change_requests::status.eq(enc(&status)?),
                change_requests::decided_by.eq(Some(decided_by)),
                change_requests::decided_at.eq(Some(Timestamp::now())),
                change_requests::decision_note.eq(note),
            ))
            .returning(ReqRow::as_select())
            .get_result(&mut *conn)
            .await
            .optional()
            .map_err(internal)?;
        row.map(to_request).transpose()
    }
}

#[async_trait]
impl AccessRepo for PgCatalog {
    async fn has_object_access(&self, object_id: Uuid, login: &str) -> ApiResult<bool> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        diesel::select(diesel::dsl::exists(
            object_access::table.find((object_id, login)),
        ))
        .get_result(&mut *conn)
        .await
        .map_err(internal)
    }

    async fn list_all_access(&self) -> ApiResult<Vec<(Uuid, ObjectAccessGrant)>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let rows: Vec<AccessRow> = object_access::table
            .select(AccessRow::as_select())
            .order(object_access::granted_at.desc())
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.object_id,
                    ObjectAccessGrant {
                        username: r.username,
                        granted_by: r.granted_by,
                        granted_at: utc_rfc3339(r.granted_at),
                    },
                )
            })
            .collect())
    }

    async fn list_object_access(&self, object_id: Uuid) -> ApiResult<Vec<ObjectAccessGrant>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let rows: Vec<AccessRow> = object_access::table
            .filter(object_access::object_id.eq(object_id))
            .select(AccessRow::as_select())
            .order(object_access::granted_at.desc())
            .load(&mut *conn)
            .await
            .map_err(internal)?;
        Ok(rows
            .into_iter()
            .map(|r| ObjectAccessGrant {
                username: r.username,
                granted_by: r.granted_by,
                granted_at: utc_rfc3339(r.granted_at),
            })
            .collect())
    }

    async fn grant_object_access(
        &self,
        object_id: Uuid,
        username: &str,
        granted_by: &str,
    ) -> ApiResult<()> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        diesel::insert_into(object_access::table)
            .values((
                object_access::object_id.eq(object_id),
                object_access::username.eq(username),
                object_access::granted_by.eq(granted_by),
            ))
            .on_conflict((object_access::object_id, object_access::username))
            .do_nothing()
            .execute(&mut *conn)
            .await
            .map_err(internal)?;
        Ok(())
    }

    async fn revoke_object_access(&self, object_id: Uuid, username: &str) -> ApiResult<bool> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let n = diesel::delete(
            object_access::table
                .filter(object_access::object_id.eq(object_id))
                .filter(object_access::username.eq(username)),
        )
        .execute(&mut *conn)
        .await
        .map_err(internal)?;
        Ok(n > 0)
    }

    async fn reassign_identity(&self, from: &str, to: &str) -> ApiResult<u64> {
        use diesel::sql_types::Text;
        let mut conn = self.pool.get().await.map_err(internal)?;
        let (f, t) = (from.to_string(), to.to_string());
        let changed = (*conn)
            .transaction::<i64, diesel::result::Error, _>(async move |c| {
                let n = diesel::sql_query(
                    "UPDATE card_versions SET created_by = $2 WHERE created_by = $1",
                )
                .bind::<Text, _>(f.clone())
                .bind::<Text, _>(t.clone())
                .execute(c)
                .await? as i64;
                diesel::sql_query("UPDATE version_notes SET created_by = $2 WHERE created_by = $1")
                    .bind::<Text, _>(f.clone())
                    .bind::<Text, _>(t.clone())
                    .execute(c)
                    .await?;
                diesel::sql_query("UPDATE audit_events SET actor_id = $2 WHERE actor_id = $1")
                    .bind::<Text, _>(f.clone())
                    .bind::<Text, _>(t.clone())
                    .execute(c)
                    .await?;
                // dedup, чтобы UPDATE не упал на PK (object_id, username)
                diesel::sql_query(
                    "DELETE FROM object_access WHERE username = $1 \
                     AND object_id IN (SELECT object_id FROM object_access WHERE username = $2)",
                )
                .bind::<Text, _>(f.clone())
                .bind::<Text, _>(t.clone())
                .execute(c)
                .await?;
                diesel::sql_query("UPDATE object_access SET username = $2 WHERE username = $1")
                    .bind::<Text, _>(f.clone())
                    .bind::<Text, _>(t.clone())
                    .execute(c)
                    .await?;
                Ok(n)
            })
            .await
            .map_err(internal)?;
        Ok(changed.max(0) as u64)
    }
}

/// Каталог в памяти.
#[derive(Default)]
pub struct MemCatalog {
    objects: RwLock<Vec<RegistryObject>>,
    access: RwLock<Vec<(Uuid, ObjectAccessGrant)>>,
    /// Запросы на изменение. Порядок вставки — как в базе; выдача
    /// переворачивается, чтобы «свежие сначала» совпадало с SQL.
    requests: RwLock<Vec<ChangeRequest>>,
}

#[async_trait]
impl ObjectRepo for MemCatalog {
    async fn list(&self) -> ApiResult<Vec<RegistryObject>> {
        Ok(self.objects.read().map_err(internal)?.clone())
    }
    async fn list_summaries(
        &self,
        user: &AuthUser,
        schema: &ObjectSchema,
        list: ObjectList<'_>,
    ) -> ApiResult<CatalogPage> {
        let objects = self.objects.read().map_err(internal)?;
        let grants = self.access.read().map_err(internal)?;
        let delegated: HashSet<_> = grants
            .iter()
            .filter(|(_, grant)| !user.is_guest() && grant.username == user.sub)
            .map(|(id, _)| *id)
            .collect();
        list.read(
            objects.iter().map(|object| {
                let access =
                    ObjectAccess::for_user(object, user, schema, || delegated.contains(&object.id));
                (object, access)
            }),
            user,
            schema,
        )
    }
    async fn get(&self, id: Uuid) -> ApiResult<Option<RegistryObject>> {
        Ok(self
            .objects
            .read()
            .map_err(internal)?
            .iter()
            .find(|o| o.id == id)
            .cloned())
    }
    async fn code_exists(&self, code: &str) -> ApiResult<bool> {
        let objects = self.objects.read().map_err(internal)?;
        Ok(objects.iter().any(|o| o.code == code))
    }
    async fn codes_with_prefix(&self, prefix: &str) -> ApiResult<Vec<String>> {
        Ok(self
            .objects
            .read()
            .map_err(internal)?
            .iter()
            .map(|o| o.code.clone())
            .filter(|c| c.starts_with(prefix))
            .collect())
    }
    async fn insert(&self, obj: RegistryObject) -> ApiResult<()> {
        self.objects.write().map_err(internal)?.push(obj);
        Ok(())
    }
    async fn save(&self, obj: RegistryObject) -> ApiResult<()> {
        let mut g = self.objects.write().map_err(internal)?;
        match g.iter_mut().find(|o| o.id == obj.id) {
            Some(slot) => *slot = obj,
            None => g.push(obj),
        }
        Ok(())
    }

    async fn delete_object(&self, id: Uuid) -> ApiResult<bool> {
        let mut g = self.objects.write().map_err(internal)?;
        let before = g.len();
        g.retain(|o| o.id != id);
        Ok(g.len() != before)
    }
}

#[async_trait]
impl ChangeRequestRepo for MemCatalog {
    async fn create_request(&self, req: ChangeRequest) -> ApiResult<ChangeRequest> {
        self.requests.write().map_err(internal)?.push(req.clone());
        Ok(req)
    }

    async fn list_requests(&self, object_id: Uuid) -> ApiResult<Vec<ChangeRequest>> {
        Ok(self
            .requests
            .read()
            .map_err(internal)?
            .iter()
            .rev()
            .filter(|r| r.object_id == object_id)
            .cloned()
            .collect())
    }

    async fn open_requests(&self) -> ApiResult<Vec<ChangeRequest>> {
        Ok(self
            .requests
            .read()
            .map_err(internal)?
            .iter()
            .rev()
            .filter(|r| r.status == ChangeRequestStatus::Open)
            .cloned()
            .collect())
    }

    async fn get_request(&self, id: Uuid) -> ApiResult<Option<ChangeRequest>> {
        Ok(self
            .requests
            .read()
            .map_err(internal)?
            .iter()
            .find(|r| r.id == id)
            .cloned())
    }

    async fn decide_request(
        &self,
        id: Uuid,
        status: ChangeRequestStatus,
        decided_by: &str,
        note: Option<&str>,
    ) -> ApiResult<Option<ChangeRequest>> {
        let mut g = self.requests.write().map_err(internal)?;
        let Some(r) = g.iter_mut().find(|r| r.id == id) else {
            return Ok(None);
        };
        r.status = status;
        r.decided_by = Some(decided_by.to_string());
        // Формат тот же, что у Postgres-реализации: иначе conformance-набор
        // ловил бы расхождение там, где его нет по смыслу.
        r.decided_at = Some(utc_rfc3339(Timestamp::now()));
        r.decision_note = note.map(str::to_string);
        Ok(Some(r.clone()))
    }
}

#[async_trait]
impl AccessRepo for MemCatalog {
    async fn has_object_access(&self, object_id: Uuid, login: &str) -> ApiResult<bool> {
        Ok(self
            .access
            .read()
            .map_err(internal)?
            .iter()
            .any(|(id, grant)| *id == object_id && grant.username == login))
    }

    async fn list_all_access(&self) -> ApiResult<Vec<(Uuid, ObjectAccessGrant)>> {
        Ok(self.access.read().map_err(internal)?.clone())
    }

    async fn list_object_access(&self, object_id: Uuid) -> ApiResult<Vec<ObjectAccessGrant>> {
        Ok(self
            .access
            .read()
            .map_err(internal)?
            .iter()
            .filter(|(oid, _)| *oid == object_id)
            .map(|(_, g)| g.clone())
            .collect())
    }
    async fn grant_object_access(
        &self,
        object_id: Uuid,
        username: &str,
        granted_by: &str,
    ) -> ApiResult<()> {
        let mut g = self.access.write().map_err(internal)?;
        if g.iter()
            .any(|(oid, x)| *oid == object_id && x.username == username)
        {
            return Ok(()); // идемпотентно
        }
        g.push((
            object_id,
            ObjectAccessGrant {
                username: username.to_string(),
                granted_by: granted_by.to_string(),
                granted_at: utc_rfc3339(Timestamp::now()),
            },
        ));
        Ok(())
    }
    async fn reassign_identity(&self, from: &str, to: &str) -> ApiResult<u64> {
        let mut changed = 0u64;
        {
            let mut objs = self.objects.write().map_err(internal)?;
            for o in objs.iter_mut() {
                let mut touched = false;
                for v in &mut o.versions {
                    if v.created_by == from {
                        v.created_by = to.to_string();
                        touched = true;
                    }
                    for n in &mut v.notes {
                        if n.created_by == from {
                            n.created_by = to.to_string();
                        }
                    }
                }
                for a in &mut o.audit {
                    if a.actor_id == from {
                        a.actor_id = to.to_string();
                    }
                }
                if touched {
                    changed += 1;
                }
            }
        }
        {
            let mut acc = self.access.write().map_err(internal)?;
            // dedup: если у `to` уже есть доступ к объекту — грант `from` отбрасываем.
            let to_objs: std::collections::HashSet<Uuid> = acc
                .iter()
                .filter(|(_, g)| g.username == to)
                .map(|(oid, _)| *oid)
                .collect();
            acc.retain(|(oid, g)| !(g.username == from && to_objs.contains(oid)));
            for (_, g) in acc.iter_mut() {
                if g.username == from {
                    g.username = to.to_string();
                }
            }
        }
        Ok(changed)
    }

    async fn revoke_object_access(&self, object_id: Uuid, username: &str) -> ApiResult<bool> {
        let mut g = self.access.write().map_err(internal)?;
        let before = g.len();
        g.retain(|(oid, x)| !(*oid == object_id && x.username == username));
        Ok(g.len() != before)
    }
}

/// Зарегистрировать порты каталога под выбранное хранилище.
pub async fn provide(
    storage: &Storage,
    platform: &mut svod_kernel::platform::Platform,
) -> anyhow::Result<()> {
    match storage {
        Storage::Postgres(pool) => {
            let s = Arc::new(PgCatalog {
                pool: pool.clone(),
                schema: platform.get::<ObjectSchema>(),
            });
            if platform.demo_data() && s.is_empty().await? {
                tracing::info!("каталог пуст и включены демо-данные — наполняем");
                for o in crate::seed::seed() {
                    s.write_aggregate(o, false).await?;
                }
            }
            platform.provide::<dyn ObjectRepo>(s.clone());
            platform.provide::<dyn ChangeRequestRepo>(s.clone());
            platform.provide::<dyn Suggestions>(s.clone());
            platform.provide::<dyn AccessRepo>(s);
        }
        Storage::Memory { seed_demo } => {
            let s = Arc::new(MemCatalog::default());
            if *seed_demo {
                *s.objects.write().map_err(internal)? = crate::seed::seed();
            }
            platform.provide::<dyn ObjectRepo>(s.clone());
            platform.provide::<dyn ChangeRequestRepo>(s.clone());
            platform.provide::<dyn Suggestions>(s.clone());
            platform.provide::<dyn AccessRepo>(s);
        }
    }
    Ok(())
}
