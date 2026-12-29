//! Small, explicit subset of JSON Schema accepted by the public MCP bindings.
//! Unsupported keywords are rejected at registration, never silently ignored.
use anyhow::{Result, bail, ensure};
use serde_json::Value;

pub(super) fn check(schema: &Value) -> Result<()> {
    ensure!(
        schema["type"] == "object",
        "A tool schema must be an object"
    );
    validate_node(schema, 0)
}

fn validate_node(schema: &Value, depth: usize) -> Result<()> {
    ensure!(depth <= 16, "MCP schema nesting exceeds 16");
    let Some(fields) = schema.as_object() else {
        bail!("Expected a schema object")
    };
    let valid_type = |v: &Value| {
        matches!(
            v.as_str(),
            Some("object" | "array" | "string" | "boolean" | "integer" | "number" | "null")
        )
    };
    ensure!(
        valid_type(&schema["type"])
            || schema["type"]
                .as_array()
                .is_some_and(|items| !items.is_empty() && items.iter().all(valid_type)),
        "Invalid type"
    );
    for (key, value) in fields {
        match key.as_str() {
            "type" => {}
            "description" if value.is_string() => {}
            "properties" if value.is_object() => {
                for (_, field) in value.as_object().unwrap() {
                    validate_node(field, depth + 1)?;
                }
            }
            "additionalProperties" if value.is_boolean() => {}
            "items" | "additionalProperties" => validate_node(value, depth + 1)?,
            "required" if value.is_array() => {
                for key in value.as_array().unwrap() {
                    ensure!(
                        key.as_str()
                            .is_some_and(|k| schema["properties"].get(k).is_some()),
                        "Required property must be in properties"
                    );
                }
            }
            "enum" if value.is_array() => {}
            "minimum" | "maximum" if value.is_number() => {}
            "maxLength" | "minLength" | "maxItems" | "minItems" if value.is_u64() => {}
            _ => bail!("Unsupported or invalid schema field {key}"),
        }
    }
    Ok(())
}

pub(super) fn validate(schema: &Value, value: &Value) -> Result<()> {
    let matches_type = |t: &Value| match t.as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("boolean") => value.is_boolean(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("number") => value.is_number(),
        Some("null") => value.is_null(),
        _ => false,
    };
    let valid = matches_type(&schema["type"])
        || schema["type"]
            .as_array()
            .is_some_and(|items| items.iter().any(matches_type));
    ensure!(valid, "Expected {}", schema["type"]);
    if let Some(set) = schema["enum"].as_array() {
        ensure!(
            set.contains(value),
            "Unsupported value. {}",
            schema["description"]
                .as_str()
                .unwrap_or("Choose one of the published values.")
        );
    }
    if let Some(map) = value.as_object() {
        for key in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            ensure!(map.contains_key(key), "Required argument {key} is missing");
        }
        for (key, v) in map {
            let rule = schema["properties"]
                .get(key)
                .or_else(|| schema.get("additionalProperties"));
            if let Some(rule) = rule {
                ensure!(rule != false, "Unknown argument {key}");
                if rule != true {
                    validate(rule, v).map_err(|e| anyhow::anyhow!("{key}: {e}"))?;
                }
            }
        }
    }
    if let Some(array) = value.as_array() {
        let len = array.len() as u64;
        ensure!(
            len >= schema["minItems"].as_u64().unwrap_or(0)
                && len <= schema["maxItems"].as_u64().unwrap_or(u64::MAX),
            "Array length is out of range"
        );
        if let Some(item) = schema.get("items") {
            for v in array {
                validate(item, v)?;
            }
        }
    }
    if let Some(text) = value.as_str() {
        let len = text.chars().count() as u64;
        ensure!(
            len >= schema["minLength"].as_u64().unwrap_or(0)
                && len <= schema["maxLength"].as_u64().unwrap_or(u64::MAX),
            "Text length is out of range"
        );
    }
    if let Some(number) = value.as_f64() {
        ensure!(
            number >= schema["minimum"].as_f64().unwrap_or(f64::NEG_INFINITY)
                && number <= schema["maximum"].as_f64().unwrap_or(f64::INFINITY),
            "Number is out of range"
        );
    }
    Ok(())
}
