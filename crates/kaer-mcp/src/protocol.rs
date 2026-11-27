//! Model Context Protocol wire types (JSON-RPC 2.0 envelope + MCP payloads).
//!
//! Field names follow the MCP specification exactly (camelCase). Optional
//! fields are omitted when `None`; unknown fields from peers are ignored so
//! newer servers and clients keep working.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::fmt;

/// The newest protocol revision this crate speaks.
pub const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";

/// Every protocol revision this crate accepts, newest first.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// The JSON-RPC version string carried by every message.
pub const JSONRPC_VERSION: &str = "2.0";

/// JSON-RPC: invalid JSON was received.
pub const PARSE_ERROR: i64 = -32700;
/// JSON-RPC: the JSON sent is not a valid request object.
pub const INVALID_REQUEST: i64 = -32600;
/// JSON-RPC: the method does not exist or is not available.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// JSON-RPC: invalid method parameters.
pub const INVALID_PARAMS: i64 = -32602;
/// JSON-RPC: internal error.
pub const INTERNAL_ERROR: i64 = -32603;
/// MCP: the requested resource does not exist.
pub const RESOURCE_NOT_FOUND: i64 = -32002;

/// Returns true when `version` is a protocol revision we support.
pub fn is_supported_version(version: &str) -> bool {
    SUPPORTED_PROTOCOL_VERSIONS.contains(&version)
}

/// Version negotiation: the client's requested version when we support it,
/// otherwise our latest.
pub fn negotiate_version(requested: Option<&str>) -> &'static str {
    requested
        .and_then(|r| SUPPORTED_PROTOCOL_VERSIONS.iter().copied().find(|v| *v == r))
        .unwrap_or(LATEST_PROTOCOL_VERSION)
}

// ---------------------------------------------------------------------------
// JSON-RPC envelope
// ---------------------------------------------------------------------------

/// A JSON-RPC request id: an integer or a string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    /// Integer id.
    Number(i64),
    /// String id.
    String(String),
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RequestId::Number(n) => write!(f, "{n}"),
            RequestId::String(s) => write!(f, "{s}"),
        }
    }
}

impl From<i64> for RequestId {
    fn from(n: i64) -> Self {
        RequestId::Number(n)
    }
}

impl From<&str> for RequestId {
    fn from(s: &str) -> Self {
        RequestId::String(s.to_string())
    }
}

/// A JSON-RPC error object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    /// Error code (see the constants in this module).
    pub code: i64,
    /// Short human readable message.
    pub message: String,
    /// Optional extra data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcError {
    /// Builds an error with the given code and message.
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        JsonRpcError { code, message: message.into(), data: None }
    }
    /// -32700 parse error.
    pub fn parse_error(message: impl Into<String>) -> Self {
        Self::new(PARSE_ERROR, message)
    }
    /// -32600 invalid request.
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(INVALID_REQUEST, message)
    }
    /// -32601 method not found.
    pub fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("method not found: {method}"))
    }
    /// -32602 invalid params.
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }
    /// -32603 internal error.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, message)
    }
    /// Attaches `data`.
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

impl fmt::Display for JsonRpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for JsonRpcError {}

/// A JSON-RPC request (expects a response).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    /// Always "2.0".
    pub jsonrpc: String,
    /// Correlation id.
    pub id: RequestId,
    /// Method name.
    pub method: String,
    /// Parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcRequest {
    /// Builds a request.
    pub fn new(id: RequestId, method: impl Into<String>, params: Option<Value>) -> Self {
        JsonRpcRequest { jsonrpc: JSONRPC_VERSION.into(), id, method: method.into(), params }
    }
}

/// A JSON-RPC notification (no response).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    /// Always "2.0".
    pub jsonrpc: String,
    /// Method name.
    pub method: String,
    /// Parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl JsonRpcNotification {
    /// Builds a notification.
    pub fn new(method: impl Into<String>, params: Option<Value>) -> Self {
        JsonRpcNotification { jsonrpc: JSONRPC_VERSION.into(), method: method.into(), params }
    }
}

