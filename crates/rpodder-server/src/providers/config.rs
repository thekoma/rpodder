//! Plugin settings against the plugin's schema (docs/specs/provider-plugins.md,
//! "Plugin configuration: schema, versions and reconcile"). Pure functions:
//! the registry, the sync and the admin API share them, so they cannot
//! disagree on what a stored value means.

use serde_json::{Map, Value};

use rpodder_provider_sdk::{ConfigField, validate_value};

/// The stored settings after a registration's reconcile.
#[derive(Debug, Default, PartialEq)]
pub struct Reconciled {
    pub config: Map<String, Value>,
    /// Stored keys no longer in the schema.
    pub removed: Vec<String>,
    /// Stored values that no longer fit their field.
    pub invalid: Vec<String>,
    /// `"<key>: needs a value"`, one per required field left without one.
    pub breaking: Vec<String>,
}

/// Reconciles stored settings with a (possibly new) schema:
/// 1. for each field, in order, a stored value that passes `validate_value`
///    is kept; one that does not is dropped, listed in `invalid`, and the
///    field is treated as missing. A missing field takes its `default` when
///    it has one; otherwise a required one is listed in `breaking`, an
///    optional one stays unset;
/// 2. stored keys that are not in `fields` are listed in `removed` and
///    dropped.
pub fn reconcile(stored: &Map<String, Value>, fields: &[ConfigField]) -> Reconciled {
    let mut out = Reconciled::default();
    for field in fields {
        let kept = match stored.get(&field.key) {
            Some(value) if validate_value(field, value).is_ok() => Some(value.clone()),
            Some(_) => {
                out.invalid.push(field.key.clone());
                None
            }
            None => None,
        };
        match kept.or_else(|| field.default.clone()) {
            Some(value) => {
                out.config.insert(field.key.clone(), value);
            }
            None if field.required => out.breaking.push(format!("{}: needs a value", field.key)),
            None => {}
        }
    }
    out.removed = stored
        .keys()
        .filter(|key| !fields.iter().any(|f| &f.key == *key))
        .cloned()
        .collect();
    out
}

/// The value each field has in effect: the stored one when it passes
/// `validate_value`, else the field's default; a key without either is
/// absent. The sync builds the plugin's `Config` from it, the admin PUT checks
/// `missing_config` with it, and the admin API shows it.
pub fn effective_config(stored: &Map<String, Value>, fields: &[ConfigField]) -> Map<String, Value> {
    fields
        .iter()
        .filter_map(|field| {
            let value = stored
                .get(&field.key)
                .filter(|value| validate_value(field, value).is_ok())
                .cloned()
                .or_else(|| field.default.clone())?;
            Some((field.key.clone(), value))
        })
        .collect()
}

/// The keys of required fields absent from `config` (an effective config),
/// in schema order.
pub fn missing_required(fields: &[ConfigField], config: &Map<String, Value>) -> Vec<String> {
    fields
        .iter()
        .filter(|f| f.required && !config.contains_key(&f.key))
        .map(|f| f.key.clone())
        .collect()
}

/// The `providers.config` column as a JSON object; None when the text is not
/// one (the caller then starts from no settings).
pub fn parse_stored(text: &str) -> Option<Map<String, Value>> {
    serde_json::from_str(text).ok()
}
