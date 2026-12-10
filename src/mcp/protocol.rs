//! The JSON-RPC 2.0 and MCP lifecycle pieces `sage mcp` needs: message classification, error
//! codes, responses, and protocol-version negotiation.

use serde_json::{json, Map, Value};

/// MCP protocol versions this server speaks, newest first. For the subset SAGE uses
/// (lifecycle, ping, `tools/list`, `tools/call` with text content) they differ only in fields
/// older clients ignore (tool `title` and `annotations`, server `instructions`).
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// The version offered to a client that asks for one this server doesn't know.
pub const LATEST_PROTOCOL_VERSION: &str = PROTOCOL_VERSIONS[0];

/// Invalid JSON.
pub const PARSE_ERROR: i64 = -32700;
/// Not a valid JSON-RPC request (wrong `jsonrpc`, missing `method`, bad `id`, empty batch).
pub const INVALID_REQUEST: i64 = -32600;
/// No such method.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// Bad parameters, including an unknown tool name (MCP: "Unknown tools").
pub const INVALID_PARAMS: i64 = -32602;
/// The server failed in a way that isn't the caller's fault.
pub const INTERNAL_ERROR: i64 = -32603;
/// A request other than `initialize` or `ping` before `initialize` (the code LSP uses).
pub const SERVER_NOT_INITIALIZED: i64 = -32002;

/// The version to answer `initialize` with: the client's if this server speaks it, else the
/// newest this server speaks (the client then decides whether it can continue).
pub fn negotiate(requested: &str) -> &'static str {
    PROTOCOL_VERSIONS.iter().copied().find(|v| *v == requested).unwrap_or(LATEST_PROTOCOL_VERSION)
}

/// The requests this server answers. Anything else is [`METHOD_NOT_FOUND`], before
/// `initialize` too.
pub const METHODS: [&str; 4] = ["initialize", "ping", "tools/list", "tools/call"];

/// Where MCP 2026-07-28 and later put the protocol version: in every request's `_meta`, with no
/// `initialize` handshake. This server speaks the handshake versions ([`PROTOCOL_VERSIONS`]);
/// clients that speak both eras probe with `server/discover` and fall back to `initialize` on
/// any error other than -32022 (UnsupportedProtocolVersion), which this server never sends.
pub const PER_REQUEST_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";

/// The sentence that tells a client of the per-request era what this server speaks.
pub fn era_hint() -> String {
    format!(
        "SAGE speaks MCP {} through the initialize handshake, not the per-request protocol of MCP 2026-07-28 and \
         later: send initialize first (clients that support both fall back to it)",
        PROTOCOL_VERSIONS.join(", ")
    )
}

/// The version a request declares in `params._meta` (the 2026-07-28 per-request envelope), if
/// any.
pub fn per_request_version(params: Option<&Value>) -> Option<&str> {
    params?.get("_meta")?.get(PER_REQUEST_VERSION_KEY)?.as_str()
}

/// The error message for a method this server doesn't answer.
pub fn method_not_found(method: &str) -> String {
    if method == "server/discover" {
        format!("Method not found: server/discover. {}.", era_hint())
    } else {
        format!("Method not found: {method}")
    }
}

/// The error message for a known method sent before `initialize`.
pub fn not_initialized(method: &str, params: Option<&Value>) -> String {
    match per_request_version(params) {
        Some(v) => format!("Server not initialized: {method} declares protocol version {v} in _meta. {}.", era_hint()),
        None => format!("Server not initialized: send initialize before {method}"),
    }
}