/// A JSON-RPC response: exactly one of `result` / `error` is set.
/// `id` is `None` (serialized as `null`) only for parse / invalid request errors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    /// Always "2.0".
    pub jsonrpc: String,
    /// The request id this answers.
    pub id: Option<RequestId>,
    /// Success payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Failure payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    /// A success response.
    pub fn success(id: RequestId, result: Value) -> Self {
        JsonRpcResponse { jsonrpc: JSONRPC_VERSION.into(), id: Some(id), result: Some(result), error: None }
    }
    /// An error response.
    pub fn failure(id: Option<RequestId>, error: JsonRpcError) -> Self {
        JsonRpcResponse { jsonrpc: JSONRPC_VERSION.into(), id, result: None, error: Some(error) }
    }
    /// Serializes to a JSON value.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
    /// Like [`JsonRpcResponse::to_value`], moving `result` into the value
    /// instead of copying it (results can hold megabytes of base64).
    pub fn into_value(self) -> Value {
        let mut out = Map::with_capacity(3);
        out.insert("jsonrpc".into(), Value::String(self.jsonrpc));
        out.insert("id".into(), self.id.map_or(Value::Null, |id| serde_json::to_value(id).unwrap_or(Value::Null)));
        if let Some(r) = self.result {
            out.insert("result".into(), r);
        }
        if let Some(e) = self.error {
            out.insert("error".into(), serde_json::to_value(e).unwrap_or(Value::Null));
        }
        Value::Object(out)
    }
    /// Converts into `Ok(result)` or `Err(error)`.
    pub fn into_result(self) -> Result<Value, JsonRpcError> {
        match (self.error, self.result) {
            (Some(e), _) => Err(e),
            (None, Some(r)) => Ok(r),
            (None, None) => Ok(Value::Object(Map::new())),
        }
    }
}

/// Why a JSON value is not a JSON-RPC message (answered with -32600).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidMessage {
    /// The id, when one could be read.
    pub id: Option<RequestId>,
    /// What is wrong.
    pub message: String,
}

impl InvalidMessage {
    fn new(id: Option<RequestId>, message: &str) -> Self {
        InvalidMessage { id, message: message.to_string() }
    }

    /// The -32600 error response to send back.
    pub fn into_response(self) -> JsonRpcResponse {
        JsonRpcResponse::failure(self.id, JsonRpcError::invalid_request(self.message))
    }
}

/// Any single JSON-RPC message.
#[derive(Clone, Debug, PartialEq)]
pub enum JsonRpcMessage {
    /// A request.
    Request(JsonRpcRequest),
    /// A notification.
    Notification(JsonRpcNotification),
    /// A response.
    Response(JsonRpcResponse),
}

