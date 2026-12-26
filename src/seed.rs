//! Catalog demo data. What counts as demo content is catalog knowledge, not application-shell
//! knowledge: the catalog also populates an empty store at startup (`Plugin::provide_ports`).
use crate::store::*;
use jiff::civil::date as d;
use svod_kernel::domain::models::Translations;
use uuid::Uuid;

/// Demo version fields in `CardVersion::data` format.
fn json_map(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match v {
        serde_json::Value::Object(m) => m,
        _ => serde_json::Map::new(),
    }
}

/// English field translations for the bilingual demo object.
fn tr_en(pairs: &[(&str, &str)]) -> Translations {
    let en: std::collections::BTreeMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let mut m = Translations::new();
    if !en.is_empty() {
        m.insert("en".into(), en);
    }
    m
}

fn art(t: ArtifactType, title: &str, url: &str, vis: Visibility) -> VersionArtifact {
    VersionArtifact {
        id: Uuid::new_v4(),
        artifact_type: t,
        title: title.into(),
        url: url.into(),
        visibility: vis,
        state: ArtifactState::Active,
    }
}

fn ev(action: &str, actor: &str, role: &str, when: &str) -> AuditEvent {
    AuditEvent {
        actor_name: None,
        id: Uuid::new_v4(),
        action: action.into(),
        actor_id: actor.into(),
        actor_role: role.into(),
        occurred_at: when.into(),
        detail: None,
        version_id: None,
    }
}

