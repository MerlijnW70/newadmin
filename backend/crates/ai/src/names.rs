use tools::registry;

pub fn to_api(name: &str) -> String {
    name.replace('.', "_")
}

pub fn from_api(name: &str) -> Option<&'static str> {
    registry()
        .iter()
        .map(|spec| spec.name)
        .find(|registered| to_api(registered) == name)
}