impl JsonRpcMessage {
    /// Classifies one JSON value (not a batch). Returns an invalid request
    /// error (with the id when one could be read) when it is not a message.
    pub fn from_value(value: Value) -> Result<JsonRpcMessage, InvalidMessage> {
        let mut obj = match value {
            Value::Object(o) => o,
            _ => return Err(InvalidMessage::new(None, "message must be a JSON object")),
        };
        let id = match obj.get("id") {
            None | Some(Value::Null) => None,
            Some(v) => match serde_json::from_value::<RequestId>(v.clone()) {
                Ok(id) => Some(id),
                Err(_) => return Err(InvalidMessage::new(None, "id must be an integer or a string")),
            },
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
            return Err(InvalidMessage::new(id, "jsonrpc must be \"2.0\""));
        }
        // `params` and `result` are moved out, not copied: they can be large.
        let params = match obj.remove("params") {
            None | Some(Value::Null) => None,
            Some(p @ (Value::Object(_) | Value::Array(_))) => Some(p),
            Some(_) => return Err(InvalidMessage::new(id, "params must be an object or array")),
        };
        if let Some(method) = obj.get("method") {
            let method = match method.as_str() {
                Some(m) => m.to_string(),
                None => return Err(InvalidMessage::new(id, "method must be a string")),
            };
            return Ok(match id {
                Some(id) => JsonRpcMessage::Request(JsonRpcRequest::new(id, method, params)),
                None => JsonRpcMessage::Notification(JsonRpcNotification::new(method, params)),
            });
        }
        if obj.contains_key("result") || obj.contains_key("error") {
            let error = match obj.get("error") {
                None | Some(Value::Null) => None,
                Some(e) => match serde_json::from_value::<JsonRpcError>(e.clone()) {
                    Ok(e) => Some(e),
                    Err(_) => return Err(InvalidMessage::new(id, "malformed error object")),
                },
            };
            let result = if error.is_some() { None } else { obj.remove("result") };
            return Ok(JsonRpcMessage::Response(JsonRpcResponse {
                jsonrpc: JSONRPC_VERSION.into(),
                id,
                result,
                error,
            }));
        }
        Err(InvalidMessage::new(id, "message has neither method nor result/error"))
    }

    /// Serializes to a JSON value.
    pub fn to_value(&self) -> Value {
        let v = match self {
            JsonRpcMessage::Request(r) => serde_json::to_value(r),
            JsonRpcMessage::Notification(n) => serde_json::to_value(n),
            JsonRpcMessage::Response(r) => serde_json::to_value(r),
        };
        v.unwrap_or(Value::Null)
    }
}

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

/// Name and version of a client or server implementation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Implementation {
    /// Programmatic name.
    pub name: String,
    /// Display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Version string.
    #[serde(default)]
    pub version: String,
}

impl Implementation {
    /// Builds an implementation description.
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Implementation { name: name.into(), title: None, version: version.into() }
    }
}

/// `tools` server capability.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsCapability {
    /// Server emits `notifications/tools/list_changed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_changed: Option<bool>,
}

/// `resources` server capability.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesCapability {
    /// Supports `resources/subscribe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscribe: Option<bool>,
    /// Emits `notifications/resources/list_changed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_changed: Option<bool>,
}

/// `prompts` server capability.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptsCapability {
    /// Emits `notifications/prompts/list_changed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_changed: Option<bool>,
}

/// What a server offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCapabilities {
    /// Tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsCapability>,
    /// Resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourcesCapability>,
    /// Prompts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompts: Option<PromptsCapability>,
    /// Logging (`{}` when supported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logging: Option<Value>,
    /// Completions (`{}` when supported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completions: Option<Value>,
    /// Non-standard capabilities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experimental: Option<Value>,
}

/// What a client offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCapabilities {
    /// Roots (`{listChanged}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roots: Option<Value>,
    /// Sampling (`{}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling: Option<Value>,
    /// Elicitation (`{}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elicitation: Option<Value>,
    /// Non-standard capabilities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experimental: Option<Value>,
}

/// `initialize` request params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    /// Version the client wants.
    pub protocol_version: String,
    /// Client capabilities.
    #[serde(default)]
    pub capabilities: ClientCapabilities,
    /// Client identity.
    pub client_info: Implementation,
}

/// `initialize` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    /// Negotiated version.
    pub protocol_version: String,
    /// Server capabilities.
    #[serde(default)]
    pub capabilities: ServerCapabilities,
    /// Server identity.
    pub server_info: Implementation,
    /// Usage hints for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

/// Behaviour hints for a tool (all advisory).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The tool does not modify its environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
    /// The tool may perform destructive updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    /// Repeating a call with the same args has no additional effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
    /// The tool talks to an open world of external entities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_world_hint: Option<bool>,
}

