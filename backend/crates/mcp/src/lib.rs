pub mod call;
pub mod jsonrpc;
pub mod protocol;
pub mod tools;

use agents::AgentPrincipal;
use db::Db;
use serde_json::Value;

use crate::jsonrpc::{Message, Request, RpcError, failure, success};

pub use jsonrpc::{Rejection, parse};
pub use protocol::{DEFAULT_VERSION, SUPPORTED_VERSIONS, VERSION_HEADER, header_version};

pub const INITIALIZE: &str = "initialize";
pub const PING: &str = "ping";
pub const TOOLS_LIST: &str = "tools/list";
pub const TOOLS_CALL: &str = "tools/call";

#[derive(Debug, Clone, Copy)]
pub struct Session<'a> {
    pub db: &'a Db,
    pub principal: &'a AgentPrincipal,
    pub server_name: &'a str,
}

pub async fn answer(session: &Session<'_>, request: &Request) -> Value {
    let params = request.params.as_ref();
    let result = match request.method.as_str() {
        INITIALIZE => protocol::initialize(params, session.server_name),
        PING => Ok(protocol::ping()),
        TOOLS_LIST => Ok(tools::list(session.principal)),
        TOOLS_CALL => call::call(session, params).await,
        _ => Err(RpcError::METHOD_NOT_FOUND),
    };
    match result {
        Ok(result) => success(&request.id, result),
        Err(error) => failure(&request.id, error),
    }
}

pub async fn respond(session: &Session<'_>, message: &Message) -> Option<Value> {
    match message {
        Message::Request(request) => Some(answer(session, request).await),
        Message::Notification(_) => None,
    }
}
