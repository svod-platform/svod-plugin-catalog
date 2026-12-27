//! What changed into what — a string for the audit log.
//!
//! The version edit event contained only the action name: “Version change 0.1”. It showed who and
//! when, but not what changed; reconstructing the edit history depended on the author's memory.
//!
//! Values go into the existing `detail` field, so the storage model does not change. What changes
//! is that `detail` can now contain version contents, and versions are not visible to everyone—see
//! the filtering when reading the audit log.
//!
//! The length is deliberately limited. A record has dozens of fields, some with long text; an event
//! that takes up a whole screen makes the log impossible to read. Storing a full copy of every edit
//! would be a second version database, not a history.

use serde_json::Value;
use svod_kernel::domain::models::Translations;

/// One change: the field label and the values before and after the edit.
pub struct FieldChange {
    pub label: String,
    pub before: String,
    pub after: String,
}

/// How many fields to list by name before collapsing the rest into a count.
const MAX_FIELDS: usize = 8;
/// Maximum length per value, in characters (not bytes—we truncate at a character boundary).
const MAX_VALUE: usize = 60;

/// The field value as a string, in the form shown in the audit log.
///
/// An empty value is shown as a dash: “Purpose: → text” looks like a rendering error, while
/// “Purpose: — → text” clearly shows an empty field being filled.
pub fn value_str(v: &Value) -> String {
    let s = match v {
        Value::Null => String::new(),
        Value::Bool(b) => (if *b { "yes" } else { "no" }).to_string(),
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

/// String for `detail`: “Purpose: was → became; Tags: a, b → a, c”.
///
/// No changes means `None`: the event keeps just the action name, as before, and an empty note does
/// not clutter the log.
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
        Some(format!("{shown}; and {rest} more fields"))
    }
}

/// What changed in translations: locale, field, before, and after.
///
/// We repeat exactly the same merge rules as `merge_translations`: an empty value removes the
/// translation, and values are trimmed. Any difference here would mean the log describes something
/// other than what was stored.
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
        assert_eq!(value_str(&json!(["DMS", "SSO"])), "DMS, SSO");
    }

    #[test]
    fn bool_renders_as_word() {
        assert_eq!(value_str(&json!(true)), "yes");
        assert_eq!(value_str(&json!(false)), "no");
    }

    #[test]
    fn long_value_truncates_on_char_boundary() {
        // Each character uses two UTF-8 bytes. Truncating at an arbitrary byte offset can split a
        // character.
        let long = "é".repeat(200);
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
        // Trimming works as in merge_translations; otherwise, the log would describe an edit that
        // never happened in storage.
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
        let out = render(&[ch("Purpose", "was", "now"), ch("Tags", "a", "b")]);
        assert_eq!(out.as_deref(), Some("Purpose: was → now; Tags: a → b"));
    }
    #[test]
    fn overflow_collapses_into_counter() -> anyhow::Result<()> {
        use anyhow::Context;

        let many: Vec<_> = (0..MAX_FIELDS + 3)
            .map(|i| ch(&format!("Field {i}"), "a", "b"))
            .collect();
        let out = render(&many).context("missing audit diff")?;
        assert!(out.ends_with("and 3 more fields"), "{out}");
        assert_eq!(out.matches(" → ").count(), MAX_FIELDS);
        Ok(())
    }
}