/// A tool definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    /// Unique name.
    pub name: String,
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What the tool does (for the model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// JSON Schema of the arguments (an object schema).
    #[serde(default = "empty_object_schema")]
    pub input_schema: Value,
    /// JSON Schema of `structuredContent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Behaviour hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<ToolAnnotations>,
    /// Extra metadata (`_meta`).
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

fn empty_object_schema() -> Value {
    serde_json::json!({"type": "object"})
}

impl Tool {
    /// A tool with a name, description and input schema.
    pub fn new(name: impl Into<String>, description: impl Into<String>, input_schema: Value) -> Self {
        Tool {
            name: name.into(),
            title: None,
            description: Some(description.into()),
            input_schema,
            output_schema: None,
            annotations: None,
            meta: None,
        }
    }
}

/// Params of list requests (`tools/list`, `resources/list`, `prompts/list`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedParams {
    /// Opaque cursor from the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// `tools/list` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListToolsResult {
    /// One page of tools.
    pub tools: Vec<Tool>,
    /// Cursor for the next page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `tools/call` params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallToolParams {
    /// Tool name.
    pub name: String,
    /// Arguments object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Value>,
    /// Request metadata (`progressToken`).
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Text content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextContent {
    /// The text.
    pub text: String,
    /// Optional audience / priority annotations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

/// Base64 image or audio content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaContent {
    /// Base64 data.
    pub data: String,
    /// MIME type (`image/png`, `audio/wav`, …).
    pub mime_type: String,
    /// Optional annotations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

/// A link to a resource the client may read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceLink {
    /// Resource URI.
    pub uri: String,
    /// Name.
    pub name: String,
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// Size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Optional annotations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

/// Contents of a resource: text or base64 blob.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ResourceContents {
    /// Text contents.
    Text {
        /// Resource URI.
        uri: String,
        /// MIME type.
        #[serde(default, rename = "mimeType", skip_serializing_if = "Option::is_none")]
        mime_type: Option<String>,
        /// The text.
        text: String,
    },
    /// Binary contents.
    Blob {
        /// Resource URI.
        uri: String,
        /// MIME type.
        #[serde(default, rename = "mimeType", skip_serializing_if = "Option::is_none")]
        mime_type: Option<String>,
        /// Base64 data.
        blob: String,
    },
}

/// A resource embedded in a result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedResource {
    /// The contents.
    pub resource: ResourceContents,
    /// Optional annotations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
}

/// One content block of a tool result or prompt message.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// `{"type":"text"}`
    Text(TextContent),
    /// `{"type":"image"}`
    Image(MediaContent),
    /// `{"type":"audio"}`
    Audio(MediaContent),
    /// `{"type":"resource_link"}`
    ResourceLink(ResourceLink),
    /// `{"type":"resource"}`
    Resource(EmbeddedResource),
    /// A content type this crate does not know; kept verbatim.
    Unknown(Value),
}

impl Content {
    /// Text block.
    pub fn text(text: impl Into<String>) -> Self {
        Content::Text(TextContent { text: text.into(), annotations: None })
    }
    /// Image block from base64 data.
    pub fn image(data: impl Into<String>, mime_type: impl Into<String>) -> Self {
        Content::Image(MediaContent { data: data.into(), mime_type: mime_type.into(), annotations: None })
    }
    /// Audio block from base64 data.
    pub fn audio(data: impl Into<String>, mime_type: impl Into<String>) -> Self {
        Content::Audio(MediaContent { data: data.into(), mime_type: mime_type.into(), annotations: None })
    }
    /// The text of a text block.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Content::Text(t) => Some(&t.text),
            _ => None,
        }
    }
    /// The `type` discriminator.
    pub fn kind(&self) -> &str {
        match self {
            Content::Text(_) => "text",
            Content::Image(_) => "image",
            Content::Audio(_) => "audio",
            Content::ResourceLink(_) => "resource_link",
            Content::Resource(_) => "resource",
            Content::Unknown(v) => v.get("type").and_then(Value::as_str).unwrap_or("unknown"),
        }
    }
}

