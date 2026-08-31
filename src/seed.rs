//! Демо-данные каталога. Что считать демо-содержимым — знание каталога, а не
//! оболочки продукта: он же наполняет ими пустое хранилище при старте
//! (`Plugin::provide_ports`).
use crate::store::*;
use chrono::NaiveDate;
use svod_kernel::domain::models::Translations;
use uuid::Uuid;

/// Продуктовые поля демо-версии: `json!({...})` → карта для `CardVersion::data`
/// (фаза 4, шаг 7 — состав полей задаёт схема продукта, а не тип версии).
fn json_map(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match v {
        serde_json::Value::Object(m) => m,
        _ => serde_json::Map::new(),
    }
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

/// Английские переводы полей для двуязычного демо-объекта.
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

    // 1. ИИ-сервис, опубликован публично (две версии: архив 1.0 + опубл. 1.1)
    let svc14_v1 = Uuid::new_v4();
    let svc14_v2 = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "SVC-2026-014".into(),
        object_type: ObjectType::new("ai_service"),
        name: "Ассистент абитуриента «Вышка.Помощник»".into(),
        department: "Дирекция по онлайн-обучению".into(),
        campus: Some("НИУ ВШЭ - Москва".into()),
        owner: "А. И. Смирнова".into(),
        operational_status: Production,
        visibility: Public,
        short_description:
            "Диалоговый сервис для ответов абитуриентам по программам, срокам и условиям поступления."
                .into(),
        bilingual: true,
        translations: tr_en(&[
            ("name", "Applicant Assistant «HSE.Helper»"),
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
                    "purpose": "Первичный запуск ассистента для приёмной кампании 2026.",
                    "businessOwner": "А. И. Смирнова",
                    "technicalOwner": "Д. П. Орлов",
                    "deploymentZone": "Внутренний контур НИУ ВШЭ",
                    "interfaces": ["REST API", "Веб-виджет"],
                    "exposureType": "Внешний (публичный)",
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
                artifacts: vec![ art(Documentation, "Руководство по эксплуатации", "https://wiki.hse.ru/svc-2026-014/ops", InternalRestricted), art(ApiSpec, "OpenAPI-спецификация", "https://api.hse.ru/svc-2026-014/openapi.json", Authenticated), art(Metrics, "Дашборд эксплуатационных метрик", "https://grafana.hse.ru/d/svc-2026-014", InternalRestricted), ],
                notes: vec![],
                data: json_map(serde_json::json!({
                    "purpose": "Добавлены сценарии по программам двойных дипломов и обновлён регламент эскалации.",
                    "targetUsers": "Абитуриенты и сотрудники приёмной комиссии.",
                    "useCases": "Ответы на вопросы поступления; маршрутизация к нужному сервису.",
                    "prohibitedUses": "Не для юридически значимых решений о зачислении.",
                    "expectedOutcome": "Быстрые и единообразные ответы абитуриентам.",
                    "applicabilityBounds": "Только тематика приёмной кампании; не для учебного консультирования.",
                    "inputDataTypes": "Текстовый запрос абитуриента.",
                    "inputDataDescription": "Свободные вопросы о программах и поступлении.",
                    "outputDataTypes": "Текстовый ответ со ссылками.",
                    "outputDataDescription": "Справочный ответ и маршрутизация к нужному сервису.",
                    "sensitiveDataCategories": "Контактные данные абитуриента.",
                    "personalData": true,
                    "riskLevel": "medium",
                    "humanOversight": "on_loop",
                    "tags": ["чат-бот", "приёмная кампания", "NLP"],
                    "changeReason": "Расширение на программы двойных дипломов.",
                    "supportProcess": "Обращения через дирекцию по онлайн-обучению, отклик в течение суток.",
                    "securityRequirements": "Аутентификация ЕЛК; журналирование обращений.",
                    "externalComponentConstraints": "Только внутренние сервисы НИУ ВШЭ.",
                    "criticalDependencies": ["ЕЛК", "MDL-2026-003"],
                    "modelUsageMode": "Синхронный вызов модели на каждый запрос пользователя.",
                    "serviceUserRoles": ["Абитуриент", "Оператор приёмной комиссии"],
                    "inputValidation": "Ограничение длины запроса; фильтрация недопустимого содержимого.",
                    "modelFailureBehavior": "При недоступности модели — сообщение и передача оператору.",
                    "userActionLogging": "Журналируются обращения и выданные ответы (без ПДн в теле лога).",
                    "capacityLimits": "До 20 запросов в минуту на пользователя.",
                    "businessOwner": "А. И. Смирнова",
                    "technicalOwner": "Д. П. Орлов",
                    "deploymentZone": "Внутренний контур НИУ ВШЭ",
                    "interfaces": ["REST API", "Веб-виджет", "Telegram-бот"],
                    "exposureType": "Внешний (публичный)",
                    "usedModels": ["MDL-2026-003", "MDL-2026-011"],
                })),
            },
        ],
        audit: vec![
            ev("Публикация версии 1.1", "m.koroleva", "Модератор", "2026-05-20 12:45"),
            ev("Создание версии 1.1", "d.orlov", "Автор", "2026-04-18 09:30"),
            ev("Публикация версии 1.0", "m.koroleva", "Модератор", "2026-02-01 16:02"),
            ev("Создание объекта", "d.orlov", "Автор", "2026-01-12 10:14"),
        ],
    });

    // 2. Модель, опубликована для авторизованных
    let mdl3_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "MDL-2026-003".into(),
        object_type: ObjectType::new("model"),
        name: "Классификатор обращений абитуриентов".into(),
        department: "Центр искусственного интеллекта".into(),
        campus: Some("НИУ ВШЭ - Москва".into()),
        owner: "К. В. Зайцев".into(),
        operational_status: Production,
        visibility: Authenticated,
        short_description:
            "Модель классификации входящих обращений по 18 тематическим категориям приёмной кампании."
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
                artifacts: vec![ art(ModelCard, "Карточка модели", "https://wiki.hse.ru/mdl-2026-003/card", Authenticated), art(TestReport, "Отчёт о тестировании качества", "https://wiki.hse.ru/mdl-2026-003/eval", InternalRestricted), ],
                notes: vec![],
                data: json_map(serde_json::json!({
                    "purpose": "Дообучение на данных кампании 2025, расширение до 18 категорий.",
                    "architecture": "Трансформер (энкодер), дообученный ruBERT.",
                    "baseModel": "ruBERT-base",
                    "modelProvider": "НИУ ВШЭ, Центр искусственного интеллекта",
                    "modelLicense": "Apache-2.0",
                    "licenseConstraints": "Только для внутренних задач НИУ ВШЭ.",
                    "supportedLanguages": ["Русский"],
                    "supportedModalities": ["Текст"],
                    "modelArtifactVersion": "2.3.1",
                    "artifactLocation": "registry.hse.ru/models/mdl-2026-003:2.3.1",
                    "artifactFormat": "SafeTensors",
                    "infrastructureRequirements": "GPU 16 ГБ, CUDA 12; ~2 ГБ дискового пространства.",
                    "trainingDate": "2026-02-20",
                    "trainingData": "Обезличенные обращения приёмной кампании 2025 (~120 тыс.).",
                    "testData": "Отложенная выборка 2025 (~12 тыс.), стратификация по темам.",
                    "modelMetrics": "F1-macro 0.91; accuracy 0.93 на 18 категориях.",
                    "biasNotes": "Возможна недооценка редких тем (<1% выборки).",
                    "businessOwner": "К. В. Зайцев",
                    "technicalOwner": "И. С. Лебедев",
                    "deploymentZone": "GPU-кластер НИУ ВШЭ",
                    "modelClass": "Классификация текста (transformer)",
                    "modelOrigin": "Дообучение ruBERT",
                    "usedByServices": ["SVC-2026-014"],
                })),
            }],
        audit: vec![
            ev("Публикация версии 2.3", "m.koroleva", "Модератор", "2026-03-11 14:05"),
            ev("Создание объекта", "i.lebedev", "Автор", "2026-01-05 11:20"),
        ],
    });

    // 3. ИИ-сервис на проверке (нет опубликованной версии) + замечание
    let svc27_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "SVC-2026-027".into(),
        object_type: ObjectType::new("ai_service"),
        name: "Сервис проверки выпускных работ на заимствования".into(),
        department: "Учебный офис".into(),
        campus: Some("НИУ ВШЭ - Санкт-Петербург".into()),
        owner: "Н. А. Громова".into(),
        operational_status: Pilot,
        visibility: InternalRestricted,
        short_description:
            "Сервис семантического анализа выпускных квалификационных работ на некорректные заимствования."
                .into(),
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
                artifacts: vec![art( Repository, "Репозиторий сервиса", "https://git.hse.ru/ai/svc-2026-027", InternalRestricted, )],
                notes: vec![ReviewNote { id: Uuid::new_v4(), section: Some("Артефакты и связанные материалы".into()), field: None, body: "Не приложен отчёт о нагрузочном тестировании. Добавьте перед публикацией.".into(), state: NoteState::Open, created_by: "m.koroleva".into(), created_at: "2026-05-27 10:10".into(), }],
                data: json_map(serde_json::json!({
                    "purpose": "Пилотная версия для факультета компьютерных наук.",
                    "businessOwner": "Н. А. Громова",
                    "technicalOwner": "П. Р. Васильев",
                    "deploymentZone": "Внутренний контур НИУ ВШЭ",
                    "interfaces": ["REST API"],
                    "exposureType": "Внутренний",
                    "usedModels": ["MDL-2026-011"],
                })),
            }],
        audit: vec![
            ev("Начало проверки версии 0.9", "m.koroleva", "Модератор", "2026-05-27 09:55"),
            ev("Передача версии 0.9 на проверку", "p.vasilev", "Автор", "2026-05-26 17:40"),
            ev("Создание объекта", "p.vasilev", "Автор", "2026-03-02 13:00"),
        ],
    });

    // 4. Модель, опубликована для авторизованных
    let mdl11_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "MDL-2026-011".into(),
        object_type: ObjectType::new("model"),
        name: "Эмбеддинг-модель русскоязычных академических текстов".into(),
        department: "Центр искусственного интеллекта".into(),
        campus: Some("НИУ ВШЭ - Москва".into()),
        owner: "К. В. Зайцев".into(),
        operational_status: Production,
        visibility: Authenticated,
        short_description:
            "Модель построения векторных представлений академических текстов на русском языке."
                .into(),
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
                "Карточка модели",
                "https://wiki.hse.ru/mdl-2026-011/card",
                Authenticated,
            )],
            notes: vec![],
            data: json_map(serde_json::json!({
                "purpose": "Базовая эмбеддинг-модель для поиска и сопоставления текстов.",
                "businessOwner": "К. В. Зайцев",
                "technicalOwner": "И. С. Лебедев",
                "deploymentZone": "GPU-кластер НИУ ВШЭ",
                "modelClass": "Эмбеддинги текста",
                "modelOrigin": "Собственное обучение",
                "usedByServices": ["SVC-2026-014", "SVC-2026-027"],
            })),
        }],
        audit: vec![
            ev(
                "Публикация версии 1.2",
                "m.koroleva",
                "Модератор",
                "2026-04-09 15:30",
            ),
            ev("Создание объекта", "i.lebedev", "Автор", "2026-02-01 10:00"),
        ],
    });

    // 5. ИИ-сервис в черновике (нет публикации)
    let svc31_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "SVC-2026-031".into(),
        object_type: ObjectType::new("ai_service"),
        name: "Помощник преподавателя по подготовке материалов".into(),
        department: "Институт образования".into(),
        campus: Some("НИУ ВШЭ - Нижний Новгород".into()),
        owner: "Е. М. Соколова".into(),
        operational_status: InDevelopment,
        visibility: AuthorAdminOnly,
        short_description:
            "Сервис генерации черновиков учебных материалов и тестовых заданий по силлабусу.".into(),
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
                    "purpose": "Черновик карточки, идёт заполнение обязательных полей.",
                    "businessOwner": "Е. М. Соколова",
                    "deploymentZone": "Внутренний контур НИУ ВШЭ",
                    "exposureType": "Внутренний",
                })),
            }],
        audit: vec![ev("Создание объекта", "e.sokolova", "Автор", "2026-05-10 12:00")],
    });

    // 6. Модель, опубликована с внутренней видимостью (скрыта от читателя)
    let mdl44_v = Uuid::new_v4();
    out.push(RegistryObject {
        id: Uuid::new_v4(),
        code: "MDL-2025-044".into(),
        object_type: ObjectType::new("model"),
        name: "Модель прогноза оттока слушателей ДПО".into(),
        department: "Дирекция по онлайн-обучению".into(),
        campus: Some("НИУ ВШЭ - Москва".into()),
        owner: "А. И. Смирнова".into(),
        operational_status: Suspended,
        visibility: InternalRestricted,
        short_description:
            "Модель прогнозирования вероятности оттока слушателей программ дополнительного образования."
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
                    "purpose": "Прогноз оттока для программ ДПО на горизонте 30 дней.",
                    "businessOwner": "А. И. Смирнова",
                    "technicalOwner": "Д. П. Орлов",
                    "deploymentZone": "Внутренний контур НИУ ВШЭ",
                    "modelClass": "Бинарная классификация (gradient boosting)",
                    "modelOrigin": "Собственное обучение",
                })),
            }],
        audit: vec![
            ev("Приостановка эксплуатации", "admin", "Администратор", "2026-03-01 10:00"),
            ev("Публикация версии 1.0", "m.koroleva", "Модератор", "2025-11-12 16:00"),
            ev("Создание объекта", "d.orlov", "Автор", "2025-09-14 09:00"),
        ],
    });

    out
}
