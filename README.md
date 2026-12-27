# svod-plugin-catalog

Implementation behind the platform port. Kernel compatibility is declared in the manifest
(`PluginManifest`) and checked at startup, not in production.

This crate uses the sibling `../svod-kernel` version `0.4`.

Register `CatalogPlugin::core()`, then the required extensions:

| Plugin | What it adds |
| --- | --- |
| `CatalogModerationPlugin` | Review queue, approval, and version publishing |
| `CatalogRequestsPlugin` | Change requests and decisions on them |
| `CatalogNotesPlugin` | Adding and closing notes |
| `CatalogArtifactsPlugin` | Adding, removing, and checking artifact links |

Extensions are independent of one another. A change request records a decision,
rather than changing the record on the user's behalf.

The core retains object and version creation and editing, relationships between objects,
personal access, and auditing. A personal grant lets a user read and edit drafts
and versions returned for changes, without transferring ownership or overriding
artifact visibility. Without moderation, users can work with drafts and read
previously published versions, but cannot publish new versions.
If moderation is enabled without notes, a reason for returning an item for revision
must still be provided: it will be saved in the version audit.

Disabling an extension removes its routes from the server and the working
OpenAPI specification. Shared `notes` and `artifacts` fields in responses remain arrays, but
are returned empty without the corresponding extension. Stored records
are not changed. A new version inherits artifacts only if the artifacts extension
is enabled. `catalog` remains the owner of all migrations.

## License

Licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution.

Applications built on SVOD may optionally include the attribution **Powered by SVOD**.