fn tagged<T: Serialize>(kind: &str, inner: &T) -> Result<Value, serde_json::Error> {
    let mut v = serde_json::to_value(inner)?;
    if let Value::Object(map) = &mut v {
        // Put "type" first for readability.
        let mut out = Map::with_capacity(map.len() + 1);
        out.insert("type".into(), Value::String(kind.into()));
        for (k, val) in std::mem::take(map) {
            out.insert(k, val);
        }
        return Ok(Value::Object(out));
    }
    Ok(v)
}

impl Serialize for Content {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error as _;
        let v = match self {
            Content::Text(c) => tagged("text", c),
            Content::Image(c) => tagged("image", c),
            Content::Audio(c) => tagged("audio", c),
            Content::ResourceLink(c) => tagged("resource_link", c),
            Content::Resource(c) => tagged("resource", c),
            Content::Unknown(v) => Ok(v.clone()),
        }
        .map_err(S::Error::custom)?;
        v.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(deserializer)?;
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        let parsed = match kind.as_str() {
            "text" => serde_json::from_value(v).map(Content::Text),
            "image" => serde_json::from_value(v).map(Content::Image),
            "audio" => serde_json::from_value(v).map(Content::Audio),
            "resource_link" => serde_json::from_value(v).map(Content::ResourceLink),
            "resource" => serde_json::from_value(v).map(Content::Resource),
            _ => return Ok(Content::Unknown(v)),
        };
        parsed.map_err(D::Error::custom)
    }
}

/// `tools/call` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallToolResult {
    /// Content blocks (text first, for the model).
    #[serde(default)]
    pub content: Vec<Content>,
    /// Machine-readable result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_content: Option<Value>,
    /// True when the tool failed (the model should read the text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
    /// Extra metadata (`_meta`).
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl CallToolResult {
    /// A successful result with one text block.
    pub fn text(text: impl Into<String>) -> Self {
        CallToolResult { content: vec![Content::text(text)], ..Default::default() }
    }
    /// A failed result (`isError: true`) with one text block.
    pub fn error(text: impl Into<String>) -> Self {
        CallToolResult { content: vec![Content::text(text)], is_error: Some(true), ..Default::default() }
    }
    /// Adds `structuredContent`.
    pub fn with_structured(mut self, value: Value) -> Self {
        self.structured_content = Some(value);
        self
    }
    /// Appends a content block.
    pub fn with_content(mut self, content: Content) -> Self {
        self.content.push(content);
        self
    }
    /// True when `isError` is set.
    pub fn is_error(&self) -> bool {
        self.is_error.unwrap_or(false)
    }
    /// All text blocks joined with newlines.
    pub fn joined_text(&self) -> String {
        let parts: Vec<&str> = self.content.iter().filter_map(Content::as_text).collect();
        parts.join("\n")
    }
}

// ---------------------------------------------------------------------------
// Resources & prompts
// ---------------------------------------------------------------------------

/// A resource the server can provide.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    /// URI.
    pub uri: String,
    /// Name.
    pub name: String,
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// Size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// A parameterised resource (RFC 6570 URI template).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTemplate {
    /// URI template.
    pub uri_template: String,
    /// Name.
    pub name: String,
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

/// `resources/list` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListResourcesResult {
    /// One page of resources.
    pub resources: Vec<Resource>,
    /// Cursor for the next page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `resources/templates/list` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListResourceTemplatesResult {
    /// One page of templates.
    pub resource_templates: Vec<ResourceTemplate>,
    /// Cursor for the next page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `resources/read` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadResourceResult {
    /// The contents (one or more).
    pub contents: Vec<ResourceContents>,
}

/// A prompt argument.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptArgument {
    /// Name.
    pub name: String,
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Must be supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
}

/// A prompt template.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    /// Name.
    pub name: String,
    /// Display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Vec<PromptArgument>>,
}

/// Who a message is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// The user.
    User,
    /// The assistant.
    Assistant,
}

