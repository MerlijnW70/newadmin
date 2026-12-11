use serde_json::{Value, json};

pub const JSONRPC_VERSION: &str = "2.0";
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: &'static str,
}

impl RpcError {
    pub const PARSE: RpcError = RpcError {
        code: PARSE_ERROR,
        message: "Parse error",
    };
    pub const INVALID_REQUEST: RpcError = RpcError {
        code: INVALID_REQUEST,
        message: "Invalid Request",
    };
    pub const METHOD_NOT_FOUND: RpcError = RpcError {
        code: METHOD_NOT_FOUND,
        message: "Method not found",
    };
    pub const INVALID_PARAMS: RpcError = RpcError {
        code: INVALID_PARAMS,
        message: "Invalid params",
    };

    pub fn to_json(self) -> Value {
        json!({ "code": self.code, "message": self.message })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request(Request),
    Notification(Notification),
}

impl Message {
    pub fn method(&self) -> &str {
        match self {
            Message::Request(request) => &request.method,
            Message::Notification(notification) => &notification.method,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rejection {
    pub id: Value,
    pub error: RpcError,
}

impl Rejection {
    pub fn to_json(&self) -> Value {
        failure(&self.id, self.error)
    }
}

pub fn is_id(value: &Value) -> bool {
    match value {
        Value::String(_) => true,
        Value::Number(number) => number.is_i64() || number.is_u64(),
        _ => false,
    }
}

fn reject(id: Value, error: RpcError) -> Rejection {
    Rejection { id, error }
}

pub fn parse(body: &[u8]) -> Result<Message, Rejection> {
    let value: Value =
        serde_json::from_slice(body).map_err(|_| reject(Value::Null, RpcError::PARSE))?;
    let Value::Object(mut object) = value else {
        return Err(reject(Value::Null, RpcError::INVALID_REQUEST));
    };
    let id = object.remove("id");
    let reply_id = id.clone().filter(is_id).unwrap_or(Value::Null);
    let invalid = || reject(reply_id.clone(), RpcError::INVALID_REQUEST);
    if object.get("jsonrpc") != Some(&json!(JSONRPC_VERSION)) {
        return Err(invalid());
    }
    let Some(Value::String(method)) = object.remove("method") else {
        return Err(invalid());
    };
    let params = object.remove("params");
    match id {
        None => Ok(Message::Notification(Notification { method, params })),
        Some(id) if is_id(&id) => Ok(Message::Request(Request { id, method, params })),
        Some(_) => Err(invalid()),
    }
}

pub fn success(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": JSONRPC_VERSION, "id": id, "result": result })
}

pub fn failure(id: &Value, error: RpcError) -> Value {
    json!({ "jsonrpc": JSONRPC_VERSION, "id": id, "error": error.to_json() })
}