/// One message as one line of text (without the newline). U+0085, U+2028 and U+2029 are
/// written as `\u` escapes: serde_json leaves them raw, which is valid JSON, but a client that
/// splits its input on Unicode line breaks (Python's `str.splitlines`, some JavaScript line
/// readers) would cut the message in two. In serialized JSON they can only occur inside
/// strings, where the escape stands for the same character.
pub fn encode(msg: &Value) -> String {
    let text = msg.to_string();
    if !text.contains(['\u{85}', '\u{2028}', '\u{2029}']) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '\u{85}' => out.push_str("\\u0085"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

/// One incoming JSON-RPC message.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    /// A request: must be answered.
    Request { id: Value, method: String, params: Option<Value> },
    /// A notification: never answered.
    Notification { method: String, params: Option<Value> },
    /// A response to a request this server sent (it sends none): ignored.
    Response,
    /// Not valid JSON-RPC: answered with [`INVALID_REQUEST`] and `id` (null when unknown).
    Invalid { id: Value, message: String },
}

/// Classify a parsed message. MCP ids are strings or integers, never null.
pub fn classify(msg: Value) -> Incoming {
    let Value::Object(mut obj) = msg else {
        return Incoming::Invalid { id: Value::Null, message: "a JSON-RPC message must be an object".into() };
    };
    let id = obj.remove("id");
    let id_ok = |id: &Value| id.is_string() || id.is_i64() || id.is_u64();
    let reply_id = id.clone().filter(id_ok).unwrap_or(Value::Null);
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Incoming::Invalid { id: reply_id, message: "\"jsonrpc\" must be \"2.0\"".into() };
    }
    let method = match obj.remove("method") {
        Some(Value::String(m)) => m,
        Some(_) => return Incoming::Invalid { id: reply_id, message: "\"method\" must be a string".into() },
        None if id.is_some() && (obj.contains_key("result") || obj.contains_key("error")) => return Incoming::Response,
        None => return Incoming::Invalid { id: reply_id, message: "missing \"method\"".into() },
    };
    let params = obj.remove("params");
    if let Some(p) = &params {
        if !(p.is_object() || p.is_array()) {
            return Incoming::Invalid { id: reply_id, message: "\"params\" must be an object or an array".into() };
        }
    }
    match id {
        None => Incoming::Notification { method, params },
        Some(id) if id_ok(&id) => Incoming::Request { id, method, params },
        Some(_) => Incoming::Invalid {
            id: Value::Null,
            message: "\"id\" must be a string or an integer (MCP forbids null ids)".into(),
        },
    }
}

