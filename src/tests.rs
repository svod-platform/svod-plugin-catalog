use super::*;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use serde_json::{Value, json};
use svod_kernel::authz::{RoleDef, RoleModel};
use svod_kernel::domain::access::{AuthUser, Role};
use svod_kernel::domain::schema::{FieldDescriptor, FieldKind, ObjectTypeDescriptor};
use svod_kernel::platform::Platform;
use svod_kernel::plugin::PluginRegistry;
use svod_kernel::session::{SessionLayer, SessionUser};
use tower::ServiceExt;
use uuid::Uuid;

struct TestSessions;

impl SessionLayer for TestSessions {
    fn wrap(&self, app: axum::Router, _: &AppState) -> axum::Router {
        app
    }

    fn request_headers(&self) -> Vec<axum::http::HeaderName> {
        Vec::new()
    }
}

fn role_model() -> Arc<RoleModel> {
    Arc::new(RoleModel {
        roles: vec![
            RoleDef {
                id: "guest",
                label_ru: "Guest",
                label_en: "Guest",
                caps: &[],
                clearance: 0,
            },
            RoleDef {
                id: "author",
                label_ru: "Author",
                label_en: "Author",
                caps: &[caps::CREATE],
                clearance: 2,
            },
            RoleDef {
                id: "admin",
                label_ru: "Administrator",
                label_en: "Admin",
                caps: &[
                    caps::CREATE,
                    caps::MODERATE,
                    svod_kernel::authz::caps::ADMIN,
                ],
                clearance: 3,
            },
        ],
        anonymous: "guest",
        default: "author",
    })
}

fn platform() -> Platform {
    let mut platform = Platform::new();
    platform.provide(Arc::new(Storage::Memory { seed_demo: false }));
    platform.provide(Arc::new(ObjectSchema {
        product: "test",
        object_types: vec![ObjectTypeDescriptor {
            id: "resource",
            label_ru: "Resource",
            label_en: "Resource",
            code_prefix: "RES",
        }],
        groups: Vec::new(),
        fields: vec![
            FieldDescriptor::new("relatedObjects", FieldKind::List, "data")
                .refs_objects()
                .required_for(&["resource"]),
        ],
    }));
    platform.provide::<dyn SessionLayer>(Arc::new(TestSessions));
    platform
}

async fn setup(registry: &PluginRegistry) -> anyhow::Result<(axum::Router, AppState)> {
    let mut platform = platform();
    registry.provide_ports_all(&mut platform).await?;
    assert_eq!(registry.check_requirements(&platform), Vec::<String>::new());
    let state = Arc::new(platform);
    Ok((registry.router().with_state(state.clone()), state))
}

async fn request(
    app: &axum::Router,
    method: Method,
    path: &str,
    role: &str,
    body: Value,
) -> anyhow::Result<Response> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))?;
    req.extensions_mut().insert(SessionUser(AuthUser {
        uid: role.into(),
        sub: role.into(),
        name: role.into(),
        role: Role::new(role),
        model: Some(role_model()),
    }));
    Ok(app.clone().oneshot(req).await?)
}

async fn read_json(response: Response, status: StatusCode) -> anyhow::Result<Value> {
    let actual = response.status();
    let body = to_bytes(response.into_body(), 128 * 1024).await?;
    assert_eq!(actual, status, "{}", String::from_utf8_lossy(&body));
    Ok(serde_json::from_slice(&body)?)
}

async fn create(app: &axum::Router) -> anyhow::Result<(Uuid, Uuid)> {
    let object = read_json(
        request(app, Method::POST, "/objects", "author", json!({
            "objectType": "resource", "name": "Resource", "department": "Department", "owner": "author",
        })).await?,
        StatusCode::CREATED,
    ).await?;
    assert_eq!(object["versions"][0]["status"], "draft");
    Ok((
        serde_json::from_value(object["id"].clone())?,
        serde_json::from_value(object["versions"][0]["id"].clone())?,
    ))
}

