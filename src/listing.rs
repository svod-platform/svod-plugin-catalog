use std::cmp::Ordering;
use std::collections::BTreeSet;

use icu_collator::{Collator, options::CollatorOptions};
use icu_locale_core::locale;
use svod_kernel::domain::access::AuthUser;
use svod_kernel::domain::schema::ObjectSchema;
use svod_kernel::error::ApiResult;
use svod_kernel::storage::internal;

use crate::access;
use crate::dto::{CatalogLocale, CatalogPage, CatalogSort, ObjectSummary};
use crate::store::{ObjectList, ObjectType, OperationalStatus, RegistryObject, Visibility};

impl ObjectList<'_> {
    pub(crate) fn show_archived(&self, user: &AuthUser) -> bool {
        matches!(self, Self::Legacy(q) if q.include_archived == Some(true))
            && user.can(svod_kernel::authz::caps::ADMIN)
    }

    pub(crate) fn read(
        &self,
        objects: &[RegistryObject],
        user: &AuthUser,
        schema: &ObjectSchema,
    ) -> ApiResult<CatalogPage> {
        let filters = Filters::from(self);
        let show_archived = self.show_archived(user);
        let catalog = matches!(self, Self::Catalog(_));
        let only_bilingual = matches!(filters.locale, Some(CatalogLocale::En))
            && (user.is_guest()
                || !(user.can(crate::caps::CREATE)
                    || user.can(crate::caps::MODERATE)
                    || user.can(svod_kernel::authz::caps::ADMIN)));
        let mut departments = BTreeSet::new();
        let mut haystack = String::new();
        let matches = objects
            .iter()
            .filter(|o| {
                (show_archived || o.archived_at.is_none())
                    && access::object_visible(o, user, schema)
            })
            .inspect(|o| {
                // Как в фильтре каталога: все доступные подразделения, даже если
                // карточки не прошли языковой или пользовательские фильтры.
                if catalog && !o.department.is_empty() {
                    departments.insert(o.department.as_str());
                }
            })
            .filter(|o| (!only_bilingual || o.bilingual) && filters.matches(o, &mut haystack));

        let (items, total) = match self {
            Self::Legacy(_) => {
                let items: Vec<_> = matches.map(|o| ObjectSummary::of(o, schema)).collect();
                let total = items.len();
                (items, total)
            }
            Self::Catalog(q) => {
                let mut matches: Vec<_> = matches.collect();
                let total = matches.len();
                let offset = if q.export == Some(true) {
                    0
                } else {
                    q.offset.unwrap_or_default()
                };
                if total > 1 && offset < total {
                    let sort = q.sort.unwrap_or(CatalogSort::Name);
                    let locale = q.locale.unwrap_or(CatalogLocale::Ru);
                    sort_matches(&mut matches, sort, locale)?;
                }
                let limit = if q.export == Some(true) {
                    total
                } else {
                    q.limit.unwrap_or(24).clamp(1, 100) as usize
                };
                let items = matches
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|o| ObjectSummary::of(o, schema))
                    .collect();
                (items, total)
            }
        };
        Ok(CatalogPage {
            items,
            total,
            departments: departments.into_iter().map(str::to_owned).collect(),
        })
    }
}

fn sort_matches(
    matches: &mut [&RegistryObject],
    sort: CatalogSort,
    locale: CatalogLocale,
) -> ApiResult<()> {
    fn by(
        matches: &mut [&RegistryObject],
        compare: impl Fn(&RegistryObject, &RegistryObject) -> Ordering,
    ) {
        matches.sort_unstable_by(|a, b| compare(a, b).then_with(|| a.id.cmp(&b.id)));
    }

    match sort {
        CatalogSort::Name => {
            let prefs = match locale {
                CatalogLocale::Ru => locale!("ru"),
                CatalogLocale::En => locale!("en"),
            };
            let collator =
                Collator::try_new(prefs.into(), CollatorOptions::default()).map_err(internal)?;
            by(matches, |a, b| {
                collator.compare(
                    translated_name(a, locale).unwrap_or(&a.name),
                    translated_name(b, locale).unwrap_or(&b.name),
                )
            });
        }
        CatalogSort::Status => by(matches, |a, b| {
            a.operational_status.cmp(&b.operational_status)
        }),
        CatalogSort::Versions => by(matches, |a, b| b.versions.len().cmp(&a.versions.len())),
        CatalogSort::Code => by(matches, |a, b| a.code.cmp(&b.code)),
    }
    Ok(())
}

#[derive(Default)]
struct Filters<'a> {
    object_type: Option<&'a ObjectType>,
    status: Option<OperationalStatus>,
    published: Option<bool>,
    needle: Option<String>,
    campus: Option<&'a str>,
    department: Option<&'a str>,
    visibility: Option<Visibility>,
    // У старой ручки нет языковых правил, поиск использует только исходное название.
    locale: Option<CatalogLocale>,
}

impl<'a> From<&ObjectList<'a>> for Filters<'a> {
    fn from(list: &ObjectList<'a>) -> Self {
        let (mut filters, text) = match list {
            ObjectList::Legacy(q) => (
                Self {
                    object_type: q.object_type.as_ref(),
                    status: q.status,
                    published: q.published,
                    ..Self::default()
                },
                q.q.as_deref(),
            ),
            ObjectList::Catalog(q) => (
                Self {
                    object_type: q.object_type.as_ref(),
                    status: q.status,
                    published: q.published,
                    campus: q.campus.as_deref(),
                    department: q.department.as_deref(),
                    visibility: q.visibility,
                    locale: Some(q.locale.unwrap_or(CatalogLocale::Ru)),
                    ..Self::default()
                },
                q.q.as_deref().map(str::trim),
            ),
        };
        filters.needle = text.filter(|s| !s.is_empty()).map(str::to_lowercase);
        filters
    }
}

impl Filters<'_> {
    fn matches(&self, o: &RegistryObject, haystack: &mut String) -> bool {
        self.object_type.is_none_or(|t| &o.object_type == t)
            && self.status.is_none_or(|s| o.operational_status == s)
            && self.published.is_none_or(|p| {
                let published = if self.locale.is_some() {
                    o.published_version()
                        .is_some_and(|v| !v.version_label.is_empty())
                } else {
                    o.current_published_version_id.is_some()
                };
                published == p
            })
            && self.campus.is_none_or(|c| o.campus.as_deref() == Some(c))
            && self.department.is_none_or(|d| o.department == d)
            && self.visibility.is_none_or(|v| {
                o.visibility_with_version(o.published_version().or_else(|| o.versions.last())) == v
            })
            && self.needle.as_ref().is_none_or(|needle| {
                if self
                    .locale
                    .and_then(|locale| translated_name(o, locale))
                    .is_some_and(|name| name.to_lowercase().contains(needle))
                {
                    return true;
                }
                haystack.clear();
                haystack.push_str(&o.name);
                for field in [
                    o.code.as_str(),
                    o.owner.as_str(),
                    o.department.as_str(),
                    o.campus.as_deref().unwrap_or(""),
                ] {
                    haystack.push(' ');
                    haystack.push_str(field);
                }
                haystack.to_lowercase().contains(needle)
            })
    }
}

fn translated_name(o: &RegistryObject, locale: CatalogLocale) -> Option<&str> {
    match locale {
        CatalogLocale::Ru => None,
        CatalogLocale::En => o
            .translations
            .get("en")?
            .get("name")
            .map(String::as_str)
            .filter(|name| !name.trim().is_empty()),
    }
}