/// A success response.
pub fn response(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// An error response.
pub fn error(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

/// `params` as an object (`None`/null → empty). `Err` for an array or other type.
pub fn params_object(params: Option<Value>) -> Result<Map<String, Value>, String> {
    match params {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m),
        Some(_) => Err("params must be an object".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiates_known_versions_and_offers_the_newest_otherwise() {
        for v in PROTOCOL_VERSIONS {
            assert_eq!(negotiate(v), v);
        }
        assert_eq!(negotiate("1999-01-01"), LATEST_PROTOCOL_VERSION);
        assert_eq!(negotiate(""), LATEST_PROTOCOL_VERSION);
        // Newest first, so the fallback really is the newest.
        let mut sorted = PROTOCOL_VERSIONS;
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        assert_eq!(sorted, PROTOCOL_VERSIONS);
    }

    #[test]
    fn classifies_requests_notifications_and_responses() {
        assert_eq!(
            classify(json!({"jsonrpc": "2.0", "id": 7, "method": "ping"})),
            Incoming::Request { id: json!(7), method: "ping".into(), params: None }
        );
        assert_eq!(
            classify(json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list", "params": {}})),
            Incoming::Request { id: json!("a"), method: "tools/list".into(), params: Some(json!({})) }
        );
        assert_eq!(
            classify(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})),
            Incoming::Notification { method: "notifications/initialized".into(), params: None }
        );
        assert_eq!(classify(json!({"jsonrpc": "2.0", "id": 3, "result": {}})), Incoming::Response);
        assert_eq!(
            classify(json!({"jsonrpc": "2.0", "id": 3, "error": {"code": 1, "message": "x"}})),
            Incoming::Response
        );
    }

    #[test]
    fn rejects_invalid_messages_with_the_id_when_usable() {
        let invalid = |v: Value| match classify(v) {
            Incoming::Invalid { id, message } => (id, message),
            other => panic!("expected Invalid, got {other:?}"),
        };
        let (id, m) = invalid(json!({"id": 1, "method": "ping"}));
        assert_eq!(id, json!(1));
        assert!(m.contains("jsonrpc"), "{m}");
        let (id, m) = invalid(json!({"jsonrpc": "1.0", "id": "x", "method": "ping"}));
        assert_eq!((id, m.contains("2.0")), (json!("x"), true));
        let (id, m) = invalid(json!({"jsonrpc": "2.0", "id": 2}));
        assert_eq!((id, m.contains("method")), (json!(2), true));
        let (id, _) = invalid(json!({"jsonrpc": "2.0", "id": 2, "method": 5}));
        assert_eq!(id, json!(2));
        let (id, m) = invalid(json!({"jsonrpc": "2.0", "id": null, "method": "ping"}));
        assert_eq!((id, m.contains("null")), (Value::Null, true));
        let (id, _) = invalid(json!({"jsonrpc": "2.0", "id": 1.5, "method": "ping"}));
        assert_eq!(id, Value::Null);
        let (id, m) = invalid(json!({"jsonrpc": "2.0", "id": 4, "method": "ping", "params": "x"}));
        assert_eq!((id, m.contains("params")), (json!(4), true));
        let (id, _) = invalid(json!([1, 2]));
        assert_eq!(id, Value::Null);
        let (_, m) = invalid(json!("ping"));
        assert!(m.contains("object"), "{m}");
    }

    #[test]
    fn encoding_escapes_unicode_line_breaks_and_round_trips() {
        let text = "a\u{2028}b\u{2029}c\u{85}d \u{1F350} \"q\" \\ \n";
        let msg = response(&json!(1), json!({ "text": text, "k\u{2028}": 1 }));
        let line = encode(&msg);
        assert!(!line.contains(['\u{85}', '\u{2028}', '\u{2029}', '\n']), "{line}");
        assert!(line.contains("a\\u2028b\\u2029c\\u0085d"), "{line}");
        assert!(line.contains('\u{1F350}'), "other characters stay as they are: {line}");
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), msg, "the same message");
        let plain = response(&json!("x"), json!({ "text": "caf\u{e9}" }));
        assert_eq!(encode(&plain), plain.to_string());
    }

    #[test]
    fn unknown_methods_and_per_request_clients_get_actionable_messages() {
        assert!(METHODS.contains(&"tools/call") && !METHODS.contains(&"server/discover"));
        let m = method_not_found("server/discover");
        assert!(m.contains("initialize") && m.contains(LATEST_PROTOCOL_VERSION) && m.contains("2024-11-05"), "{m}");
        assert_eq!(method_not_found("resources/list"), "Method not found: resources/list");
        let modern = json!({ "_meta": { PER_REQUEST_VERSION_KEY: "2026-07-28" } });
        assert_eq!(per_request_version(Some(&modern)), Some("2026-07-28"));
        assert_eq!(per_request_version(Some(&json!({ "_meta": {} }))), None);
        assert_eq!(per_request_version(None), None);
        let m = not_initialized("tools/list", Some(&modern));
        assert!(m.contains("2026-07-28") && m.contains("send initialize first"), "{m}");
        assert_eq!(not_initialized("tools/list", None), "Server not initialized: send initialize before tools/list");
    }

    #[test]
    fn responses_and_errors_are_jsonrpc_2() {
        assert_eq!(response(&json!(1), json!({})), json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        assert_eq!(
            error(&Value::Null, PARSE_ERROR, "bad"),
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "bad"}})
        );
        assert_eq!(params_object(None).unwrap(), Map::new());
        assert_eq!(params_object(Some(json!({"a": 1}))).unwrap()["a"], 1);
        assert!(params_object(Some(json!([1]))).is_err());
    }
}
