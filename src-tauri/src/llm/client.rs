//! OpenAI-compatible streaming chat client (works for Groq, OpenRouter,
//! OpenAI and Ollama).

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};

use super::providers::{ModelCandidate, Provider};
use super::ratelimit::{self, Failure, RateInfo};
use super::{FunctionCall, Message, ToolCall, Usage, now_ms};

/// If no bytes arrive for this long mid-stream, treat the model as stuck.
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

/// Longest reply requested from a model.
pub const MAX_REPLY_TOKENS: u64 = 4096;

#[derive(Debug, Clone, Default)]
pub struct Completion {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Option<Usage>,
    pub rate: RateInfo,
    /// Tool calls a text-mode model wrote but that could not be read.
    pub tool_errors: Vec<String>,
}

#[derive(Debug)]
pub struct StreamError {
    pub failure: Failure,
    pub rate: RateInfo,
    /// True if some text was already streamed to the UI before failing.
    pub partial: bool,
}

pub fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent("code-agent-desktop")
        .build()
        .expect("HTTP client builds with static config")
}

/// Streams one chat completion, calling `on_token` for each text delta.
pub async fn stream_chat(
    http: &reqwest::Client,
    candidate: &ModelCandidate,
    base_url: &str,
    api_key: Option<&str>,
    messages: &[Message],
    tools: Option<&Value>,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<Completion, Box<StreamError>> {
    let mut body = json!({
        "model": candidate.model,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
        // Without a cap, providers assume the model's full output length,
        // which alone can exceed a free tier's output-tokens-per-minute limit.
        "max_tokens": MAX_REPLY_TOKENS,
    });
    // Groq reports usage in its own `x_groq` field; don't send a parameter it may reject.
    if candidate.provider == Provider::Groq {
        body.as_object_mut()
            .expect("body is an object")
            .remove("stream_options");
    }
    if let Some(t) = tools {
        body["tools"] = t.clone();
        body["tool_choice"] = json!("auto");
    }

    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let mut req = http.post(url).json(&body);
    if let Some(k) = api_key {
        req = req.bearer_auth(k);
    }
    if candidate.provider == Provider::OpenRouter {
        req = req.header("X-Title", "Code Agent Desktop");
    }

    let err = |failure: Failure, rate: RateInfo, partial: bool| {
        Box::new(StreamError {
            failure,
            rate,
            partial,
        })
    };
    let transient = |message: String| Failure::Transient {
        until: now_ms() + 30_000,
        message,
    };

    let resp = req
        .send()
        .await
        .map_err(|e| err(transient(e.to_string()), RateInfo::default(), false))?;
    let status = resp.status().as_u16();
    let rate = ratelimit::parse_headers(resp.headers(), now_ms());
    if !(200..300).contains(&status) {
        let text = resp.text().await.unwrap_or_default();
        return Err(err(
            ratelimit::classify(status, &rate, &text, now_ms()),
            rate,
            false,
        ));
    }

    let mut acc = Accumulator::default();
    let mut buf: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    loop {
        let next = tokio::time::timeout(IDLE_TIMEOUT, stream.next())
            .await
            .map_err(|_| {
                err(
                    transient("model stopped responding".into()),
                    rate.clone(),
                    acc.streamed,
                )
            })?;
        let Some(chunk) = next else { break };
        let chunk = chunk.map_err(|e| err(transient(e.to_string()), rate.clone(), acc.streamed))?;
        buf.extend_from_slice(&chunk);

        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            match acc.feed_line(line.trim(), on_token) {
                LineResult::Continue => {}
                LineResult::Done => return Ok(acc.finish(rate)),
                LineResult::Error(message) => {
                    let status = acc_error_status(&message);
                    let failure = ratelimit::classify(status, &rate, &message, now_ms());
                    return Err(err(failure, rate, acc.streamed));
                }
            }
        }
    }
    Ok(acc.finish(rate))
}

/// Mid-stream errors arrive as JSON; pull out the HTTP-like code if present.
fn acc_error_status(error_json: &str) -> u16 {
    serde_json::from_str::<Value>(error_json)
        .ok()
        .and_then(|v| v["error"]["code"].as_u64())
        .map(|c| c as u16)
        .unwrap_or(502)
}

enum LineResult {
    Continue,
    Done,
    Error(String),
}

#[derive(Default)]
struct Accumulator {
    content: String,
    calls: Vec<ToolCall>,
    usage: Option<Usage>,
    streamed: bool,
}

