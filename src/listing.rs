use std::cmp::Ordering;
use std::collections::BTreeSet;

use icu_collator::{Collator, options::CollatorOptions};
use icu_locale_core::locale;
use svod_kernel::domain::access::AuthUser;
use svod_kernel::domain::schema::ObjectSchema;
use svod_kernel::error::ApiResult;
use svod_kernel::storage::internal;

use crate::access::ObjectAccess;
use crate::dto::{CatalogLocale, CatalogPage, CatalogSort, ObjectSummary};
use crate::store::{
    CardVersion, ObjectList, ObjectType, OperationalStatus, RegistryObject, Visibility,
};

impl ObjectList<'_> {
    pub(crate) fn show_archived(&self, user: &AuthUser) -> bool {
        matches!(self, Self::Legacy(q) if q.include_archived == Some(true))
            && user.can(svod_kernel::authz::caps::ADMIN)
    }

    pub(crate) fn read<'a>(
        &self,
        objects: impl Iterator<Item = (&'a RegistryObject, ObjectAccess)>,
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
            .filter(|(o, access)| (show_archived || o.archived_at.is_none()) && access.can_read())
            .map(|(o, access)| ListEntry::new(o, user, access))
            .inspect(|entry| {
                // Как в фильтре каталога: все доступные подразделения, даже если
                // карточки не прошли языковой или пользовательские фильтры.
                let department = entry.object.department.as_str();
                if catalog && !department.is_empty() {
                    departments.insert(department);
                }
            })
            .filter(|entry| {
                (!only_bilingual || entry.object.bilingual) && filters.matches(entry, &mut haystack)
            });

        let (items, total) = match self {
            Self::Legacy(_) => {
                let items: Vec<_> = matches.map(|entry| entry.summary(schema)).collect();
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
                    .map(|entry| entry.summary(schema))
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

struct ListEntry<'a> {
    object: &'a RegistryObject,
    published: Option<&'a CardVersion>,
    face: Option<&'a CardVersion>,
    version_count: usize,
}

impl<'a> ListEntry<'a> {
    fn new(object: &'a RegistryObject, user: &AuthUser, access: ObjectAccess) -> Self {
        let mut published = object.published_version();
        let mut last = object.versions.last();
        let mut version_count = object.versions.len();
        if access == ObjectAccess::Delegated {
            published = published.filter(|v| access.can_read_version(object, user, v));
            last = None;
            version_count = 0;
            for version in &object.versions {
                if access.can_read_version(object, user, version) {
                    version_count += 1;
                    last = Some(version);
                }
            }
        }
        Self {
            object,
            published,
            face: published.or(last),
            version_count,
        }
    }

    fn summary(&self, schema: &ObjectSchema) -> ObjectSummary {
        ObjectSummary::with_versions(
            self.object,
            schema,
            self.published,
            self.face,
            self.version_count,
        )
    }
}

fn sort_matches(
    matches: &mut [ListEntry<'_>],
    sort: CatalogSort,
    locale: CatalogLocale,
) -> ApiResult<()> {
    fn by(
        matches: &mut [ListEntry<'_>],
        compare: impl Fn(&ListEntry<'_>, &ListEntry<'_>) -> Ordering,
    ) {
        matches.sort_unstable_by(|a, b| compare(a, b).then_with(|| a.object.id.cmp(&b.object.id)));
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
                    translated_name(a.object, locale).unwrap_or(&a.object.name),
                    translated_name(b.object, locale).unwrap_or(&b.object.name),
                )
            });
        }
        CatalogSort::Status => by(matches, |a, b| {
            a.object
                .operational_status
                .cmp(&b.object.operational_status)
        }),
        CatalogSort::Versions => by(matches, |a, b| b.version_count.cmp(&a.version_count)),
        CatalogSort::Code => by(matches, |a, b| a.object.code.cmp(&b.object.code)),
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
    fn matches(&self, entry: &ListEntry<'_>, haystack: &mut String) -> bool {
        let o = entry.object;
        self.object_type.is_none_or(|t| &o.object_type == t)
            && self.status.is_none_or(|s| o.operational_status == s)
            && self.published.is_none_or(|p| {
                let published = if self.locale.is_some() {
                    entry.published.is_some_and(|v| !v.version_label.is_empty())
                } else {
                    entry.published.is_some()
                };
                published == p
            })
            && self.campus.is_none_or(|c| o.campus.as_deref() == Some(c))
            && self.department.is_none_or(|d| o.department == d)
            && self
                .visibility
                .is_none_or(|v| o.visibility_with_version(entry.face) == v)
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
