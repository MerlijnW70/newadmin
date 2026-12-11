use serde_json::{Value, json};

use crate::jsonrpc::RpcError;

pub const SUPPORTED_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
pub const DEFAULT_VERSION: &str = "2025-03-26";
pub const VERSION_HEADER: &str = "mcp-protocol-version";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const INSTRUCTIONS: &str = "Read tools return data from the books. Write tools never change \
     the books directly: each call creates a proposal, which a person may need to approve before \
     it is applied.";

pub fn supported(version: &str) -> Option<&'static str> {
    SUPPORTED_VERSIONS
        .into_iter()
        .find(|known| *known == version)
}

pub fn negotiate(requested: &str) -> &'static str {
    supported(requested).unwrap_or(SUPPORTED_VERSIONS[0])
}

pub fn header_version(header: Option<&str>) -> Option<&'static str> {
    match header {
        None => Some(DEFAULT_VERSION),
        Some(version) => supported(version),
    }
}

pub fn initialize(params: Option<&Value>, server_name: &str) -> Result<Value, RpcError> {
    let requested = params
        .and_then(|params| params.get("protocolVersion"))
        .and_then(Value::as_str)
        .ok_or(RpcError::INVALID_PARAMS)?;
    Ok(json!({
        "protocolVersion": negotiate(requested),
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": server_name, "version": SERVER_VERSION },
        "instructions": INSTRUCTIONS,
    }))
}

pub fn ping() -> Value {
    json!({})
}