impl Accumulator {
    fn feed_line(&mut self, line: &str, on_token: &mut (dyn FnMut(&str) + Send)) -> LineResult {
        let Some(data) = line.strip_prefix("data:") else {
            return LineResult::Continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            return LineResult::Done;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return LineResult::Continue;
        };
        if v.get("error").is_some() {
            return LineResult::Error(data.to_string());
        }

        let usage = v
            .get("usage")
            .filter(|u| !u.is_null())
            .or_else(|| v.get("x_groq").and_then(|g| g.get("usage")));
        if let Some(u) = usage {
            self.usage = Some(Usage {
                prompt_tokens: u["prompt_tokens"].as_u64().unwrap_or(0),
                completion_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
            });
        }

        let delta = &v["choices"][0]["delta"];
        if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            self.content.push_str(text);
            self.streamed = true;
            on_token(text);
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            for (pos, call) in calls.iter().enumerate() {
                self.merge_tool_call(pos, call);
            }
        }
        LineResult::Continue
    }

    /// Tool calls stream in fragments keyed by `index`; append each piece.
    fn merge_tool_call(&mut self, pos: usize, call: &Value) {
        let index = call["index"].as_u64().map(|i| i as usize).unwrap_or(pos);
        while self.calls.len() <= index {
            self.calls.push(ToolCall {
                id: String::new(),
                kind: "function".into(),
                function: FunctionCall {
                    name: String::new(),
                    arguments: String::new(),
                },
            });
        }
        let slot = &mut self.calls[index];
        if let Some(id) = call["id"].as_str() {
            slot.id = id.to_string();
        }
        if let Some(name) = call["function"]["name"].as_str() {
            slot.function.name.push_str(name);
        }
        match &call["function"]["arguments"] {
            Value::String(s) => slot.function.arguments.push_str(s),
            Value::Null => {}
            other => slot.function.arguments.push_str(&other.to_string()),
        }
    }

    fn finish(mut self, rate: RateInfo) -> Completion {
        self.calls.retain(|c| !c.function.name.is_empty());
        for (i, c) in self.calls.iter_mut().enumerate() {
            if c.id.is_empty() {
                c.id = format!("call_{i}");
            }
        }
        Completion {
            content: self.content,
            tool_calls: self.calls,
            usage: self.usage,
            rate,
            tool_errors: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(lines: &[&str]) -> (Completion, String) {
        let mut acc = Accumulator::default();
        let mut seen = String::new();
        let mut on_token = |t: &str| seen.push_str(t);
        for l in lines {
            if let LineResult::Done = acc.feed_line(l, &mut on_token) {
                break;
            }
        }
        (acc.finish(RateInfo::default()), seen)
    }

    #[test]
    fn accumulates_text_and_usage() {
        let (c, seen) = feed(&[
            r#"data: {"choices":[{"delta":{"content":"Hel"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"lo"}}]}"#,
            r#"data: {"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":2}}"#,
            "data: [DONE]",
        ]);
        assert_eq!(c.content, "Hello");
        assert_eq!(seen, "Hello");
        assert_eq!(c.usage.unwrap().prompt_tokens, 10);
    }

    #[test]
    fn merges_streamed_tool_call_fragments() {
        let (c, _) = feed(&[
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"read_file","arguments":"{\"pa"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"a.rs\"}"}}]}}]}"#,
            "data: [DONE]",
        ]);
        assert_eq!(c.tool_calls.len(), 1);
        assert_eq!(c.tool_calls[0].function.name, "read_file");
        assert_eq!(c.tool_calls[0].function.arguments, r#"{"path":"a.rs"}"#);
    }

    #[test]
    fn reads_groq_usage_field() {
        let (c, _) = feed(&[
            r#"data: {"choices":[{"delta":{}}],"x_groq":{"usage":{"prompt_tokens":5,"completion_tokens":7}}}"#,
        ]);
        assert_eq!(c.usage.unwrap().completion_tokens, 7);
    }

    #[test]
    fn reports_mid_stream_errors() {
        let mut acc = Accumulator::default();
        let mut on_token = |_: &str| {};
        let r = acc.feed_line(
            r#"data: {"error":{"code":429,"message":"Rate limit exceeded"}}"#,
            &mut on_token,
        );
        assert!(matches!(r, LineResult::Error(_)));
    }
}
