//! Google Gemini native `generateContent` / `streamGenerateContent` adapter.
//! Preserves opaque `thoughtSignature` tokens on active tool loops, uses `thinkingLevel` for
//! Gemini 3+/4 models, and strips foreign reasoning signatures on mid-conversation model switches.

use super::HttpRequest;
use super::stream::{SseParser, StreamDecoder};
use super::types::*;
use serde_json::{Value, json};
use std::collections::HashMap;

fn headers(cfg: &ResolvedConfig) -> Vec<(&'static str, String)> {
    cfg.api_key.iter().map(|k| ("x-goog-api-key", k.clone())).collect()
}

fn model_path(model: &str) -> String {
    let m = model.trim().trim_start_matches("models/");
    format!("models/{m}")
}

fn thinking_level(e: Effort) -> &'static str {
    match e {
        Effort::Low => "LOW",
        Effort::Medium => "MEDIUM",
        Effort::High => "HIGH",
        Effort::Xhigh | Effort::Max => "HIGH",
    }
}

/// Converts internal messages to Gemini `contents`, replaying `thoughtSignature` only when the
/// reasoning block originated from Gemini with the same model.
fn contents(cfg: &ResolvedConfig, req: &ChatRequest) -> Vec<Value> {
    // Map tool_use_id -> tool_name so functionResponse always carries the function name.
    let mut id_to_name: HashMap<&str, &str> = HashMap::new();
    for m in &req.messages {
        for p in &m.content {
            if let ContentPart::ToolUse { id, name, .. } = p {
                id_to_name.insert(id.as_str(), name.as_str());
            }
        }
    }
    let mut out = Vec::with_capacity(req.messages.len());
    for m in &req.messages {
        let role = match m.role {
            Role::User => "user",
            Role::Assistant => "model",
        };
        let mut parts: Vec<Value> = Vec::new();
        let mut pending_sig: Option<String> = None;
        for p in &m.content {
            match p {
                ContentPart::Reasoning { provider, model, text, signature } => {
                    if *provider == ProviderKind::Gemini && model == &cfg.model {
                        if let Some(t) = text.as_deref().filter(|s| !s.is_empty()) {
                            let mut part = json!({ "thought": true, "text": t });
                            if let Some(sig) = signature {
                                part["thoughtSignature"] = json!(sig);
                            }
                            parts.push(part);
                        } else if let Some(sig) = signature {
                            pending_sig = Some(sig.clone());
                        }
                    }
                }
                ContentPart::Text { text } if !text.is_empty() => {
                    let mut part = json!({ "text": text });
                    if let Some(sig) = pending_sig.take() {
                        part["thoughtSignature"] = json!(sig);
                    }
                    parts.push(part);
                }
                ContentPart::Text { .. } => {}
                ContentPart::ToolUse { name, input, .. } => {
                    let mut part = json!({ "functionCall": { "name": name, "args": input } });
                    if let Some(sig) = pending_sig.take() {
                        part["thoughtSignature"] = json!(sig);
                    }
                    parts.push(part);
                }
                ContentPart::ToolResult { tool_use_id, tool_name, content, is_error } => {
                    let name = tool_name
                        .as_deref()
                        .or_else(|| id_to_name.get(tool_use_id.as_str()).copied())
                        .unwrap_or("tool");
                    let resp = if *is_error {
                        json!({ "error": content })
                    } else {
                        serde_json::from_str::<Value>(content)
                            .ok()
                            .filter(Value::is_object)
                            .unwrap_or_else(|| json!({ "result": content }))
                    };
                    parts.push(json!({ "functionResponse": { "name": name, "response": resp } }));
                }
                ContentPart::Image { media_type, data } => {
                    parts.push(json!({ "inlineData": { "mimeType": media_type, "data": data } }));
                }
            }
        }
        if let Some(sig) = pending_sig.take() {
            parts.push(json!({ "text": "", "thoughtSignature": sig }));
        }
        if !parts.is_empty() {
            out.push(json!({ "role": role, "parts": parts }));
        }
    }
    out
}

