# Catalog integration guide

## Define the product schema

The SVOD `Product::schema()` method returns a kernel `ObjectSchema`; the host installs it in the service registry before initializing the catalog. Define domain types and fields there instead of adding product-specific attributes to the catalog source. For example, an application cataloging internal resources can return:

```rust
use svod_kernel::domain::schema::{
    FieldDescriptor, FieldKind, GroupDescriptor, ObjectSchema, ObjectTypeDescriptor,
};

fn object_schema() -> ObjectSchema {
    ObjectSchema {
        product: "resources",
        object_types: vec![ObjectTypeDescriptor {
            id: "resource",
            label_ru: "Ресурс",
            label_en: "Resource",
            code_prefix: "RES",
        }],
        groups: vec![GroupDescriptor {
            id: "general",
            label_ru: "Общие",
            label_en: "General",
        }],
        fields: vec![
            FieldDescriptor::new("description", FieldKind::TextArea, "general")
                .label("Описание")
                .label_en("Description")
                .required_for(&["resource"]),
        ],
    }
}
```

Fields declared in the schema are validated by the catalog, with requiredness checked on submission for review. Field types include `text`, `text_area`, `bool`, `date`, `list`, `enum` and `reference`; descriptors support translations, per-type visibility, ownership fields and object-code links. The product can expose the schema to its frontend via [svod-plugin-platform-api](https://github.com/svod-platform/svod-plugin-platform-api).

## Object and version workflow

The product assigns `object.create` and `object.moderate` capabilities in its role model, as appropriate. All catalog handlers obtain a current user and apply access rules; use the authentication mechanism of your product.

For example, against a configured local product with the schema above and a token for a user with creation permission:

```sh
API=http://localhost:3000/api/v1
curl -X POST "$API/objects" -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"objectType":"resource","name":"Example resource","department":"Engineering","owner":""}'
```

Use the origin and credentials of your actual product. The server assigns the object code from the schema prefix and year, creates an initial draft (label 0.1), and defaults its visibility to author/admin only. An empty owner defaults to the current user's name. Use the returned object and version UUIDs, not the code, for write requests.

```sh
curl -X PATCH "$API/objects/$OBJECT_ID/versions/$VERSION_ID" \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"description":"An example resource for the product."}'
```

Schema fields appear at the top level of the version patch; unidentified fields are rejected. Only editable states (`draft`, `needs_rework`) can be changed.

### Moderation extension

POST `/objects/{id}/versions/{version_id}/actions` with `{"action":"submit"}` to submit a valid draft. The following actions are defined by the version lifecycle:

| Action | Transition | Capability |
| --- | --- | --- |
| `submit` | draft / needs_rework → submitted | object.create |
| `withdraw` | submitted → draft | object.create |
| `start_review` | submitted → in_review | object.moderate |
| `return` | in_review → needs_rework | object.moderate; requires note |
| `approve` | in_review → approved | object.moderate |
| `publish` | approved → published | object.moderate |
| `unpublish` | published → archived | admin |
| `archive` | draft / needs_rework / approved → archived | admin |
| `restore` | archived → published | admin |

The version handler also verifies object access. Publishing a new version can archive the previously published version. Returning for revision requires a reason even when the notes extension is disabled; the reason is retained in the version audit.

Without moderation, users can work with drafts and read previously published versions, but cannot publish. A change request records a decision rather than changing the record on behalf of the requester.

## API paths

Routes below use the standard host prefix `/api/v1`. See [DTOs](../src/dto.rs) and [OpenAPI definitions](../src/openapi.rs) for exact request and response schemas.

| Method and route | Module |
| --- | --- |
| GET `/catalog/objects` | Core paginated search |
| GET / POST `/objects` | Core list/create |
| GET / PATCH / DELETE `/objects/{id}` | Core object access/edit/delete |
| POST `/objects/{id}/archive`, `/objects/{id}/unarchive` | Core object archival |
| GET `/objects/{id}/audit` | Core audit |
| GET `/access` | Core access summary |
| GET / POST `/objects/{id}/access`; DELETE `/objects/{id}/access/{username}` | Core object grants |
| POST `/objects/{id}/versions`; GET / PATCH / DELETE `/objects/{id}/versions/{version_id}` | Core versions |
| GET `/attention`; GET `/admin/identities`; POST `/admin/identity/reassign` | Core administrative/attention operations |
| GET `/moderation`; POST `/objects/{id}/versions/{version_id}/actions` | Moderation |
| GET / POST `/objects/{id}/requests`; GET `/requests`; POST `/requests/{request_id}/decision` | Requests |
| POST `/objects/{id}/versions/{version_id}/notes`; POST `/objects/{id}/versions/{version_id}/notes/{note_id}/resolve` | Notes |
| POST `/objects/{id}/versions/{version_id}/artifacts`; POST `/objects/{id}/versions/{version_id}/artifacts/check`; DELETE `/objects/{id}/versions/{version_id}/artifacts/{artifact_id}` | Artifacts |

Catalog search accepts `q`, `objectType`, `status`, `published`, `campus`, `department`, `visibility`, `locale` (ru/en), `sort` (name/status/versions/code), `offset`, `limit` (default 24, clamped to 1–100) and `export`. The latter returns all matches without pagination; use carefully for large catalogs.

## Access, data and operations

Full access belongs to users with moderation capability or recognized ownership (creator or schema-defined ownership fields). Organizational owner names currently match the user's display name; choose a role model and identity directory appropriate to your product. Personal access grants let an authenticated user read and edit drafts and versions returned for changes without transferring ownership or overriding artifact visibility. Other callers can see only the current published version at a permitted clearance. The visibility levels are `public`, `authenticated`, `internal_restricted` and `author_admin_only`.

The core owns all catalog migrations and storage ports (ObjectRepo, AccessRepo, ChangeRequestRepo). Catalog metadata, versions, notes, audit and artifact links are one aggregate; the plugin stores artifact link metadata, not necessarily the binary content behind the link. Link checking uses a platform service. Use HTTPS artifact links; the handler rejects plain HTTP links for non-administrators. Back up PostgreSQL and any external artifact storage separately as needed. In-memory test/demo storage is not persistent.

Disabling an extension removes its routes and OpenAPI entries. Shared notes and artifacts fields remain arrays, but are returned empty when the corresponding extension is disabled. Stored data is not changed. A new version inherits artifact links only when the artifacts extension is enabled.

The tests in [src/tests.rs](../src/tests.rs) exercise a lean catalog, delegated access, extension route and migration behavior, and moderation validation with and without notes.
