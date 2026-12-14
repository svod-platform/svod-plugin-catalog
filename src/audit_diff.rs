//! Что на что изменилось — строкой для журнала аудита.
//!
//! Событие правки версии содержало только название действия: «Изменение версии
//! 0.1». Кто и когда — есть, что именно — нет, и восстановить ход правок можно
//! было только по памяти автора.
//!
//! Значения кладутся в уже существующее поле `detail`, поэтому модель хранения
//! не меняется. Меняется другое: `detail` теперь может содержать содержимое
//! версии, а версии видны не всем — см. отсечение при чтении журнала.
//!
//! Длина ограничена нарочно. У карточки полсотни полей, часть — длинные тексты;
//! журнал, в котором одно событие занимает экран, читать невозможно, а хранить
//! полную копию правки — это уже не история, а вторая база версий.

use serde_json::Value;
use svod_kernel::domain::models::Translations;

/// Одно изменение: подпись поля и значения по краям правки.
pub struct FieldChange {
    pub label: String,
    pub before: String,
    pub after: String,
}

/// Сколько полей перечисляем поимённо, прежде чем свернуть остаток в счётчик.
const MAX_FIELDS: usize = 8;
/// Предел на одно значение в символах (не в байтах — режем по границе символа).
const MAX_VALUE: usize = 60;

/// Значение поля строкой — в том виде, в каком его читают в журнале.
///
/// Пусто показывается прочерком: «Назначение: → текст» читается как сбой
/// отрисовки, «Назначение: — → текст» — как заполнение пустого поля.
pub fn value_str(v: &Value) -> String {
    let s = match v {
        Value::Null => String::new(),
        Value::Bool(b) => (if *b { "да" } else { "нет" }).to_string(),
        Value::String(s) => s.trim().to_string(),
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.trim().to_string(),
                other => other.to_string(),
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    };
    if s.is_empty() {
        return "—".to_string();
    }
    truncate(&s)
}

fn truncate(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i == MAX_VALUE {
            out.push('…');
            return out;
        }
        out.push(c);
    }
    out
}

/// Строка для `detail`: «Назначение: было → стало; Теги: а, б → а, в».
///
/// Без изменений — `None`: событие остаётся с одним названием действия, как
/// раньше, и пустая приписка не мозолит глаза.
pub fn render(changes: &[FieldChange]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    let shown = changes
        .iter()
        .take(MAX_FIELDS)
        .map(|c| format!("{}: {} → {}", c.label, c.before, c.after))
        .collect::<Vec<_>>()
        .join("; ");
    let rest = changes.len().saturating_sub(MAX_FIELDS);
    if rest == 0 {
        Some(shown)
    } else {
        Some(format!("{shown}; и ещё полей: {rest}"))
    }
}

/// Что менялось в переводах: локаль, поле, было, стало.
///
/// Правила слияния повторяем ровно те же, что у `merge_translations`: пустое
/// значение удаляет перевод, значения тримятся. Расхождение здесь означало бы,
/// что журнал рассказывает не про то, что записано.
pub fn translation_changes(
    current: &Translations,
    incoming: &Translations,
) -> Vec<(String, String, String, String)> {
    let mut out = Vec::new();
    for (locale, fields) in incoming {
        for (field, value) in fields {
            let after = value.trim();
            let before = current
                .get(locale)
                .and_then(|m| m.get(field))
                .map(String::as_str)
                .unwrap_or("");
            if before != after {
                out.push((
                    locale.clone(),
                    field.clone(),
                    before.to_string(),
                    after.to_string(),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ch(label: &str, before: &str, after: &str) -> FieldChange {
        FieldChange {
            label: label.into(),
            before: before.into(),
            after: after.into(),
        }
    }

    #[test]
    fn empty_renders_as_dash() {
        assert_eq!(value_str(&Value::Null), "—");
        assert_eq!(value_str(&json!("   ")), "—");
        assert_eq!(value_str(&json!([])), "—");
    }

    #[test]
    fn list_joins_with_commas() {
        assert_eq!(value_str(&json!(["СЭД", "ЕЛК"])), "СЭД, ЕЛК");
    }

    #[test]
    fn bool_renders_as_word() {
        assert_eq!(value_str(&json!(true)), "да");
        assert_eq!(value_str(&json!(false)), "нет");
    }

    #[test]
    fn long_value_truncates_on_char_boundary() {
        // Кириллица занимает два байта: обрезка по байтам здесь бы запаниковала.
        let long = "я".repeat(200);
        let out = value_str(&json!(long));
        assert_eq!(out.chars().count(), MAX_VALUE + 1);
        assert!(out.ends_with('…'));
    }

    fn tr(pairs: &[(&str, &str, &str)]) -> Translations {
        let mut m = Translations::new();
        for (loc, field, val) in pairs {
            m.entry(loc.to_string())
                .or_default()
                .insert(field.to_string(), val.to_string());
        }
        m
    }

    #[test]
    fn translation_change_is_seen() {
        let cur = tr(&[("en", "purpose", "old")]);
        let inc = tr(&[("en", "purpose", "new")]);
        assert_eq!(
            translation_changes(&cur, &inc),
            vec![(
                "en".to_string(),
                "purpose".to_string(),
                "old".to_string(),
                "new".to_string()
            )]
        );
    }

    #[test]
    fn same_translation_is_not_a_change() {
        // Тримминг — как в merge_translations: иначе журнал рассказывал бы про
        // правку, которой в хранилище не произошло.
        let cur = tr(&[("en", "purpose", "same")]);
        let inc = tr(&[("en", "purpose", "  same ")]);
        assert!(translation_changes(&cur, &inc).is_empty());
    }

    #[test]
    fn cleared_translation_is_a_change() {
        let cur = tr(&[("en", "purpose", "old")]);
        let inc = tr(&[("en", "purpose", "")]);
        let out = translation_changes(&cur, &inc);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].3, "");
    }

    #[test]
    fn no_changes_no_detail() {
        assert!(render(&[]).is_none());
    }

    #[test]
    fn lists_changes_separated_by_semicolon() {
        let out = render(&[ch("Назначение", "было", "стало"), ch("Теги", "а", "б")]);
        assert_eq!(
            out.as_deref(),
            Some("Назначение: было → стало; Теги: а → б")
        );
    }

    #[test]
    fn overflow_collapses_into_counter() -> anyhow::Result<()> {
        use anyhow::Context;

        let many: Vec<_> = (0..MAX_FIELDS + 3)
            .map(|i| ch(&format!("Поле {i}"), "а", "б"))
            .collect();
        let out = render(&many).context("missing audit diff")?;
        assert!(out.ends_with("и ещё полей: 3"), "{out}");
        assert_eq!(out.matches(" → ").count(), MAX_FIELDS);
        Ok(())
    }
}
