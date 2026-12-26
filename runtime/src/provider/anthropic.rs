use super::HttpRequest;
use super::stream::{SseParser, StreamDecoder};
use super::types::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const API_VERSION: &str = "2023-06-01";

fn headers(cfg: &ResolvedConfig) -> Vec<(&'static str, String)> {
    let mut h = vec![("anthropic-version", API_VERSION.to_owned())];
    if let Some(k) = &cfg.api_key {
        h.push(("x-api-key", k.clone()));
    }
    h
}

/// Anthropic counts cache reads and cache writes apart from `input_tokens`; the prompt is all three.
fn usage(u: &Value) -> Usage {
    let (read, write) = (u["cache_read_input_tokens"].as_u64(), u["cache_creation_input_tokens"].as_u64());
    let input = u["input_tokens"].as_u64().map(|i| i + read.unwrap_or(0) + write.unwrap_or(0));
    Usage { input_tokens: input, output_tokens: u["output_tokens"].as_u64(), cached_tokens: read }
}

const CACHE: &str = r#"{"type":"ephemeral"}"#;

/// Prompt caching: breakpoints on the last tool, the system prompt, and the newest message. In an
/// agent loop each turn repeats the tools, the system prompt, and the history, so the next turn
/// reads all of it from the cache at a fraction of the price. Prompts under the model's minimum
/// cache size are simply not cached.
fn add_cache_breakpoints(body: &mut Value) {
    let mark = || serde_json::from_str::<Value>(CACHE).expect("cache control json");
    if let Some(last) = body["tools"].as_array_mut().and_then(|t| t.last_mut()) {
        last["cache_control"] = mark();
    }
    if let Some(s) = body["system"].as_str().map(str::to_owned) {
        body["system"] = json!([{ "type": "text", "text": s, "cache_control": mark() }]);
    }
    let last_block =
        body["messages"].as_array_mut().and_then(|m| m.last_mut()).and_then(|m| m["content"].as_array_mut()).and_then(|c| c.last_mut());
    if let Some(b) = last_block {
        b["cache_control"] = mark();
    }
}

pub fn chat_request(cfg: &ResolvedConfig, req: &ChatRequest) -> HttpRequest {
    let messages: Vec<Value> = req
        .messages
        .iter()
        .map(|m| {
            let content: Vec<Value> = m
                .content
                .iter()
                .filter_map(|p| match p {
                    ContentPart::Text { text } => Some(json!({ "type": "text", "text": text })),
                    ContentPart::ToolUse { id, name, input } => Some(json!({ "type": "tool_use", "id": id, "name": name, "input": input })),
                    ContentPart::ToolResult { tool_use_id, content, is_error, .. } => {
                        Some(json!({ "type": "tool_result", "tool_use_id": tool_use_id, "content": content, "is_error": is_error }))
                    }
                    ContentPart::Image { media_type, data } => {
                        Some(json!({ "type": "image", "source": { "type": "base64", "media_type": media_type, "data": data } }))
                    }
                    ContentPart::Reasoning { provider, model, text, signature }
                        if *provider == ProviderKind::Anthropic && model == &cfg.model =>
                    {
                        let mut b = json!({ "type": "thinking", "thinking": text.as_deref().unwrap_or("") });
                        if let Some(sig) = signature {
                            b["signature"] = json!(sig);
                        }
                        Some(b)
                    }
                    ContentPart::Reasoning { .. } => None,
                })
                .collect();
            json!({ "role": m.role, "content": content })
        })
        .collect();
    let mut body = json!({ "model": cfg.model, "max_tokens": req.max_tokens(), "messages": messages, "stream": true });
    if let Some(s) = req.system.as_deref().filter(|s| !s.is_empty()) {
        body["system"] = json!(s);
    }
    if let Some(t) = req.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(e) = req.effort.and_then(|e| effort(&cfg.model, e)) {
        body["output_config"] = json!({ "effort": e });
        if is_adaptive_thinking(&cfg.model) {
            body["thinking"] = json!({ "type": "adaptive" });
        }
    }
    if !req.tools.is_empty() {
        body["tools"] =
            req.tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.input_schema })).collect();
    }
    add_cache_breakpoints(&mut body);
    HttpRequest::post(cfg.endpoint("/v1/messages"), headers(cfg), body)
}

/// `output_config.effort` for the models that take it, else `None` (older models reject it). Opus 4.5
/// takes `low` to `high` and the 4.6 models have no `xhigh`, so a level they lack is lowered.
fn is_adaptive_thinking(model: &str) -> bool {
    let m = model.trim_start_matches("anthropic.");
    ["claude-fable", "claude-mythos", "claude-opus-5", "claude-sonnet-5", "claude-haiku-5", "claude-opus-4-7", "claude-opus-4-8"]
        .iter()
        .any(|p| m.starts_with(p))
}