pub fn chat_request(cfg: &ResolvedConfig, req: &ChatRequest) -> HttpRequest {
    let mut gen_cfg = json!({ "maxOutputTokens": req.max_tokens() });
    let is_gemini_4 = cfg.model.contains("gemini-4") || cfg.model.contains("gemini-3");
    if let Some(t) = req.temperature.filter(|_| !is_gemini_4) {
        gen_cfg["temperature"] = json!(t);
    }
    if let Some(e) = req.effort {
        gen_cfg["thinkingConfig"] = json!({ "thinkingLevel": thinking_level(e) });
    }
    let mut body = json!({ "contents": contents(cfg, req), "generationConfig": gen_cfg });
    if let Some(s) = req.system.as_deref().filter(|s| !s.is_empty()) {
        body["systemInstruction"] = json!({ "parts": [{ "text": s }] });
    }
    if !req.tools.is_empty() {
        let decls: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({ "name": t.name, "description": t.description, "parameters": t.input_schema }))
            .collect();
        body["tools"] = json!([{ "functionDeclarations": decls }]);
    }
    HttpRequest::post(cfg.endpoint(&format!("{}:streamGenerateContent?alt=sse", model_path(&cfg.model))), headers(cfg), body)
}

pub fn models_request(cfg: &ResolvedConfig) -> HttpRequest {
    HttpRequest::get(cfg.endpoint("models?pageSize=200"), headers(cfg))
}

pub fn parse_models(v: &Value) -> Vec<String> {
    parse_model_infos(v).into_iter().map(|m| m.id).collect()
}

pub fn parse_model_infos(v: &Value) -> Vec<ModelInfo> {
    let mut out = Vec::new();
    for m in v["models"].as_array().into_iter().flatten() {
        let Some(raw) = m["name"].as_str() else { continue };
        let id = raw.strip_prefix("models/").unwrap_or(raw);
        let methods = m["supportedGenerationMethods"].as_array();
        if methods.is_some_and(|ms| !ms.iter().any(|x| x.as_str() == Some("generateContent"))) {
            continue;
        }
        let window = m["inputTokenLimit"].as_u64().map(|n| n as usize).or_else(|| context_window(id));
        let thinks = id.contains("2.5") || id.contains("3.") || id.contains("gemini-4") || id.contains("thinking");
        let caps: &[&str] = if thinks { &["tools", "vision", "thinking"] } else { &["tools", "vision"] };
        out.push(ModelInfo::new(id, window, caps));
    }
    out
}

pub fn parse_context_window(model: &str, v: &Value) -> Option<usize> {
    let want = model.trim_start_matches("models/");
    parse_model_infos(v).into_iter().find(|m| m.id == want).and_then(|m| m.context_window)
}

pub fn context_window(model: &str) -> Option<usize> {
    let m = model.trim_start_matches("models/");
    if m.starts_with("gemini-4") || m.starts_with("gemini-3") || m.starts_with("gemini-2.5") || m.starts_with("gemini-2.0") {
        Some(1_048_576)
    } else if m.starts_with("gemini-1.5") {
        Some(1_000_000)
    } else {
        None
    }
}

pub fn output_tokens(model: &str) -> u32 {
    let m = model.trim_start_matches("models/");
    if m.starts_with("gemini-4") || m.starts_with("gemini-3") || m.starts_with("gemini-2.5") {
        65_536
    } else {
        8_192
    }
}

#[derive(Default)]
pub struct Decoder {
    sse: SseParser,
    call_seq: u64,
    finish: Option<StopReason>,
}

impl StreamDecoder for Decoder {
    fn feed_line(&mut self, line: &str) -> Result<Vec<StreamEvent>, ProviderError> {
        let Some(ev) = self.sse.feed_line(line) else { return Ok(Vec::new()) };
        if ev.data.is_empty() || ev.data == "[DONE]" {
            return Ok(Vec::new());
        }
        let v: Value = serde_json::from_str(&ev.data)
            .map_err(|e| ProviderError::protocol(format!("invalid gemini SSE json: {e}")))?;
        if let Some(err) = v.get("error") {
            return Err(ProviderError::from_stream_error(err));
        }
        let mut out = Vec::new();
        if let Some(u) = v.get("usageMetadata") {
            let usage = Usage {
                input_tokens: u["promptTokenCount"].as_u64(),
                output_tokens: u["candidatesTokenCount"].as_u64(),
                cached_tokens: u["cachedContentTokenCount"].as_u64(),
            };
            if usage.input_tokens.is_some() || usage.output_tokens.is_some() || usage.cached_tokens.is_some() {
                out.push(StreamEvent::Usage { usage });
            }
        }
        if let Some(cand) = v["candidates"].as_array().and_then(|a| a.first()) {
            for p in cand["content"]["parts"].as_array().into_iter().flatten() {
                let sig = p["thoughtSignature"].as_str().map(str::to_owned);
                let is_thought = p["thought"].as_bool().unwrap_or(false);
                if is_thought {
                    out.push(StreamEvent::Reasoning { text: p["text"].as_str().map(str::to_owned), signature: sig });
                    continue;
                }
                if let Some(sig) = sig {
                    out.push(StreamEvent::Reasoning { text: None, signature: Some(sig) });
                }
                if let Some(t) = p["text"].as_str().filter(|s| !s.is_empty()) {
                    out.push(StreamEvent::TextDelta { text: t.to_owned() });
                }
                if let Some(fc) = p.get("functionCall") {
                    let name = fc["name"].as_str().unwrap_or_default().to_owned();
                    let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                    self.call_seq += 1;
                    let id = fc["id"].as_str().map(str::to_owned).unwrap_or_else(|| format!("gemini_call_{}", self.call_seq));
                    out.push(StreamEvent::ToolCall { id, name, input: args });
                }
            }
            if let Some(r) = cand["finishReason"].as_str() {
                self.finish = Some(StopReason::from_provider(r));
            }
        }
        Ok(out)
    }

