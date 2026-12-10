//! Checks responses against `priv/openapi.yaml` (OpenAPI 3.1, so JSON Schema 2020-12): for
//! tests, so the Rust API keeps the spec's shapes. Reusable from any test as
//! `crate::web::api::items::openapi_check::assert_schema(&value, "Item")`.

use std::sync::OnceLock;

use serde_json::Value;

/// The whole spec, as JSON, read once.
fn spec() -> &'static Value {
    static SPEC: OnceLock<Value> = OnceLock::new();
    SPEC.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../priv/openapi.yaml");
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("reading {path}: {e}"));
        serde_yaml::from_str(&text).expect("openapi.yaml parses")
    })
}

/// Panics, listing what's wrong, unless `value` is a valid `components.schemas.<schema>`.
pub fn assert_schema(value: &Value, schema: &str) {
    let mut root = spec().clone();
    let map = root.as_object_mut().expect("the spec is an object");
    assert!(
        spec()["components"]["schemas"].get(schema).is_some(),
        "no schema {schema} in openapi.yaml"
    );
    map.insert(
        "$ref".into(),
        Value::String(format!("#/components/schemas/{schema}")),
    );
    let validator = jsonschema::draft202012::new(&root).expect("the spec's schemas compile");
    let errors: Vec<String> = validator
        .iter_errors(value)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect();
    assert!(
        errors.is_empty(),
        "not a valid {schema}:\n{}\n{value:#}",
        errors.join("\n")
    );
}

/// [`assert_schema`] for each element of an array.
pub fn assert_each(value: &Value, schema: &str) {
    for v in value.as_array().expect("an array") {
        assert_schema(v, schema);
    }
}