/// One message of a prompt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PromptMessage {
    /// Role.
    pub role: Role,
    /// Content.
    pub content: Content,
}

/// `prompts/list` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListPromptsResult {
    /// One page of prompts.
    pub prompts: Vec<Prompt>,
    /// Cursor for the next page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `prompts/get` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GetPromptResult {
    /// Description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Messages.
    pub messages: Vec<PromptMessage>,
}

// ---------------------------------------------------------------------------
// Utilities: progress, cancellation, logging
// ---------------------------------------------------------------------------

/// `notifications/progress` params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressParams {
    /// The token from the request's `_meta.progressToken`.
    pub progress_token: Value,
    /// Progress so far (monotonically increasing).
    pub progress: f64,
    /// Total, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<f64>,
    /// Status message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// `notifications/cancelled` params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelledParams {
    /// The request to cancel.
    pub request_id: RequestId,
    /// Why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Syslog-style log levels (`logging/setLevel`, `notifications/message`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoggingLevel {
    /// Debug.
    Debug,
    /// Info.
    Info,
    /// Notice.
    Notice,
    /// Warning.
    Warning,
    /// Error.
    Error,
    /// Critical.
    Critical,
    /// Alert.
    Alert,
    /// Emergency.
    Emergency,
}

/// `logging/setLevel` params.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetLevelParams {
    /// Minimum level to send.
    pub level: LoggingLevel,
}

/// Method names used by this crate.
pub mod methods {
    /// Lifecycle: start.
    pub const INITIALIZE: &str = "initialize";
    /// Lifecycle: client is ready.
    pub const INITIALIZED: &str = "notifications/initialized";
    /// Liveness check.
    pub const PING: &str = "ping";
    /// List tools.
    pub const TOOLS_LIST: &str = "tools/list";
    /// Call a tool.
    pub const TOOLS_CALL: &str = "tools/call";
    /// Tool list changed.
    pub const TOOLS_LIST_CHANGED: &str = "notifications/tools/list_changed";
    /// List resources.
    pub const RESOURCES_LIST: &str = "resources/list";
    /// List resource templates.
    pub const RESOURCES_TEMPLATES_LIST: &str = "resources/templates/list";
    /// Read a resource.
    pub const RESOURCES_READ: &str = "resources/read";
    /// List prompts.
    pub const PROMPTS_LIST: &str = "prompts/list";
    /// Get a prompt.
    pub const PROMPTS_GET: &str = "prompts/get";
    /// Set the log level.
    pub const LOGGING_SET_LEVEL: &str = "logging/setLevel";
    /// Log message notification.
    pub const LOG_MESSAGE: &str = "notifications/message";
    /// Progress notification.
    pub const PROGRESS: &str = "notifications/progress";
    /// Cancellation notification.
    pub const CANCELLED: &str = "notifications/cancelled";
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn negotiation() {
        assert_eq!(negotiate_version(Some("2024-11-05")), "2024-11-05");
        assert_eq!(negotiate_version(Some("2025-03-26")), "2025-03-26");
        assert_eq!(negotiate_version(Some("1999-01-01")), LATEST_PROTOCOL_VERSION);
        assert_eq!(negotiate_version(None), LATEST_PROTOCOL_VERSION);
    }

    #[test]
    fn content_round_trip() {
        let r = CallToolResult::text("hi")
            .with_content(Content::image("AAA", "image/png"))
            .with_structured(json!({"ok": true}));
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(
            v,
            json!({"content": [{"type":"text","text":"hi"},{"type":"image","data":"AAA","mimeType":"image/png"}],
                   "structuredContent": {"ok": true}})
        );
        let back: CallToolResult = serde_json::from_value(v).unwrap();
        assert_eq!(back, r);
        let odd: Content = serde_json::from_value(json!({"type":"hologram","x":1})).unwrap();
        assert_eq!(odd.kind(), "hologram");
        assert_eq!(serde_json::to_value(&odd).unwrap(), json!({"type":"hologram","x":1}));
        let link: Content =
            serde_json::from_value(json!({"type":"resource_link","uri":"file:///a","name":"a"})).unwrap();
        assert!(matches!(link, Content::ResourceLink(_)));
        let emb: Content = serde_json::from_value(
            json!({"type":"resource","resource":{"uri":"x://1","blob":"AA==","mimeType":"image/png"}}),
        )
        .unwrap();
        assert!(matches!(emb, Content::Resource(EmbeddedResource { resource: ResourceContents::Blob { .. }, .. })));
    }

