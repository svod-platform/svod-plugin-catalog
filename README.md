# svod-plugin-catalog

A schema-driven catalog of tracked objects, editable drafts, published versions, links, access grants and audit history. The product supplies its object types, field definitions and role model; the catalog owns storage, lifecycle and visibility rules.

## Integrate

Include the core in your product's `plugins()` list and choose any optional extensions:

```rust
Box::new(svod_plugin_catalog::CatalogPlugin::core()),
Box::new(svod_plugin_catalog::CatalogModerationPlugin),
Box::new(svod_plugin_catalog::CatalogRequestsPlugin),
Box::new(svod_plugin_catalog::CatalogNotesPlugin),
Box::new(svod_plugin_catalog::CatalogArtifactsPlugin),
```

Only the core is required for catalog records and draft editing. Extensions are independent, but each depends on the core.

| Manifest ID | Purpose |
| --- | --- |
| `catalog` | Object/version CRUD, personal access, audit and identity reassignment |
| `catalog-moderation` | Review queue, approval, publication and lifecycle actions |
| `catalog-requests` | Change requests and recorded decisions |
| `catalog-notes` | Add and resolve version notes |
| `catalog-artifacts` | Add, remove and check artifact links |

Register a product schema and storage through [svod-host](https://github.com/svod-platform/svod-host). The core supports PostgreSQL persistence and an in-memory backend for tests or demos. The kernel compatibility requirement (0.4) is checked at startup.

## Documentation

Read the [integration guide](docs/guide.md) for a sample object schema, HTTP API, access rules, moderation transitions, and storage responsibilities.

## Build from source

Use stable Rust (edition 2024). On Debian/Ubuntu install native prerequisites with `sudo apt-get install libpq-dev`. Cargo uses sibling path dependencies, including optional dependencies of transitive manifests. Check out a mutually compatible set of SVOD revisions in the same parent directory:

```sh
for repo in svod-kernel svod-tracing svod-plugin-catalog; do
  git clone "https://github.com/svod-platform/$repo.git"
done
cd svod-plugin-catalog
cargo test
```

Add the crate to a sibling product checkout:

```toml
svod-plugin-catalog = { version = "0.5", path = "../svod-plugin-catalog" }
```

See the [SVOD platform overview](https://github.com/svod-platform) for the architecture and other modules.

See the [SVOD workspace setup and dependency map](https://github.com/svod-platform/.github/blob/main/docs/workspace.md) for the full source checkout.

## License

Licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution.

Applications built on SVOD may optionally include the attribution **Powered by SVOD**.
