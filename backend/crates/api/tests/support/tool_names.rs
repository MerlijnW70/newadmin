use kernel::MembershipRole;
use serde_json::Value;

pub fn role_tools(role: MembershipRole) -> Vec<&'static str> {
    tools::tools_for(role)
        .iter()
        .map(|spec| spec.name)
        .collect()
}

pub fn listed_names(tools: &Value) -> Vec<String> {
    tools
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}