#[tokio::test]
async fn lean_catalog_keeps_legacy_data_and_core_rules() -> anyhow::Result<()> {
    let mut registry = PluginRegistry::new([]);
    registry.register(Box::new(CatalogPlugin::core()));
    let (app, state) = setup(&registry).await?;
    let (id, vid) = create(&app).await?;
    let object = format!("/objects/{id}");
    let versions = format!("{object}/versions");
    let version = format!("{versions}/{vid}");
    let repo = state.require::<dyn ObjectRepo>();
    let mut stored = repo
        .get(id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no object"))?;
    let legacy = stored
        .version_mut(vid)
        .ok_or_else(|| anyhow::anyhow!("no version"))?;
    legacy.artifacts.push(store::VersionArtifact {
        id: Uuid::new_v4(),
        artifact_type: store::ArtifactType::Documentation,
        title: "Old artifact".into(),
        url: "https://example.org/".into(),
        visibility: store::Visibility::Public,
        state: store::ArtifactState::Active,
    });
    legacy.notes.push(store::ReviewNote {
        id: Uuid::new_v4(),
        section: None,
        field: None,
        body: "Old comment".into(),
        state: store::NoteState::Open,
        created_by: "admin".into(),
        created_at: "2026-01-01".into(),
    });
    repo.save(stored).await?;

    let patched = read_json(
        request(
            &app,
            Method::PATCH,
            &version,
            "author",
            json!({
                "relatedObjects": ["RES-2026-002"], "visibility": "public",
            }),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(patched["relatedObjects"], json!(["RES-2026-002"]));
    for (path, nested) in [(&object, true), (&version, false)] {
        let response = read_json(
            request(&app, Method::GET, path, "author", Value::Null).await?,
            StatusCode::OK,
        )
        .await?;
        let view = if nested {
            &response["versions"][0]
        } else {
            &response
        };
        assert_eq!(view["artifacts"], json!([]));
        assert_eq!(view["notes"], json!([]));
    }
    let fork = read_json(
        request(&app, Method::POST, &versions, "author", Value::Null).await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_eq!(fork["basedOnVersionId"], vid.to_string());
    assert_eq!(fork["relatedObjects"], json!(["RES-2026-002"]));
    assert_eq!(
        request(
            &app,
            Method::PATCH,
            &version,
            "author",
            json!({"status": "published"})
        )
        .await?
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(&app, Method::GET, &object, "guest", Value::Null)
            .await?
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            Method::POST,
            &format!("{version}/actions"),
            "admin",
            json!({"action": "publish"})
        )
        .await?
        .status(),
        StatusCode::NOT_FOUND
    );
    let stored = repo
        .get(id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("no object"))?;
    let legacy = stored
        .version(vid)
        .ok_or_else(|| anyhow::anyhow!("no version"))?;
    assert_eq!(legacy.artifacts[0].title, "Old artifact");
    assert_eq!(legacy.notes[0].body, "Old comment");
    assert!(stored.current_published_version_id.is_none());
    assert_eq!(stored.versions[1].status, store::VersionStatus::Draft);
    assert!(stored.versions[1].artifacts.is_empty());
    Ok(())
}

#[tokio::test]
async fn delegated_patch_hides_restricted_artifacts_and_history() -> anyhow::Result<()> {
    let mut registry = PluginRegistry::new([]);
    registry
        .register(Box::new(CatalogPlugin::core()))
        .register(Box::new(CatalogArtifactsPlugin));
    let (app, state) = setup(&registry).await?;
    let created = read_json(
        request(
            &app,
            Method::POST,
            "/objects",
            "admin",
            json!({"objectType": "resource", "name": "Resource", "department": "Department", "owner": "admin"}),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let id: Uuid = serde_json::from_value(created["id"].clone())?;
    let vid: Uuid = serde_json::from_value(created["versions"][0]["id"].clone())?;
    let repo = state.require::<dyn ObjectRepo>();
    let mut obj = repo.get(id).await?.expect("created object is stored");
    let draft = obj.version_mut(vid).expect("created draft is stored");
    let public_id = Uuid::new_v4();
    for (id, visibility) in [
        (public_id, store::Visibility::Public),
        (Uuid::new_v4(), store::Visibility::AuthorAdminOnly),
    ] {
        draft.artifacts.push(store::VersionArtifact {
            id,
            artifact_type: store::ArtifactType::Documentation,
            title: "Documentation".into(),
            url: format!("https://example.org/{id}"),
            visibility,
            state: store::ArtifactState::Active,
        });
    }
    let archived_id = Uuid::new_v4();
    obj.versions.push(store::CardVersion {
        id: archived_id,
        version_label: "0.0".into(),
        status: store::VersionStatus::Archived,
        created_by: "admin".into(),
        ..Default::default()
    });
    let event_id = Uuid::new_v4();
    obj.audit.push(store::AuditEvent {
        id: event_id,
        action: "Edit archived version".into(),
        actor_id: "admin".into(),
        actor_name: None,
        actor_role: "admin".into(),
        occurred_at: svod_kernel::datetime::now_str(),
        detail: Some("Restricted version data".into()),
        version_id: Some(archived_id),
    });
    repo.save(obj).await?;

    let delegate = AuthUser {
        uid: "author".into(),
        sub: "author".into(),
        name: "author".into(),
        role: Role::new("author"),
        model: Some(role_model()),
    };
    let live = state.require::<dyn svod_kernel::events::LiveObjectAccess>();
    assert!(!live.visible(&delegate, id, Some(vid)).await?);
    let grants = state.require::<dyn store::AccessRepo>();
    grants.grant_object_access(id, "author", "admin").await?;
    assert!(live.visible(&delegate, id, None).await?);
    assert!(live.visible(&delegate, id, Some(vid)).await?);
    assert!(!live.visible(&delegate, id, Some(archived_id)).await?);

    let object = format!("/objects/{id}");
    let version = format!("{object}/versions/{vid}");
    let detail = read_json(
        request(&app, Method::GET, &object, "author", Value::Null).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(detail["id"], id.to_string());
    assert_eq!(detail["delegatedAccess"], true);
    let patched_object = read_json(
        request(
            &app,
            Method::PATCH,
            &object,
            "author",
            json!({"name": "Updated resource"}),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(patched_object["versions"].as_array().unwrap().len(), 1);
    let patched_version = read_json(
        request(
            &app,
            Method::PATCH,
            &version,
            "author",
            json!({"relatedObjects": ["RES-2026-002"]}),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    for draft in [&patched_object["versions"][0], &patched_version] {
        let artifacts = draft["artifacts"].as_array().unwrap();
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0]["id"], public_id.to_string());
    }
    let audit = read_json(
        request(
            &app,
            Method::GET,
            &format!("{object}/audit"),
            "author",
            Value::Null,
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    for events in [&detail["audit"], &patched_object["audit"], &audit] {
        let archived_edit = events
            .as_array()
            .unwrap()
            .iter()
            .find(|event| event["id"] == event_id.to_string())
            .expect("audit keeps the event");
        assert!(archived_edit.get("detail").is_none());
    }
    assert!(grants.revoke_object_access(id, "author").await?);
    assert!(!live.visible(&delegate, id, Some(vid)).await?);
    Ok(())
}

#[tokio::test]
async fn extension_routes_docs_and_migrations_follow_registration() -> anyhow::Result<()> {
    type PluginFactory = fn() -> Box<dyn Plugin>;
    let extensions: &[(&str, PluginFactory, &str, &str, &str)] = &[
        (
            "catalog-moderation",
            || Box::new(CatalogModerationPlugin),
            "/moderation",
            "/moderation",
            "ActionRequest",
        ),
        (
            "catalog-requests",
            || Box::new(CatalogRequestsPlugin),
            "/requests",
            "/requests",
            "DecisionBody",
        ),
        (
            "catalog-notes",
            || Box::new(CatalogNotesPlugin),
            "/objects/o/versions/v/notes",
            "/objects/{id}/versions/{version_id}/notes",
            "CreateNoteRequest",
        ),
        (
            "catalog-artifacts",
            || Box::new(CatalogArtifactsPlugin),
            "/objects/o/versions/v/artifacts/check",
            "/objects/{id}/versions/{version_id}/artifacts/check",
            "CreateArtifactRequest",
        ),
    ];
    let all = extensions.len();
    let disabled = all + 1;
    for selection in 0..=disabled {
        let mut registry = PluginRegistry::new(
            extensions
                .iter()
                .filter(|_| selection == disabled)
                .map(|(id, ..)| (*id).to_owned()),
        );
        registry.register(Box::new(CatalogPlugin::core()));
        for (index, (_, plugin, ..)) in extensions.iter().enumerate() {
            if selection >= all || selection == index {
                registry.register(plugin());
            }
        }
        let (app, _) = setup(&registry).await?;
        let api = serde_json::to_value(registry.enabled_openapi())?;
        for (index, (_, _, path, documented, schema)) in extensions.iter().enumerate() {
            let enabled = selection == all || selection == index;
            let status = request(&app, Method::OPTIONS, path, "guest", Value::Null)
                .await?
                .status();
            assert_eq!(
                status,
                if enabled {
                    StatusCode::METHOD_NOT_ALLOWED
                } else {
                    StatusCode::NOT_FOUND
                },
                "{path}"
            );
            assert_eq!(
                api["paths"].get(format!("/api/v1{documented}")).is_some(),
                enabled,
                "{documented}"
            );
            assert_eq!(
                api["components"]["schemas"].get(*schema).is_some(),
                enabled,
                "{schema}"
            );
        }
        let migrations = registry.migrations();
        assert_eq!(migrations.len(), 1);
        assert_eq!(migrations[0].0, "catalog");
    }
    for (id, plugin, _, _, _) in extensions {
        let mut without_core = PluginRegistry::new([]);
        without_core.register(plugin());
        assert!(
            without_core
                .check_manifests()
                .iter()
                .any(|e| e.contains(*id) && e.contains("“catalog”"))
        );
        let mut disabled = PluginRegistry::new([String::from("catalog")]);
        disabled
            .register(Box::new(CatalogPlugin::core()))
            .register(plugin());
        assert!(disabled.enabled_ids().is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn moderation_preserves_validation_approval_and_return_with_or_without_notes()
-> anyhow::Result<()> {
    for with_notes in [false, true] {
        let mut registry = PluginRegistry::new([]);
        registry
            .register(Box::new(CatalogPlugin::core()))
            .register(Box::new(CatalogModerationPlugin));
        if with_notes {
            registry.register(Box::new(CatalogNotesPlugin));
        }
        let (app, state) = setup(&registry).await?;
        let (id, vid) = create(&app).await?;
        let version = format!("/objects/{id}/versions/{vid}");
        let actions = format!("{version}/actions");
        for (role, payload, expected) in [
            ("admin", json!({"action": "publish"}), StatusCode::CONFLICT),
            (
                "author",
                json!({"action": "submit"}),
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
        ] {
            assert_eq!(
                request(&app, Method::POST, &actions, role, payload)
                    .await?
                    .status(),
                expected
            );
        }
        assert_eq!(
            request(
                &app,
                Method::PATCH,
                &version,
                "author",
                json!({"relatedObjects": ["RES-2026-002"]})
            )
            .await?
            .status(),
            StatusCode::OK
        );
        for (role, payload, expected) in [
            ("author", json!({"action": "submit"}), StatusCode::OK),
            (
                "author",
                json!({"action": "start_review"}),
                StatusCode::FORBIDDEN,
            ),
            ("admin", json!({"action": "start_review"}), StatusCode::OK),
            (
                "admin",
                json!({"action": "return", "note": {"body": "  "}}),
                StatusCode::BAD_REQUEST,
            ),
            (
                "admin",
                json!({"action": "return", "note": {"body": "Clarify the relationship"}}),
                StatusCode::OK,
            ),
        ] {
            assert_eq!(
                request(&app, Method::POST, &actions, role, payload)
                    .await?
                    .status(),
                expected
            );
        }
        let stored = state
            .require::<dyn ObjectRepo>()
            .get(id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("no object"))?;
        let v = stored
            .version(vid)
            .ok_or_else(|| anyhow::anyhow!("no version"))?;
        assert_eq!(v.status, store::VersionStatus::NeedsRework);
        if with_notes {
            assert_eq!(v.notes[0].body, "Clarify the relationship");
        } else {
            assert!(v.notes.is_empty());
            assert_eq!(stored.audit[0].version_id, Some(vid));
            assert!(
                stored.audit[0]
                    .detail
                    .as_deref()
                    .is_some_and(|text| text.contains("Clarify the relationship"))
            );
        }
        assert_eq!(
            request(
                &app,
                Method::POST,
                &actions,
                "admin",
                json!({"action": "archive"})
            )
            .await?
            .status(),
            StatusCode::OK
        );
        assert_eq!(
            request(
                &app,
                Method::POST,
                &actions,
                "admin",
                json!({"action": "restore"})
            )
            .await?
            .status(),
            StatusCode::CONFLICT
        );
        let fork = read_json(
            request(
                &app,
                Method::POST,
                &format!("/objects/{id}/versions"),
                "author",
                Value::Null,
            )
            .await?,
            StatusCode::CREATED,
        )
        .await?;
        let fork_id: Uuid = serde_json::from_value(fork["id"].clone())?;
        let fork_actions = format!("/objects/{id}/versions/{fork_id}/actions");
        for (role, action, status) in [
            ("author", "submit", "submitted"),
            ("admin", "start_review", "in_review"),
            ("admin", "approve", "approved"),
            ("admin", "publish", "published"),
            ("admin", "unpublish", "archived"),
            ("admin", "restore", "published"),
        ] {
            let response = read_json(
                request(
                    &app,
                    Method::POST,
                    &fork_actions,
                    role,
                    json!({"action": action}),
                )
                .await?,
                StatusCode::OK,
            )
            .await?;
            assert_eq!(response["status"], status);
        }
        let object = read_json(
            request(
                &app,
                Method::GET,
                &format!("/objects/{id}"),
                "author",
                Value::Null,
            )
            .await?,
            StatusCode::OK,
        )
        .await?;
        assert_eq!(object["currentPublishedVersionId"], fork_id.to_string());
    }
    Ok(())
}