fn effort(model: &str, e: Effort) -> Option<&'static str> {
    let m = model.trim_start_matches("anthropic.");
    let all = ["claude-fable", "claude-mythos", "claude-opus-5", "claude-sonnet-5", "claude-haiku-5", "claude-opus-4-7", "claude-opus-4-8"];
    if all.iter().any(|p| m.starts_with(p)) {
        Some(e.as_str())
    } else if m.starts_with("claude-opus-4-6") || m.starts_with("claude-sonnet-4-6") {
        Some(if e == Effort::Xhigh { "high" } else { e.as_str() })
    } else if m.starts_with("claude-opus-4-5") {
        Some(e.three_level())
    } else {
        None
    }
}

/// The reply size an agent turn asks for: room for a large edit or a long plan (requests always
/// stream, so a large value cannot hit an HTTP timeout). Model caps: Claude 3 4K, 3.5 8K, Opus 4
/// and 4.1 32K, Sonnet 3.7 / 4 / 4.5, Opus 4.5 and Haiku 4.5 64K, Claude 4.6 and later 128K.
pub fn output_tokens(model: &str) -> u32 {
    let m = model.trim_start_matches("anthropic.");
    if m.starts_with("claude-3-5") || m.starts_with("claude-3.5") {
        8_192
    } else if m.starts_with("claude-3-") && !m.starts_with("claude-3-7") {
        4_096
    } else if m == "claude-opus-4" || m.starts_with("claude-opus-4-1") || m.starts_with("claude-opus-4-2025") {
        32_000
    } else {
        64_000
    }
}

/// Context window in tokens: 1M for Claude 4.6 and later (Haiku 4.5: 200K), 200K for older models.
pub fn context_window(model: &str) -> usize {
    let m = model.trim_start_matches("anthropic.");
    let large = [
        "claude-fable",
        "claude-mythos",
        "claude-opus-5",
        "claude-sonnet-5",
        "claude-haiku-5",
        "claude-opus-4-6",
        "claude-opus-4-7",
        "claude-opus-4-8",
        "claude-sonnet-4-6",
    ];
    if large.iter().any(|p| m.starts_with(p)) { 1_000_000 } else { 200_000 }
}

pub fn models_request(cfg: &ResolvedConfig) -> HttpRequest {
    HttpRequest::get(cfg.endpoint("/v1/models?limit=1000"), headers(cfg))
}

pub fn parse_models(v: &Value) -> Vec<String> {
    v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_owned)).collect()
}

/// Every model the models API lists, with its window (`max_input_tokens`, else the built-in
/// estimate). All current Claude models take tools and images; Claude 3.7 and later can think.
pub fn parse_model_infos(v: &Value) -> Vec<ModelInfo> {
    v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            let window = m["max_input_tokens"].as_u64().map(|n| n as usize).unwrap_or_else(|| context_window(id));
            let thinks = !id.starts_with("claude-3-") || id.starts_with("claude-3-7");
            Some(ModelInfo::new(id, Some(window), if thinks { &["tools", "vision", "thinking"] } else { &["tools", "vision"] }))
        })
        .collect()
}

/// The input window the models API reports for one model (`max_input_tokens`).
pub fn parse_context_window(model: &str, v: &Value) -> Option<usize> {
    v["data"].as_array()?.iter().find(|m| m["id"].as_str() == Some(model))?["max_input_tokens"].as_u64().map(|n| n as usize)
}

struct ToolBlock {
    id: String,
    name: String,
    json: String,
}

#[derive(Default)]
struct ThinkingBlock {
    text: String,
    signature: String,
}

#[derive(Default)]
pub struct Decoder {
    sse: SseParser,
    tools: BTreeMap<u64, ToolBlock>,
    thinking: BTreeMap<u64, ThinkingBlock>,
    stop: Option<StopReason>,
    done: bool,
}

