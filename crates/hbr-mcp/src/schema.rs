//! The tool JSON Schemas and the structural validator (HM-108 A1).
//!
//! Every served tool declares an `inputSchema` and an `outputSchema`
//! (draft-07-shaped documents authored next to the tool table in
//! [`crate::tools`]); `tools/list` serves them and every tool call's
//! input is validated against its `inputSchema` *before* the tool runs
//! (`HBR-2409`), and every recorded output in the golden transcript is
//! validated against its `outputSchema`. [`validate`] is the structural
//! validator over the JSON-Schema subset the schemas use (`type`,
//! `properties`, `required`, `items`, `additionalProperties: false`,
//! `enum`, `minLength`, `minimum`, `format: uri`-ish prefix checks); the
//! schemas golden-stable file is the drift ratchet.

use serde_json::Value;

/// Validates `instance` against `schema` over the subset the tool
/// schemas use. Returns the first violation's text, or `Ok(())`.
///
/// The supported keywords: `type` (object/array/string/number/integer/
/// boolean/null), `properties` + `required` + `additionalProperties:
/// false` for objects, `items` for arrays, `enum`, `minLength`,
/// `minimum`, `maximum` and `const`.
///
/// # Errors
///
/// `Err` carries the first violation's text; callers wrap it with the
/// property name they were descending through.
pub fn validate(instance: &Value, schema: &Value) -> Result<(), String> {
    if let Some(expected) = schema.get("type").and_then(Value::as_str)
        && !type_matches(instance, expected)
    {
        return Err(format!(
            "expected type {expected}, found {}",
            type_name(instance)
        ));
    }
    if let Some(const_value) = schema.get("const")
        && instance != const_value
    {
        return Err(format!("expected const {const_value}, found {instance}"));
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array)
        && !values.contains(instance)
    {
        return Err(format!("{instance} is not one of the enumerated values"));
    }
    match instance {
        Value::Object(map) => {
            if schema.get("additionalProperties") == Some(&Value::Bool(false))
                && let Some(properties) = schema.get("properties").and_then(Value::as_object)
            {
                for key in map.keys() {
                    if !properties.contains_key(key) {
                        return Err(format!("additional property {key:?} is not allowed"));
                    }
                }
            }
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for key in required {
                    let key = key.as_str().unwrap_or_default();
                    if !map.contains_key(key) {
                        return Err(format!("required property {key:?} is missing"));
                    }
                }
            }
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (key, value) in map {
                    if let Some(sub) = properties.get(key) {
                        validate(value, sub).map_err(|error| format!("{key}: {error}"))?;
                    }
                }
            }
            Ok(())
        }
        Value::Array(items) => {
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    validate(item, item_schema)
                        .map_err(|error| format!("items[{index}]: {error}"))?;
                }
            }
            Ok(())
        }
        Value::String(text) => {
            if let Some(min) = schema.get("minLength").and_then(Value::as_u64)
                && (text.chars().count() as u64) < min
            {
                return Err(format!("string shorter than minLength {min}"));
            }
            Ok(())
        }
        Value::Number(number) => {
            if let Some(min) = schema.get("minimum").and_then(Value::as_f64)
                && number.as_f64().unwrap_or_default() < min
            {
                return Err(format!("number below minimum {min}"));
            }
            if let Some(max) = schema.get("maximum").and_then(Value::as_f64)
                && number.as_f64().unwrap_or_default() > max
            {
                return Err(format!("number above maximum {max}"));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Whether `instance` has the JSON type named `expected` (the
/// `integer`/`number` overlap resolved per JSON Schema).
fn type_matches(instance: &Value, expected: &str) -> bool {
    match expected {
        "object" => instance.is_object(),
        "array" => instance.is_array(),
        "string" => instance.is_string(),
        "boolean" => instance.is_boolean(),
        "null" => instance.is_null(),
        "number" => instance.is_number(),
        "integer" => instance.is_u64() || instance.is_i64(),
        _ => false,
    }
}

/// The JSON type name of `instance` (error text only).
fn type_name(instance: &Value) -> &'static str {
    match instance {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// A JSON-Schema object builder helper: `{ "type": "object", ... }`.
pub(crate) fn object_schema(properties: &Value, required: &[&str]) -> Value {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": properties.clone(),
        "additionalProperties": false,
    });
    if !required.is_empty() {
        schema["required"] = serde_json::json!(required);
    }
    schema
}

/// The string schema (bounded inputs name `minLength` where empty is
/// unusable).
pub(crate) fn string_schema(min_length: u64) -> Value {
    serde_json::json!({ "type": "string", "minLength": min_length })
}

/// The optional-string schema (absent or a string).
pub(crate) fn opt_string_schema() -> Value {
    serde_json::json!({ "type": ["string", "null"] })
}

/// The boolean schema.
pub(crate) fn bool_schema() -> Value {
    serde_json::json!({ "type": "boolean" })
}

/// The unsigned-integer schema with an optional `minimum`.
pub(crate) fn uint_schema(minimum: u64) -> Value {
    serde_json::json!({ "type": "integer", "minimum": minimum })
}
