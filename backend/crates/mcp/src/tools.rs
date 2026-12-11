use agents::AgentPrincipal;
use serde_json::{Value, json};
use tools::{Effect, ToolSpec};

pub fn annotations(spec: &ToolSpec) -> Value {
    let read = spec.effect == Effect::Read;
    json!({
        "readOnlyHint": read,
        "destructiveHint": false,
        "idempotentHint": read,
        "openWorldHint": false,
    })
}

pub fn entry(spec: &ToolSpec) -> Value {
    json!({
        "name": spec.name,
        "description": spec.description,
        "inputSchema": spec.input_schema,
        "annotations": annotations(spec),
    })
}

pub fn list(principal: &AgentPrincipal) -> Value {
    let tools: Vec<Value> = principal.tools().into_iter().map(entry).collect();
    json!({ "tools": tools })
}

#[cfg(test)]
mod tests {
    use tools::registry;

    use super::*;

    fn keys(value: &Value) -> Vec<&str> {
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn r3_entries_carry_the_schema_and_annotations() {
        for spec in registry() {
            let found = entry(spec);
            assert_eq!(
                keys(&found),
                ["annotations", "description", "inputSchema", "name"]
            );
            assert_eq!(found["name"], spec.name);
            assert_eq!(found["description"], spec.description);
            assert_eq!(found["inputSchema"], spec.input_schema);
            assert_eq!(found["inputSchema"]["type"], "object", "{}", spec.name);
            let read = spec.effect == Effect::Read;
            let expected = json!({
                "readOnlyHint": read,
                "destructiveHint": false,
                "idempotentHint": read,
                "openWorldHint": false,
            });
            assert_eq!(annotations(spec), expected);
            assert_eq!(found["annotations"], expected);
        }
        let get = registry()
            .iter()
            .find(|spec| spec.name == "clients.get")
            .unwrap();
        assert_eq!(annotations(get)["readOnlyHint"], true);
        let create = registry()
            .iter()
            .find(|spec| spec.name == "clients.create")
            .unwrap();
        assert_eq!(annotations(create)["idempotentHint"], false);
    }
}