impl Decoder {
    fn handle(&mut self, data: &str) -> Result<Vec<StreamEvent>, ProviderError> {
        let v: Value = serde_json::from_str(data).map_err(|e| ProviderError::protocol(format!("invalid Anthropic event: {e}")))?;
        let idx = v["index"].as_u64().unwrap_or(0);
        let mut out = Vec::new();
        match v["type"].as_str().unwrap_or_default() {
            "message_start" => out.push(StreamEvent::Usage { usage: usage(&v["message"]["usage"]) }),
            "content_block_start" => {
                let b = &v["content_block"];
                match b["type"].as_str() {
                    Some("text") => {
                        if let Some(t) = b["text"].as_str().filter(|t| !t.is_empty()) {
                            out.push(StreamEvent::TextDelta { text: t.to_owned() });
                        }
                    }
                    Some("tool_use") => {
                        let id = b["id"].as_str().unwrap_or_default().to_owned();
                        let name = b["name"].as_str().unwrap_or_default().to_owned();
                        self.tools.insert(idx, ToolBlock { id, name, json: String::new() });
                    }
                    Some("thinking") => {
                        self.thinking.insert(idx, ThinkingBlock::default());
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let d = &v["delta"];
                match d["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(t) = d["text"].as_str() {
                            out.push(StreamEvent::TextDelta { text: t.to_owned() });
                        }
                    }
                    Some("input_json_delta") => {
                        if let (Some(tb), Some(p)) = (self.tools.get_mut(&idx), d["partial_json"].as_str()) {
                            tb.json.push_str(p);
                        }
                    }
                    Some("thinking_delta") => {
                        if let (Some(th), Some(t)) = (self.thinking.get_mut(&idx), d["thinking"].as_str()) {
                            th.text.push_str(t);
                        }
                    }
                    Some("signature_delta") => {
                        if let (Some(th), Some(s)) = (self.thinking.get_mut(&idx), d["signature"].as_str()) {
                            th.signature.push_str(s);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                if let Some(tb) = self.tools.remove(&idx) {
                    out.push(finish_tool(tb)?);
                }
                if let Some(th) = self.thinking.remove(&idx) {
                    out.push(StreamEvent::Reasoning {
                        text: (!th.text.is_empty()).then_some(th.text),
                        signature: (!th.signature.is_empty()).then_some(th.signature),
                    });
                }
            }
            "message_delta" => {
                if let Some(r) = v["delta"]["stop_reason"].as_str() {
                    self.stop = Some(StopReason::from_provider(r));
                }
                if v["usage"]["output_tokens"].is_u64() {
                    out.push(StreamEvent::Usage { usage: usage(&v["usage"]) });
                }
            }
            "message_stop" => {
                self.done = true;
                out.push(StreamEvent::Done { stop_reason: self.stop.unwrap_or_default() });
            }
            "error" => {
                let e = &v["error"];
                let msg = e["message"].as_str().unwrap_or("provider stream error");
                let kind = match e["type"].as_str() {
                    Some("overloaded_error") => ErrorKind::Overloaded,
                    Some("rate_limit_error") => ErrorKind::RateLimited,
                    Some("api_error") => ErrorKind::Server,
                    Some("authentication_error") => ErrorKind::Auth,
                    Some("invalid_request_error") => ErrorKind::InvalidRequest,
                    _ => ErrorKind::Protocol,
                };
                return Err(ProviderError::new(kind, msg));
            }
            _ => {}
        }
        Ok(out)
    }
}

fn finish_tool(tb: ToolBlock) -> Result<StreamEvent, ProviderError> {
    let input = if tb.json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&tb.json)
            .map_err(|e| ProviderError::bad_tool_call(format!("invalid tool input JSON for '{}': {e}", tb.name)))?
    };
    Ok(StreamEvent::ToolCall { id: tb.id, name: tb.name, input })
}

impl StreamDecoder for Decoder {
    fn feed_line(&mut self, line: &str) -> Result<Vec<StreamEvent>, ProviderError> {
        match self.sse.feed_line(line) {
            Some(ev) if !self.done => self.handle(&ev.data),
            _ => Ok(Vec::new()),
        }
    }