pub fn seed() -> Vec<RegistryObject> {
    use ArtifactType::*;
    use OperationalStatus::*;
    use Visibility::*;

    let mut out = Vec::new();

    // 1. Public object with archived version 1.0 and published version 1.1.
    let svc14_v1 = Uuid::new_v4();
    let svc14_v2 = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "SVC-2026-014".into(),
        object_type: ObjectType::new("ai_service"),
        name: "Applicant Assistant".into(),
        department: "Online Learning Directorate".into(),
        campus: Some("Example University — Moscow".into()),
        owner: "A. I. Smirnova".into(),
        operational_status: Production,
        visibility: Public,
        short_description:
            "Conversational service answering applicants’ questions about programs, deadlines, and admission requirements."
                .into(),
        bilingual: true,
        translations: tr_en(&[
            ("name", "Applicant Assistant"),
            (
                "shortDescription",
                "Conversational service answering applicants about programmes, deadlines and admission terms.",
            ),
        ]),
        current_published_version_id: Some(svc14_v2),
        created_at: d(2026, 1, 12),
        updated_at: d(2026, 5, 20),
        archived_at: None,
        versions: vec![
            CardVersion {
                created_by_name: None,
                id: svc14_v1,
                version_label: "1.0".into(),
                status: VersionStatus::Archived,
                visibility: Public,
                translations: tr_en(&[( "purpose", "Initial launch of the assistant for the 2026 admission campaign.", )]),
                based_on_version_id: None,
                created_by: "d.orlov".into(),
                created_at: d(2026, 1, 12),
                published_at: Some(d(2026, 2, 1)),
                archived_at: Some(d(2026, 5, 20)),
                artifacts: vec![],
                notes: vec![],
                data: json_map(serde_json::json!({
                    "purpose": "Initial launch of the assistant for the 2026 admissions campaign.",
                    "businessOwner": "A. I. Smirnova",
                    "technicalOwner": "D. P. Orlov",
                    "deploymentZone": "Internal environment of Example University",
                    "interfaces": ["REST API", "Web widget"],
                    "exposureType": "External (public)",
                    "usedModels": ["MDL-2026-003"],
                })),
            },
            CardVersion {
                created_by_name: None,
                id: svc14_v2,
                version_label: "1.1".into(),
                status: VersionStatus::Published,
                visibility: Public,
                translations: tr_en(&[ ("purpose", "Added double-degree scenarios and updated the escalation procedure."), ("targetUsers", "Applicants and admissions office staff."), ("useCases", "Answering admission questions; routing to the right service."), ("prohibitedUses", "Not for legally binding admission decisions."), ("expectedOutcome", "Faster, consistent answers for applicants."), ("applicabilityBounds", "Admission campaign topics only; not for academic advising."), ("inputDataTypes", "Text query from the applicant."), ("inputDataDescription", "Free-text questions about programmes and admission."), ("outputDataTypes", "Text answer with links."), ("outputDataDescription", "Reference answer and routing to the right service."), ("sensitiveDataCategories", "Applicant contact details."), ("modelUsageMode", "Synchronous model call per user request."), ("inputValidation", "Query length limit; filtering of disallowed content."), ("modelFailureBehavior", "On model outage — a message and handoff to an operator."), ("userActionLogging", "Requests and answers are logged (no personal data in the log body)."), ("capacityLimits", "Up to 20 requests per minute per user."), ]),
                based_on_version_id: Some(svc14_v1),
                created_by: "d.orlov".into(),
                created_at: d(2026, 4, 18),
                published_at: Some(d(2026, 5, 20)),
                archived_at: None,
                artifacts: vec![ art(Documentation, "Operations manual", "https://wiki.example.org/svc-2026-014/ops", InternalRestricted), art(ApiSpec, "OpenAPI specification", "https://api.example.org/svc-2026-014/openapi.json", Authenticated), art(Metrics, "Operational metrics dashboard", "https://grafana.example.org/d/svc-2026-014", InternalRestricted), ],
                notes: vec![],
                data: json_map(serde_json::json!({
                    "purpose": "Added scenarios for double-degree programs and updated the escalation procedure.",
                    "targetUsers": "Applicants and admissions staff.",
                    "useCases": "Answers to admissions questions; routing to the appropriate service.",
                    "prohibitedUses": "Not for legally binding admission decisions.",
                    "expectedOutcome": "Fast, consistent answers for applicants.",
                    "applicabilityBounds": "Admissions campaign topics only; not for academic advising.",
                    "inputDataTypes": "Applicant’s text query.",
                    "inputDataDescription": "Open-ended questions about programs and admissions.",
                    "outputDataTypes": "Text response with links.",
                    "outputDataDescription": "Informational answer and routing to the appropriate service.",
                    "sensitiveDataCategories": "Applicant contact details.",
                    "personalData": true,
                    "riskLevel": "medium",
                    "humanOversight": "on_loop",
                    "tags": ["chatbot", "admissions campaign", "NLP"],
                    "changeReason": "Expansion to double-degree programs.",
                    "supportProcess": "Requests handled by the Online Learning Directorate, with a response within one business day.",
                    "securityRequirements": "OIDC authentication; request logging.",
                    "externalComponentConstraints": "Internal services only.",
                    "criticalDependencies": ["SSO", "MDL-2026-003"],
                    "modelUsageMode": "Synchronous model call for each user request.",
                    "serviceUserRoles": ["Applicant", "Admissions officer"],
                    "inputValidation": "Request length limit; filtering of disallowed content.",
                    "modelFailureBehavior": "If the model is unavailable, show a message and hand off to an operator.",
                    "userActionLogging": "Requests and responses are logged (no personal data in log entries).",
                    "capacityLimits": "Up to 20 requests per minute per user.",
                    "businessOwner": "A. I. Smirnova",
                    "technicalOwner": "D. P. Orlov",
                    "deploymentZone": "Internal environment of Example University",
                    "interfaces": ["REST API", "Web widget", "Telegram bot"],
                    "exposureType": "External (public)",
                    "usedModels": ["MDL-2026-003", "MDL-2026-011"],
                })),
            },
        ],
        audit: vec![
            ev("Publish version 1.1", "m.koroleva", "Moderator", "2026-05-20 12:45"),
            ev("Create version 1.1", "d.orlov", "Author", "2026-04-18 09:30"),
            ev("Publish version 1.0", "m.koroleva", "Moderator", "2026-02-01 16:02"),
            ev("Create object", "d.orlov", "Author", "2026-01-12 10:14"),
        ],
    });

    // 2. Object available after sign-in.
    let mdl3_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "MDL-2026-003".into(),
        object_type: ObjectType::new("model"),
        name: "Applicant request classifier".into(),
        department: "AI Center".into(),
        campus: Some("Example University — Moscow".into()),
        owner: "K. V. Zaitsev".into(),
        operational_status: Production,
        visibility: Authenticated,
        short_description:
            "Model for classifying incoming requests into 18 admissions campaign topic categories."
                .into(),
        bilingual: false,
        translations: Translations::new(),
        current_published_version_id: Some(mdl3_v),
        created_at: d(2026, 1, 5),
        updated_at: d(2026, 3, 11),
        archived_at: None,
        versions: vec![CardVersion {
            created_by_name: None,
            id: mdl3_v,
            version_label: "2.3".into(),
            status: VersionStatus::Published,
            visibility: Authenticated,
            translations: Translations::new(),
            based_on_version_id: None,
            created_by: "i.lebedev".into(),
            created_at: d(2026, 2, 20),
            published_at: Some(d(2026, 3, 11)),
            archived_at: None,
            artifacts: vec![
                art(
                    ModelCard,
                    "Model card",
                    "https://wiki.example.org/mdl-2026-003/card",
                    Authenticated,
                ),
                art(
                    TestReport,
                    "Quality testing report",
                    "https://wiki.example.org/mdl-2026-003/eval",
                    InternalRestricted,
                ),
            ],
            notes: vec![],
            data: json_map(serde_json::json!({
                "purpose": "Fine-tuned on 2025 campaign data, expanded to 18 categories.",
                "architecture": "Transformer (encoder) fine-tuned from ruBERT.",
                "baseModel": "ruBERT-base",
                "modelProvider": "Example University, AI Center",
                "modelLicense": "Apache-2.0",
                "licenseConstraints": "For internal use only.",
                "supportedLanguages": ["Russian"],
                "supportedModalities": ["Text"],
                "modelArtifactVersion": "2.3.1",
                "artifactLocation": "registry.example.org/models/mdl-2026-003:2.3.1",
                "artifactFormat": "SafeTensors",
                "infrastructureRequirements": "16 GB GPU, CUDA 12; ~2 GB disk space.",
                "trainingDate": "2026-02-20",
                "trainingData": "De-identified 2025 admissions campaign requests (~120,000).",
                "testData": "Held-out 2025 sample (~12,000), stratified by topic.",
                "modelMetrics": "F1-macro 0.91; accuracy 0.93 across 18 categories.",
                "biasNotes": "Rare topics (<1% of sample) may be underrepresented.",
                "businessOwner": "K. V. Zaitsev",
                "technicalOwner": "I. S. Lebedev",
                "deploymentZone": "GPU cluster",
                "modelClass": "Text classification (transformer)",
                "modelOrigin": "ruBERT fine-tuning",
                "usedByServices": ["SVC-2026-014"],
            })),
        }],
        audit: vec![
            ev(
                "Publish version 2.3",
                "m.koroleva",
                "Moderator",
                "2026-03-11 14:05",
            ),
            ev("Create object", "i.lebedev", "Author", "2026-01-05 11:20"),
        ],
    });

    // 3. Version under review with a remark; no published versions.
    let svc27_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "SVC-2026-027".into(),
        object_type: ObjectType::new("ai_service"),
        name: "Thesis plagiarism checker".into(),
        department: "Academic Office".into(),
        campus: Some("Example University — St. Petersburg".into()),
        owner: "N. A. Gromova".into(),
        operational_status: Pilot,
        visibility: InternalRestricted,
        short_description:
            "Service for semantic analysis of graduate theses to detect improper reuse.".into(),
        bilingual: false,
        translations: Translations::new(),
        current_published_version_id: None,
        created_at: d(2026, 3, 2),
        updated_at: d(2026, 5, 28),
        archived_at: None,
        versions: vec![CardVersion {
            created_by_name: None,
            id: svc27_v,
            version_label: "0.9".into(),
            status: VersionStatus::InReview,
            visibility: InternalRestricted,
            translations: Translations::new(),
            based_on_version_id: None,
            created_by: "p.vasilev".into(),
            created_at: d(2026, 5, 15),
            published_at: None,
            archived_at: None,
            artifacts: vec![art(
                Repository,
                "Service repository",
                "https://git.example.org/ai/svc-2026-027",
                InternalRestricted,
            )],
            notes: vec![ReviewNote {
                id: Uuid::new_v4(),
                section: Some("Artifacts and related materials".into()),
                field: None,
                body: "Load test report not attached. Add it before publishing.".into(),
                state: NoteState::Open,
                created_by: "m.koroleva".into(),
                created_at: "2026-05-27 10:10".into(),
            }],
            data: json_map(serde_json::json!({
                "purpose": "Pilot version for the School of Computer Science.",
                "businessOwner": "N. A. Gromova",
                "technicalOwner": "P. R. Vasiliev",
                "deploymentZone": "Internal environment of Example University",
                "interfaces": ["REST API"],
                "exposureType": "Internal",
                "usedModels": ["MDL-2026-011"],
            })),
        }],
        audit: vec![
            ev(
                "Version 0.9 review started",
                "m.koroleva",
                "Moderator",
                "2026-05-27 09:55",
            ),
            ev(
                "Version 0.9 submitted for review",
                "p.vasilev",
                "Author",
                "2026-05-26 17:40",
            ),
            ev("Create object", "p.vasilev", "Author", "2026-03-02 13:00"),
        ],
    });

    // 4. Object available after sign-in.
    let mdl11_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "MDL-2026-011".into(),
        object_type: ObjectType::new("model"),
        name: "Russian academic text embedding model".into(),
        department: "AI Center".into(),
        campus: Some("Example University — Moscow".into()),
        owner: "K. V. Zaitsev".into(),
        operational_status: Production,
        visibility: Authenticated,
        short_description:
            "Model for generating vector representations of academic texts in Russian.".into(),
        bilingual: false,
        translations: Translations::new(),
        current_published_version_id: Some(mdl11_v),
        created_at: d(2026, 2, 1),
        updated_at: d(2026, 4, 9),
        archived_at: None,
        versions: vec![CardVersion {
            created_by_name: None,
            id: mdl11_v,
            version_label: "1.2".into(),
            status: VersionStatus::Published,
            visibility: Authenticated,
            translations: Translations::new(),
            based_on_version_id: None,
            created_by: "i.lebedev".into(),
            created_at: d(2026, 3, 15),
            published_at: Some(d(2026, 4, 9)),
            archived_at: None,
            artifacts: vec![art(
                ModelCard,
                "Model card",
                "https://wiki.example.org/mdl-2026-011/card",
                Authenticated,
            )],
            notes: vec![],
            data: json_map(serde_json::json!({
                "purpose": "Base embedding model for text search and matching.",
                "businessOwner": "K. V. Zaitsev",
                "technicalOwner": "I. S. Lebedev",
                "deploymentZone": "GPU cluster",
                "modelClass": "Text embeddings",
                "modelOrigin": "Custom training",
                "usedByServices": ["SVC-2026-014", "SVC-2026-027"],
            })),
        }],
        audit: vec![
            ev(
                "Version 1.2 published",
                "m.koroleva",
                "Moderator",
                "2026-04-09 15:30",
            ),
            ev("Create object", "i.lebedev", "Author", "2026-02-01 10:00"),
        ],
    });

    // 5. Draft with no publications.
    let svc31_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "SVC-2026-031".into(),
        object_type: ObjectType::new("ai_service"),
        name: "Teaching assistant for preparing materials".into(),
        department: "Education Institute".into(),
        campus: Some("Example University - Nizhny Novgorod".into()),
        owner: "E. M. Sokolova".into(),
        operational_status: InDevelopment,
        visibility: AuthorAdminOnly,
        short_description:
            "Service for generating draft teaching materials and test questions from a syllabus."
                .into(),
        bilingual: false,
        translations: Translations::new(),
        current_published_version_id: None,
        created_at: d(2026, 5, 10),
        updated_at: d(2026, 5, 29),
        archived_at: None,
        versions: vec![CardVersion {
            created_by_name: None,
            id: svc31_v,
            version_label: "0.1".into(),
            status: VersionStatus::Draft,
            visibility: AuthorAdminOnly,
            translations: Translations::new(),
            based_on_version_id: None,
            created_by: "e.sokolova".into(),
            created_at: d(2026, 5, 10),
            published_at: None,
            archived_at: None,
            artifacts: vec![],
            notes: vec![],
            data: json_map(serde_json::json!({
                "purpose": "Card draft; required fields are being filled in.",
                "businessOwner": "E. M. Sokolova",
                "deploymentZone": "Internal environment of Example University",
                "exposureType": "Internal",
            })),
        }],
        audit: vec![ev(
            "Create object",
            "e.sokolova",
            "Author",
            "2026-05-10 12:00",
        )],
    });
    // 6. Internal publication hidden from readers.
    let mdl44_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "MDL-2025-044".into(),
        object_type: ObjectType::new("model"),
        name: "Continuing education learner attrition prediction model".into(),
        department: "Online Learning Directorate".into(),
        campus: Some("Example University — Moscow".into()),
        owner: "A. I. Smirnova".into(),
        operational_status: Suspended,
        visibility: InternalRestricted,
        short_description:
            "Model for predicting the likelihood of attrition among continuing education program learners."
                .into(),
        bilingual: false,
        translations: Translations::new(),
        current_published_version_id: Some(mdl44_v),
        created_at: d(2025, 9, 14),
        updated_at: d(2026, 4, 30),
        archived_at: None,
        versions: vec![CardVersion {
                created_by_name: None,
                id: mdl44_v,
                version_label: "1.0".into(),
                status: VersionStatus::Published,
                visibility: InternalRestricted,
                translations: Translations::new(),
                based_on_version_id: None,
                created_by: "d.orlov".into(),
                created_at: d(2025, 10, 1),
                published_at: Some(d(2025, 11, 12)),
                archived_at: None,
                artifacts: vec![],
                notes: vec![],
                data: json_map(serde_json::json!({
                    "purpose": "Attrition forecast for continuing education programs over a 30-day horizon.",
                    "businessOwner": "A. I. Smirnova",
                    "technicalOwner": "D. P. Orlov",
                    "deploymentZone": "Internal environment of Example University",
                    "modelClass": "Binary classification (gradient boosting)",
                    "modelOrigin": "Custom training",
                })),
            }],
        audit: vec![
            ev("Suspension of service", "admin", "Administrator", "2026-03-01 10:00"),
            ev("Publish version 1.0", "m.koroleva", "Moderator", "2025-11-12 16:00"),
            ev("Create object", "d.orlov", "Author", "2025-09-14 09:00"),
        ],
    });

    out
}
