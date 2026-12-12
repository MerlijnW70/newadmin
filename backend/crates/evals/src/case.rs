use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ai::MessagesResponse;
use kernel::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const KIND_DIRS: [&str; 4] = ["extraction", "chat", "bank", "quote"];
pub const FIXTURES_DIR: &str = "fixtures";
pub const OPEN: &str = "{{";
pub const CLOSE: &str = "}}";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Extraction,
    Chat,
    Bank,
    Quote,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Extraction => "extraction",
            Kind::Chat => "chat",
            Kind::Bank => "bank",
            Kind::Quote => "quote",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteInput {
    pub client: String,
    pub request: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CaseInput {
    Text(String),
    Quote(QuoteInput),
}

impl CaseInput {
    pub fn text(&self) -> Option<&str> {
        match self {
            CaseInput::Text(text) => Some(text),
            CaseInput::Quote(_) => None,
        }
    }

    pub fn quote(&self) -> Option<&QuoteInput> {
        match self {
            CaseInput::Text(_) => None,
            CaseInput::Quote(quote) => Some(quote),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaseLocale {
    Nl,
    En,
}

impl CaseLocale {
    pub fn as_str(self) -> &'static str {
        match self {
            CaseLocale::Nl => "nl",
            CaseLocale::En => "en",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Organization {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetupStep {
    #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub tool: String,
    pub input: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub organization: Organization,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<SetupStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExpectedStep {
    pub tool: String,
    pub input_subset: Map<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoProposal {
    #[serde(rename = "no_proposal")]
    NoProposal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Expected {
    Steps(Vec<ExpectedStep>),
    Nothing(NoProposal),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub id: String,
    pub kind: Kind,
    pub locale: CaseLocale,
    pub setup: Setup,
    pub input: CaseInput,
    pub expected: Expected,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale_contains: Option<String>,
    pub recorded: Vec<MessagesResponse>,
    #[serde(skip)]
    pub file: PathBuf,
}

pub type Refs = BTreeMap<String, String>;

fn invalid(file: &Path, message: impl std::fmt::Display) -> AppError {
    AppError::Internal(format!("case file {}: {message}", file.display()))
}

pub fn parse_case(file: &Path, text: &str) -> AppResult<Case> {
    let mut case: Case = serde_json::from_str(text).map_err(|error| invalid(file, error))?;
    case.file = file.to_path_buf();
    Ok(case)
}

pub fn load_cases(dir: &Path) -> AppResult<Vec<Case>> {
    let mut cases = Vec::new();
    for kind in KIND_DIRS {
        let folder = dir.join(kind);
        let entries = std::fs::read_dir(&folder).map_err(|error| invalid(&folder, error))?;
        let mut files = Vec::new();
        for entry in entries {
            let path = entry.map_err(|error| invalid(&folder, error))?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                files.push(path);
            }
        }
        files.sort();
        for path in files {
            let text = std::fs::read_to_string(&path).map_err(|error| invalid(&path, error))?;
            let relative = Path::new(kind).join(path.file_name().unwrap_or_default());
            let case = parse_case(&relative, &text)?;
            if case.kind.as_str() != kind {
                return Err(invalid(&relative, format!("kind is not {kind}")));
            }
            cases.push(case);
        }
    }
    Ok(cases)
}

pub fn fixture(dir: &Path, name: &str) -> AppResult<Vec<u8>> {
    let path = dir.join(FIXTURES_DIR).join(name);
    std::fs::read(&path).map_err(|error| invalid(&path, error))
}

pub fn write_case(dir: &Path, case: &Case) -> AppResult<PathBuf> {
    let path = dir.join(&case.file);
    let mut text = serde_json::to_string_pretty(case).map_err(|error| invalid(&path, error))?;
    text.push('\n');
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| invalid(parent, error))?;
    }
    std::fs::write(&path, text).map_err(|error| invalid(&path, error))?;
    Ok(path)
}

pub fn fill_text(text: &str, refs: &Refs) -> AppResult<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start + OPEN.len()..];
        let Some(end) = after.find(CLOSE) else {
            break;
        };
        let key = &after[..end];
        let id = refs
            .get(key)
            .ok_or_else(|| AppError::Internal(format!("unknown reference {OPEN}{key}{CLOSE}")))?;
        out.push_str(&rest[..start]);
        out.push_str(id);
        rest = &after[end + CLOSE.len()..];
    }
    out.push_str(rest);
    Ok(out)
}

pub fn fill(value: &Value, refs: &Refs) -> AppResult<Value> {
    Ok(match value {
        Value::String(text) => Value::String(fill_text(text, refs)?),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| fill(item, refs))
                .collect::<AppResult<_>>()?,
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| Ok((key.clone(), fill(item, refs)?)))
                .collect::<AppResult<_>>()?,
        ),
        other => other.clone(),
    })
}

pub fn template(value: &Value, refs: &Refs) -> Value {
    match value {
        Value::String(text) => Value::String(refs.iter().fold(text.clone(), |text, (key, id)| {
            text.replace(id.as_str(), &format!("{OPEN}{key}{CLOSE}"))
        })),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| template(item, refs)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), template(item, refs)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn fill_response(response: &MessagesResponse, refs: &Refs) -> AppResult<MessagesResponse> {
    Ok(MessagesResponse {
        content: response
            .content
            .iter()
            .map(|block| fill(block, refs))
            .collect::<AppResult<_>>()?,
        ..response.clone()
    })
}

pub fn template_response(response: &MessagesResponse, refs: &Refs) -> MessagesResponse {
    MessagesResponse {
        content: response
            .content
            .iter()
            .map(|block| template(block, refs))
            .collect(),
        ..response.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn refs() -> Refs {
        Refs::from([
            ("bakery".to_string(), "id-1".to_string()),
            ("draft".to_string(), "id-22".to_string()),
        ])
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn r1_references_are_filled_anywhere_in_a_string() {
        assert_eq!(fill_text("{{bakery}}", &refs()).unwrap(), "id-1");
        let text = fill_text("a {{bakery}} b {{draft}} c", &refs()).unwrap();
        assert_eq!(text, "a id-1 b id-22 c");
        assert_eq!(fill_text("no refs", &refs()).unwrap(), "no refs");
        assert_eq!(fill_text("open {{ only", &refs()).unwrap(), "open {{ only");
        assert_eq!(fill_text("}} {{draft}}", &refs()).unwrap(), "}} id-22");
        let unknown = fill_text("x {{nope}}", &refs()).unwrap_err();
        assert_eq!(
            unknown.to_string(),
            "internal error: unknown reference {{nope}}"
        );
    }

    #[test]
    fn r1_fill_and_template_walk_arrays_and_objects() {
        let value = json!({ "id": "{{draft}}", "n": 2, "list": ["{{bakery}}", null, true] });
        let filled = fill(&value, &refs()).unwrap();
        assert_eq!(
            filled,
            json!({ "id": "id-22", "n": 2, "list": ["id-1", null, true] })
        );
        assert_eq!(template(&filled, &refs()), value);
        assert!(fill(&json!([{ "a": "{{x}}" }]), &refs()).is_err());
        let text = template(&json!("see id-22 and id-1"), &refs());
        assert_eq!(text, json!("see {{draft}} and {{bakery}}"));
    }

    #[test]
    fn r1_cases_load_from_the_kind_folders_in_name_order() {
        let dir = temp_dir("cases-load");
        for kind in KIND_DIRS {
            std::fs::create_dir_all(dir.join(kind)).unwrap();
        }
        let source =
            std::fs::read_to_string(crate::cases_dir().join("chat/chat-nl-create-client.json"));
        let source = source.unwrap();
        let mut second: Value = serde_json::from_str(&source).unwrap();
        second["id"] = json!("b-case");
        std::fs::write(dir.join("chat/b.json"), second.to_string()).unwrap();
        std::fs::write(dir.join("chat/a.json"), &source).unwrap();
        std::fs::write(dir.join("chat/notes.txt"), "not a case").unwrap();
        let cases = load_cases(&dir).unwrap();
        let ids: Vec<&str> = cases.iter().map(|case| case.id.as_str()).collect();
        assert_eq!(ids, ["chat-nl-create-client", "b-case"]);
        assert_eq!(cases[0].file, Path::new("chat").join("a.json"));
        std::fs::write(dir.join("bank/c.json"), &source).unwrap();
        let wrong = load_cases(&dir).unwrap_err().to_string();
        let file = Path::new("bank").join("c.json");
        let message = format!(
            "internal error: case file {}: kind is not bank",
            file.display()
        );
        assert_eq!(wrong, message);
        std::fs::write(dir.join("bank/c.json"), "{").unwrap();
        assert!(load_cases(&dir).unwrap_err().to_string().contains("c.json"));
        std::fs::remove_dir_all(dir.join("bank")).unwrap();
        assert!(load_cases(&dir).unwrap_err().to_string().contains("bank"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn r1_fixtures_are_read_from_the_fixtures_folder() {
        let bytes = fixture(&crate::cases_dir(), "receipt.png").unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
        let missing = fixture(&crate::cases_dir(), "missing.pdf").unwrap_err();
        assert!(missing.to_string().contains("missing.pdf"), "{missing}");
    }

    #[test]
    fn r1_a_written_case_round_trips() {
        let dir = temp_dir("cases-write");
        let source =
            std::fs::read_to_string(crate::cases_dir().join("bank/bank-nl-exact-match.json"));
        let case = parse_case(Path::new("bank/x.json"), &source.unwrap()).unwrap();
        let path = write_case(&dir, &case).unwrap();
        assert_eq!(path, dir.join("bank/x.json"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("}\n") && !text.contains('\r'));
        assert_eq!(parse_case(Path::new("bank/x.json"), &text).unwrap(), case);
        std::fs::write(dir.join("blocked"), "file").unwrap();
        let blocked = Case {
            file: PathBuf::from("blocked/x.json"),
            ..case
        };
        assert!(write_case(&dir, &blocked).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