    fn finish(&mut self) -> Result<Vec<StreamEvent>, ProviderError> {
        let out = match self.sse.flush() {
            Some(ev) if !self.done => self.handle(&ev.data)?,
            _ => Vec::new(),
        };
        if !self.done {
            return Err(ProviderError::new(ErrorKind::Network, "stream ended before message_stop"));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> ResolvedConfig {
        ProviderConfig {
            kind: ProviderKind::Anthropic,
            model: "claude-test".into(),
            base_url: None,
            api_key: Some("sk-test".into()),
            timeout_ms: None,
            context_window: None,
        }
        .resolve()
        .unwrap()
    }

    #[test]
    fn sends_attached_images_as_base64_blocks() {
        let img = ContentPart::Image { media_type: "image/png".into(), data: "iVBORw0KGgo=".into() };
        let req = ChatRequest {
            messages: vec![Message { role: Role::User, content: vec![ContentPart::Text { text: "what is this".into() }, img] }],
            ..Default::default()
        };
        let b = chat_request(&cfg(), &req).body.unwrap();
        assert_eq!(
            b["messages"][0]["content"][1],
            json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo=" }, "cache_control": { "type": "ephemeral" } })
        );
    }

    #[test]
    fn builds_messages_request_with_tools_and_tool_results() {
        let req = ChatRequest {
            system: Some("be brief".into()),
            messages: vec![
                Message { role: Role::User, content: vec![ContentPart::Text { text: "hi".into() }] },
                Message {
                    role: Role::Assistant,
                    content: vec![ContentPart::ToolUse { id: "t1".into(), name: "read_file".into(), input: json!({"path": "a"}) }],
                },
                Message {
                    role: Role::User,
                    content: vec![ContentPart::ToolResult {
                        tool_use_id: "t1".into(),
                        tool_name: None,
                        content: "x".into(),
                        is_error: false,
                    }],
                },
            ],
            tools: vec![ToolSpec { name: "read_file".into(), description: "read".into(), input_schema: json!({"type": "object"}) }],
            max_tokens: Some(100),
            temperature: None,
            context_window: None,
            effort: Some(Effort::Xhigh),
            session_id: None,
        };
        let r = chat_request(&cfg(), &req);
        assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
        assert!(r.headers.iter().any(|(k, v)| *k == "x-api-key" && v == "sk-test"));
        let b = r.body.unwrap();
        assert_eq!(b["system"][0]["text"], "be brief");
        assert_eq!(b["system"][0]["cache_control"]["type"], "ephemeral", "the system prompt is a cache breakpoint");
        assert_eq!(b["tools"].as_array().unwrap().last().unwrap()["cache_control"]["type"], "ephemeral");
        let last = b["messages"].as_array().unwrap().last().unwrap()["content"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["cache_control"]["type"], "ephemeral", "the newest message is a cache breakpoint");
        assert_eq!(b["max_tokens"], 100);
        assert_eq!(b["stream"], true);
        assert_eq!(b["tools"][0]["input_schema"]["type"], "object");
        assert_eq!(b["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(b["messages"][2]["content"][0]["tool_use_id"], "t1");
        assert!(b.get("temperature").is_none());
        assert!(b.get("output_config").is_none(), "an unknown model gets no effort");
        assert_eq!(effort("claude-opus-5-5", Effort::Xhigh), Some("xhigh"));
        assert_eq!(effort("anthropic.claude-sonnet-4-6", Effort::Xhigh), Some("high"), "4.6 has no xhigh");
        assert_eq!(effort("claude-opus-4-5", Effort::Max), Some("high"));
        assert_eq!(effort("claude-haiku-4-5", Effort::Low), None, "Haiku 4.5 rejects effort");
        let opus = ResolvedConfig { model: "claude-fable-5-1".into(), ..cfg() };
        assert_eq!(chat_request(&opus, &req).body.unwrap()["output_config"], json!({ "effort": "xhigh" }));
    }

    fn feed(d: &mut Decoder, raw: &str) -> Vec<StreamEvent> {
        raw.lines().flat_map(|l| d.feed_line(l).unwrap()).collect()
    }

    #[test]
    fn decodes_text_tool_use_usage_and_stop() {
        let raw = r#"event: message_start
data: {"type":"message_start","message":{"usage":{"input_tokens":12,"output_tokens":1}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo"}}

data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"tu_1","name":"search","input":{}}}

data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"q\":"}}

data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"x\"}"}}

data: {"type":"content_block_stop","index":1}

data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":30}}

data: {"type":"message_stop"}

"#;
        let mut d = Decoder::default();
        let mut out = ChatOutcome::default();
        for e in feed(&mut d, raw).iter().chain(d.finish().unwrap().iter()) {
            out.apply(e);
        }
        assert_eq!(out.text, "Hello");
        assert_eq!(out.tool_calls[0].name, "search");
        assert_eq!(out.tool_calls[0].input, json!({"q": "x"}));
        assert_eq!(out.stop_reason, StopReason::ToolUse);
        assert_eq!(out.usage, Usage { input_tokens: Some(12), output_tokens: Some(30), cached_tokens: None });
        let cached =
            usage(&json!({ "input_tokens": 5, "cache_read_input_tokens": 900, "cache_creation_input_tokens": 100, "output_tokens": 2 }));
        assert_eq!(
            cached,
            Usage { input_tokens: Some(1_005), output_tokens: Some(2), cached_tokens: Some(900) },
            "the prompt counts cached tokens too"
        );
    }

    #[test]
    fn maps_stream_error_event() {
        let mut d = Decoder::default();
        d.feed_line(r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#).unwrap();
        let e = d.feed_line("").unwrap_err();
        assert_eq!(e.kind, ErrorKind::Overloaded);
        assert!(e.retryable);
    }

    #[test]
    fn truncated_stream_is_an_error() {
        let mut d = Decoder::default();
        feed(&mut d, "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\n");
        assert_eq!(d.finish().unwrap_err().kind, ErrorKind::Network);
    }
}
