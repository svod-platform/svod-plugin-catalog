use std::collections::BTreeSet;

use async_trait::async_trait;
use diesel::dsl::sql;
use diesel::prelude::*;
use diesel::sql_types::{Jsonb, Nullable, Text};
use diesel_async::RunQueryDsl;
use serde_json::Value;
use svod_kernel::error::ApiResult;
use svod_kernel::storage::internal;
use svod_kernel::suggestions::Suggestions;

use super::{MemCatalog, PgCatalog, card_versions, registry_objects};

#[derive(Clone, Copy)]
enum Field {
    Department,
    Owner,
    Campus,
    Code,
    Version(&'static str),
}

impl Field {
    fn for_kind(kind: &str) -> Option<Self> {
        Some(match kind {
            "department" => Self::Department,
            "owner" => Self::Owner,
            "campus" => Self::Campus,
            "object" => Self::Code,
            "deployment_zone" => Self::Version("deploymentZone"),
            "model_class" => Self::Version("modelClass"),
            _ => return None,
        })
    }
}

impl PgCatalog {
    async fn suggest(&self, field: Field) -> ApiResult<Vec<String>> {
        let mut conn = self.pool.get().await.map_err(internal)?;
        let table = registry_objects::table;
        match field {
            Field::Department => {
                table
                    .select(registry_objects::department)
                    .distinct()
                    .load(&mut *conn)
                    .await
            }
            Field::Owner => {
                table
                    .select(registry_objects::owner)
                    .distinct()
                    .load(&mut *conn)
                    .await
            }
            Field::Campus => table
                .select(registry_objects::campus)
                .distinct()
                .load::<Option<String>>(&mut *conn)
                .await
                .map(|values| values.into_iter().flatten().collect()),
            Field::Code => {
                table
                    .select(registry_objects::code)
                    .distinct()
                    .load(&mut *conn)
                    .await
            }
            Field::Version(key) => {
                // `->` preserves JSON types: numbers and objects do not become strings.
                let value = sql::<Nullable<Jsonb>>("card_versions.data -> ").bind::<Text, _>(key);
                card_versions::table
                    .select(value)
                    .distinct()
                    .load::<Option<Value>>(&mut *conn)
                    .await
                    .map(|values| {
                        values
                            .into_iter()
                            .filter_map(|value| match value {
                                Some(Value::String(text)) => Some(text),
                                _ => None,
                            })
                            .collect()
                    })
            }
        }
        .map_err(internal)
    }
}

#[async_trait]
impl Suggestions for PgCatalog {
    async fn values(&self, kind: &str) -> Vec<String> {
        let Some(field) = Field::for_kind(kind) else {
            return Vec::new();
        };
        let mut values = match self.suggest(field).await {
            Ok(values) => values,
            Err(error) => {
                tracing::warn!(kind, %error, "Failed to retrieve catalog suggestions");
                return Vec::new();
            }
        };
        values.retain(|value| !value.trim().is_empty());
        values.sort_unstable();
        values
    }
}

#[async_trait]
impl Suggestions for MemCatalog {
    async fn values(&self, kind: &str) -> Vec<String> {
        let Some(field) = Field::for_kind(kind) else {
            return Vec::new();
        };
        let objects = match self.objects.read() {
            Ok(objects) => objects,
            Err(error) => {
                tracing::warn!(kind, %error, "Failed to retrieve catalog suggestions");
                return Vec::new();
            }
        };
        let mut values = BTreeSet::new();
        for object in objects.iter() {
            let value = match field {
                Field::Department => Some(object.department.as_str()),
                Field::Owner => Some(object.owner.as_str()),
                Field::Campus => object.campus.as_deref(),
                Field::Code => Some(object.code.as_str()),
                Field::Version(key) => {
                    values.extend(
                        object
                            .versions
                            .iter()
                            .filter_map(|version| version.data.get(key)?.as_str())
                            .filter(|value| !value.trim().is_empty()),
                    );
                    None
                }
            };
            if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
                values.insert(value);
            }
        }
        values.into_iter().map(str::to_owned).collect()
    }
}
