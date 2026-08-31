//! Таблицы плагина: он привозит их с собой.
//!
//! Раньше DDL лежал в общем каталоге миграций продукта — плагин был
//! несамодостаточен, и новый проект на платформе вынужден был копировать чужие
//! миграции целиком, вместе с таблицами, которые ему не нужны.
//!
//! **Существующие установки не трогаются.** Первая миграция помечена
//! отметкой-признаком: если таблица уже есть (её создали общие миграции), она
//! отмечается как применённая и НЕ выполняется. В новом проекте, где таблиц
//! нет, плагин создаёт их сам — ради этого перенос и делается.
use svod_kernel::migrations::Migration;

/// Каталог объектов: карточки, версии, артефакты, замечания, аудит, доступы.
pub const MIGRATIONS: &[Migration] = &[
    Migration::baseline(
    "2026-07-26-000000_catalog_tables",
    "registry_objects",
    "CREATE TABLE registry_objects (
    id uuid NOT NULL,
    code text NOT NULL,
    object_type text NOT NULL,
    name text NOT NULL,
    department text NOT NULL,
    owner text NOT NULL,
    operational_status text NOT NULL,
    visibility text NOT NULL,
    short_description text NOT NULL,
    current_published_version_id uuid,
    created_at date NOT NULL,
    updated_at date NOT NULL,
    archived_at date,
    bilingual boolean DEFAULT false NOT NULL,
    translations jsonb DEFAULT '{}'::jsonb NOT NULL,
    campus text
);
ALTER TABLE ONLY registry_objects
    ADD CONSTRAINT registry_objects_code_key UNIQUE (code);
ALTER TABLE ONLY registry_objects
    ADD CONSTRAINT registry_objects_pkey PRIMARY KEY (id);
CREATE TABLE card_versions (
    id uuid NOT NULL,
    object_id uuid NOT NULL,
    seq integer NOT NULL,
    version_label text NOT NULL,
    status text NOT NULL,
    visibility text NOT NULL,
    based_on_version_id uuid,
    created_by text NOT NULL,
    created_at date NOT NULL,
    published_at date,
    archived_at date,
    translations jsonb DEFAULT '{}'::jsonb NOT NULL,
    data jsonb DEFAULT '{}'::jsonb NOT NULL
);
ALTER TABLE ONLY card_versions
    ADD CONSTRAINT card_versions_object_id_version_label_key UNIQUE (object_id, version_label);
ALTER TABLE ONLY card_versions
    ADD CONSTRAINT card_versions_pkey PRIMARY KEY (id);
CREATE INDEX idx_card_versions_object ON card_versions USING btree (object_id);
CREATE UNIQUE INDEX one_published_per_object ON card_versions USING btree (object_id) WHERE (status = 'published'::text);
ALTER TABLE ONLY card_versions
    ADD CONSTRAINT card_versions_object_id_fkey FOREIGN KEY (object_id) REFERENCES registry_objects(id) ON DELETE CASCADE;
CREATE TABLE version_artifacts (
    id uuid NOT NULL,
    version_id uuid NOT NULL,
    seq integer NOT NULL,
    artifact_type text NOT NULL,
    title text NOT NULL,
    url text NOT NULL,
    visibility text NOT NULL,
    state text NOT NULL
);
ALTER TABLE ONLY version_artifacts
    ADD CONSTRAINT version_artifacts_pkey PRIMARY KEY (id);
CREATE INDEX idx_artifacts_version ON version_artifacts USING btree (version_id);
ALTER TABLE ONLY version_artifacts
    ADD CONSTRAINT version_artifacts_version_id_fkey FOREIGN KEY (version_id) REFERENCES card_versions(id) ON DELETE CASCADE;
CREATE TABLE version_notes (
    id uuid NOT NULL,
    version_id uuid NOT NULL,
    seq integer NOT NULL,
    section text,
    field text,
    body text NOT NULL,
    state text NOT NULL,
    created_by text NOT NULL,
    created_at text NOT NULL
);
ALTER TABLE ONLY version_notes
    ADD CONSTRAINT version_notes_pkey PRIMARY KEY (id);
CREATE INDEX idx_notes_version ON version_notes USING btree (version_id);
ALTER TABLE ONLY version_notes
    ADD CONSTRAINT version_notes_version_id_fkey FOREIGN KEY (version_id) REFERENCES card_versions(id) ON DELETE CASCADE;
CREATE TABLE audit_events (
    id uuid NOT NULL,
    object_id uuid NOT NULL,
    seq integer NOT NULL,
    action text NOT NULL,
    actor_id text NOT NULL,
    actor_role text NOT NULL,
    occurred_at text NOT NULL,
    detail text
);
ALTER TABLE ONLY audit_events
    ADD CONSTRAINT audit_events_pkey PRIMARY KEY (id);
CREATE INDEX idx_audit_object ON audit_events USING btree (object_id);
ALTER TABLE ONLY audit_events
    ADD CONSTRAINT audit_events_object_id_fkey FOREIGN KEY (object_id) REFERENCES registry_objects(id) ON DELETE CASCADE;
CREATE TABLE object_access (
    object_id uuid NOT NULL,
    username text NOT NULL,
    granted_by text NOT NULL,
    granted_at timestamp with time zone DEFAULT now() NOT NULL
);
ALTER TABLE ONLY object_access
    ADD CONSTRAINT object_access_pkey PRIMARY KEY (object_id, username);
ALTER TABLE ONLY object_access
    ADD CONSTRAINT object_access_object_id_fkey FOREIGN KEY (object_id) REFERENCES registry_objects(id) ON DELETE CASCADE;",
),
    // Запросы на изменение. Опубликованная версия неизменна, артефакты и
    // видимость правит не всякий — до сих пор человеку оставалось написать
    // администратору в мессенджер, и след этого нигде не оставался. Одна
    // сущность на все случаи: что просят описывает `kind` + `payload`, решение
    // принимает модератор, обе стороны видят состояние.
    Migration::new(
        "2026-07-29-000000_change_requests",
        "CREATE TABLE change_requests (
    id uuid NOT NULL,
    object_id uuid NOT NULL,
    version_id uuid,
    kind text NOT NULL,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    reason text NOT NULL,
    status text NOT NULL,
    requested_by text NOT NULL,
    requested_at timestamp with time zone DEFAULT now() NOT NULL,
    decided_by text,
    decided_at timestamp with time zone,
    decision_note text
);
ALTER TABLE ONLY change_requests
    ADD CONSTRAINT change_requests_pkey PRIMARY KEY (id);
CREATE INDEX idx_change_requests_object ON change_requests USING btree (object_id);
-- Очередь модератора: выборка по статусу, свежие сверху.
CREATE INDEX idx_change_requests_open ON change_requests USING btree (status, requested_at DESC);
ALTER TABLE ONLY change_requests
    ADD CONSTRAINT change_requests_object_id_fkey FOREIGN KEY (object_id) REFERENCES registry_objects(id) ON DELETE CASCADE;",
    ),
    // Событие аудита теперь может содержать значения полей версии («было →
    // стало»), а версии видны не всем: у черновика и у версии с ограниченной
    // видимостью свой круг читателей, журнал же отдаётся всем, кому виден
    // объект. Привязка к версии нужна, чтобы отсечь значения при чтении.
    //
    // Колонка необязательная: у прежних событий её нет и не будет, и это
    // правильное значение — «событие не про конкретную версию».
    Migration::new(
        "2026-08-31-000000_audit_version_link",
        "ALTER TABLE audit_events ADD COLUMN IF NOT EXISTS version_id uuid;",
    ),
];
