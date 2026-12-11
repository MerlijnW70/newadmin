use serde_json::{Map, Value};
use utoipa::ToSchema;

pub const COMPONENTS_PREFIX: &str = "#/components/schemas/";
pub const DEFS_PREFIX: &str = "#/$defs/";
pub const DEFS: &str = "$defs";
pub const REF: &str = "$ref";

fn to_json<S: serde::Serialize>(schema: &S) -> Value {
    serde_json::to_value(schema).unwrap_or(Value::Null)
}

fn relink(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                match inner {
                    Value::String(text) if key == REF => {
                        if let Some(name) = text.strip_prefix(COMPONENTS_PREFIX) {
                            *text = format!("{DEFS_PREFIX}{name}");
                        }
                    }
                    _ => relink(inner),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(relink),
        _ => {}
    }
}

pub fn input_schema<T: ToSchema>() -> Value {
    let mut components = Vec::new();
    T::schemas(&mut components);
    let mut defs = Map::new();
    for (name, schema) in components {
        defs.insert(name, to_json(&schema));
    }
    let mut root = to_json(&T::schema());
    if let Value::Object(map) = &mut root
        && !defs.is_empty()
    {
        map.insert(DEFS.to_string(), Value::Object(defs));
    }
    relink(&mut root);
    root
}
