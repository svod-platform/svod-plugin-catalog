//! Plugin tables: the plugin brings them along.
//!
//! Previously, the DDL lived in the product's shared migrations directory, making the plugin
//! non-self-contained. A new platform project had to copy all the unrelated migrations, including
//! tables it did not need.
//!
//! **Existing installations are untouched.** The first migration uses a marker: if the table
//! already exists (created by shared migrations), it is marked as applied and NOT run. In a new
//! project with no tables, the plugin creates them itself—that is the reason for this move.
use svod_kernel::migrations::Migration;

/// Object catalog: cards, versions, artifacts, remarks, audit, access grants.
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
    // Change requests. A published version is immutable, and not everyone can edit artifacts or
    // visibility. Until now, the only option was to message an administrator, leaving no record.
    // One entity covers all cases: `kind` + `payload` describe the request, a moderator makes the
    // decision, and both parties can see its status.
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
-- Moderator queue: filter by status, newest first.
CREATE INDEX idx_change_requests_open ON change_requests USING btree (status, requested_at DESC);
ALTER TABLE ONLY change_requests
    ADD CONSTRAINT change_requests_object_id_fkey FOREIGN KEY (object_id) REFERENCES registry_objects(id) ON DELETE CASCADE;",
    ),
    // An audit event can now include version field values (“before → after”), and versions are not
    // visible to everyone: drafts and versions with restricted visibility have their own audiences,
    // while the audit log is available to everyone who can see the object. The version reference is
    // needed to filter values when reading.
    //
    // The column is optional: older events do not have it and never will; that is correct, meaning
    // “event does not concern a specific version.”
    Migration::new(
        "2026-08-31-000000_audit_version_link",
        "ALTER TABLE audit_events ADD COLUMN IF NOT EXISTS version_id uuid;",
    ),
];