    fn finish(&mut self) -> Result<Vec<StreamEvent>, ProviderError> {
        Ok(vec![StreamEvent::Done { stop_reason: self.finish.unwrap_or(StopReason::EndTurn) }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(model: &str) -> ResolvedConfig {
        ProviderConfig {
            kind: ProviderKind::Gemini,
            model: model.into(),
            base_url: None,
            api_key: Some("k".into()),
            timeout_ms: None,
            context_window: None,
        }
        .resolve()
        .unwrap()
    }

    #[test]
    fn replays_own_thought_signature_and_strips_foreign_ones() {
        let c = cfg("gemini-4-neon");
        let req = ChatRequest {
            system: Some("sys".into()),
            messages: vec![
                Message { role: Role::User, content: vec![ContentPart::Text { text: "hi".into() }] },
                Message {
                    role: Role::Assistant,
                    content: vec![
                        ContentPart::Reasoning {
                            provider: ProviderKind::Anthropic,
                            model: "claude-opus-4-7".into(),
                            text: Some("foreign".into()),
                            signature: Some("anth-sig".into()),
                        },
                        ContentPart::Reasoning {
                            provider: ProviderKind::Gemini,
                            model: "gemini-4-neon".into(),
                            text: None,
                            signature: Some("gem-sig-1".into()),
                        },
                        ContentPart::ToolUse { id: "c1".into(), name: "read_file".into(), input: json!({ "path": "a.rs" }) },
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![ContentPart::ToolResult {
                        tool_use_id: "c1".into(),
                        tool_name: Some("read_file".into()),
                        content: "ok".into(),
                        is_error: false,
                    }],
                },
            ],
            effort: Some(Effort::High),
            ..Default::default()
        };
        let http = chat_request(&c, &req);
        let body = http.body.unwrap();
        assert_eq!(body["generationConfig"]["thinkingConfig"]["thinkingLevel"], "HIGH");
        let parts = body["contents"][1]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 1, "foreign reasoning stripped; own signature attached to functionCall");
        assert_eq!(parts[0]["thoughtSignature"], "gem-sig-1");
        assert_eq!(parts[0]["functionCall"]["name"], "read_file");
    }

    #[test]
    fn decodes_sse_thought_signature_tool_call_and_cached_usage() {
        let mut d = Decoder::default();
        let line = r#"data: {"candidates":[{"content":{"parts":[{"thoughtSignature":"sig42","functionCall":{"name":"read_file","args":{"path":"x.rs"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":1000,"candidatesTokenCount":40,"cachedContentTokenCount":800}}"#;
        let evs = d.feed_line(line).unwrap();
        let evs2 = d.feed_line("").unwrap();
        let all: Vec<_> = evs.into_iter().chain(evs2).chain(d.finish().unwrap()).collect();
        assert!(all.iter().any(|e| matches!(e, StreamEvent::Reasoning { signature: Some(s), .. } if s == "sig42")));
        assert!(all.iter().any(|e| matches!(e, StreamEvent::ToolCall { name, .. } if name == "read_file")));
        assert!(all.iter().any(|e| matches!(e, StreamEvent::Usage { usage } if usage.cached_tokens == Some(800))));
        assert!(all.iter().any(|e| matches!(e, StreamEvent::Done { stop_reason: StopReason::EndTurn })));
    }
}