    #[test]
    fn tool_field_names() {
        let mut t = Tool::new("render", "See a frame", json!({"type":"object"}));
        t.annotations = Some(ToolAnnotations { read_only_hint: Some(true), ..Default::default() });
        t.output_schema = Some(json!({"type":"object"}));
        let v = serde_json::to_value(&t).unwrap();
        assert_eq!(v["inputSchema"], json!({"type":"object"}));
        assert_eq!(v["outputSchema"], json!({"type":"object"}));
        assert_eq!(v["annotations"]["readOnlyHint"], json!(true));
        assert!(v.get("title").is_none());
    }

    #[test]
    fn message_classification() {
        let m = JsonRpcMessage::from_value(json!({"jsonrpc":"2.0","id":1,"method":"ping"})).unwrap();
        assert!(matches!(m, JsonRpcMessage::Request(_)));
        let m = JsonRpcMessage::from_value(json!({"jsonrpc":"2.0","method":"x"})).unwrap();
        assert!(matches!(m, JsonRpcMessage::Notification(_)));
        let m = JsonRpcMessage::from_value(json!({"jsonrpc":"2.0","id":"a","result":{}})).unwrap();
        assert!(matches!(m, JsonRpcMessage::Response(_)));
        let e = JsonRpcMessage::from_value(json!({"jsonrpc":"1.0","id":3,"method":"x"})).unwrap_err();
        assert_eq!(e.id, Some(RequestId::Number(3)));
        assert_eq!(e.into_response().error.map(|e| e.code), Some(INVALID_REQUEST));
        assert!(JsonRpcMessage::from_value(json!(5)).is_err());
        assert!(JsonRpcMessage::from_value(json!({"jsonrpc":"2.0","id":1.5,"method":"x"})).is_err());
        let resp = JsonRpcResponse::failure(None, JsonRpcError::parse_error("bad"));
        assert_eq!(resp.to_value()["id"], Value::Null);
    }

    #[test]
    fn moving_conversions_match_copying_ones() {
        let responses = [
            JsonRpcResponse::success(RequestId::Number(7), json!({"content": [{"type": "image", "data": "AAAA"}]})),
            JsonRpcResponse::success(RequestId::from("a"), Value::Null),
            JsonRpcResponse::failure(None, JsonRpcError::parse_error("bad").with_data(json!({"at": 1}))),
            JsonRpcResponse::failure(Some(RequestId::Number(1)), JsonRpcError::method_not_found("x")),
        ];
        for r in responses {
            let copied = r.to_value();
            assert_eq!(serde_json::to_string(&r.into_value()).unwrap(), serde_json::to_string(&copied).unwrap());
        }
        let params = json!({"name": "render", "arguments": {"frames": [1, 2]}});
        let m = JsonRpcMessage::from_value(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": params}));
        assert_eq!(m.unwrap(), JsonRpcMessage::Request(JsonRpcRequest::new(RequestId::Number(3), "tools/call", Some(params))));
        let m = JsonRpcMessage::from_value(json!({"jsonrpc": "2.0", "id": 4, "result": {"big": "AAAA"}}));
        let JsonRpcMessage::Response(r) = m.unwrap() else { panic!("not a response") };
        assert_eq!(r.into_result().unwrap(), json!({"big": "AAAA"}));
    }
}
