//! Tool calls written as plain text.
//!
//! Many free models have no native tool support, so they are asked to write
//! tool calls in their reply instead. The main format is the one most open
//! models are trained on:
//!
//! ```text
//! <tool_call>
//! {"name": "read_file", "arguments": {"path": "src/main.rs"}}
//! </tool_call>
//! ```
//!
//! Small models drift from it, so this parser also accepts a fenced JSON
//! block or a reply that is nothing but the JSON object, but only when the
//! name is a known tool, so ordinary JSON in an answer is never run.

use regex::Regex;
use serde_json::Value;

use super::{FunctionCall, ToolCall};
use crate::agent::repair_json;

/// What a model's text reply contained.
#[derive(Debug, Default, PartialEq)]
pub struct TextToolParse {
    /// The reply with every tool call removed.
    pub text: String,
    pub calls: Vec<ToolCall>,
    /// One message per `<tool_call>` block that could not be read, to send
    /// back to the model so it can retry.
    pub errors: Vec<String>,
}

/// Extracts tool calls from `reply`. `known_tools` guards the fallback
/// formats; tagged calls are always returned so an unknown name can be
/// reported back to the model.
pub fn parse_text_tool_calls(reply: &str, known_tools: &[&str]) -> TextToolParse {
    let mut out = TextToolParse::default();

    // 1. <tool_call> … </tool_call>; a missing closing tag (cut-off reply)
    //    runs to the end of the text.
    let tagged = Regex::new(r"(?s)<tool_call>(.*?)(?:</tool_call>|\z)").expect("static regex");
    if tagged.is_match(reply) {
        for cap in tagged.captures_iter(reply) {
            let body = cap[1].trim();
            match repair_json(body) {
                Ok(v) => {
                    let found = calls_from_value(&v);
                    if found.is_empty() {
                        out.errors.push(format!(
                            "Could not read this tool call: {}. Use {{\"name\": ..., \"arguments\": {{...}}}}.",
                            shorten(body)
                        ));
                    }
                    for (name, args) in found {
                        push_call(&mut out.calls, name, args);
                    }
                }
                Err(e) => out.errors.push(format!(
                    "Could not read this tool call: {}. {e}",
                    shorten(body)
                )),
            }
        }
        out.text = tagged.replace_all(reply, "").trim().to_string();
        return out;
    }

    // 2. Fenced blocks holding a call to a known tool.
    let fenced = Regex::new(r"(?s)```[a-zA-Z_]*[ \t]*\r?\n(.*?)```").expect("static regex");
    let mut text = reply.to_string();
    for cap in fenced.captures_iter(reply) {
        let Ok(v) = repair_json(&cap[1]) else {
            continue;
        };
        let found = known_calls(&v, known_tools);
        if !found.is_empty() {
            text = text.replacen(&cap[0], "", 1);
            for (name, args) in found {
                push_call(&mut out.calls, name, args);
            }
        }
    }
    if !out.calls.is_empty() {
        out.text = text.trim().to_string();
        return out;
    }

    // 3. A reply that is only the JSON object.
    let trimmed = reply.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(v) = repair_json(trimmed)
    {
        let found = known_calls(&v, known_tools);
        if !found.is_empty() {
            for (name, args) in found {
                push_call(&mut out.calls, name, args);
            }
            return out;
        }
    }

    out.text = trimmed.to_string();
    out
}

/// Calls in `v` whose names are all known; otherwise none, so a block that
/// mixes real JSON with a call-like object is left alone.
fn known_calls(v: &Value, known_tools: &[&str]) -> Vec<(String, String)> {
    let found = calls_from_value(v);
    if found.iter().all(|(n, _)| known_tools.contains(&n.as_str())) {
        found
    } else {
        Vec::new()
    }
}

/// Reads one call object, or an array of them, in the shapes models use:
/// `{"name", "arguments"}` (or `parameters` / `args` / `input`),
/// `{"tool", ...}`, and `{"function": {"name", "arguments"}}`.
fn calls_from_value(v: &Value) -> Vec<(String, String)> {
    if let Some(items) = v.as_array() {
        return items.iter().flat_map(calls_from_value).collect();
    }
    let obj = match v.get("function") {
        Some(f) if f.is_object() => f,
        _ => v,
    };
    let Some(name) = obj
        .get("name")
        .or_else(|| obj.get("tool"))
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
    else {
        return Vec::new();
    };
    let args = ["arguments", "parameters", "args", "input"]
        .iter()
        .find_map(|k| obj.get(*k))
        .map(|a| match a {
            // Already-encoded arguments are kept as the model wrote them;
            // the agent's JSON repair handles them later.
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_else(|| "{}".to_string());
    vec![(name.trim().to_string(), args)]
}

fn push_call(calls: &mut Vec<ToolCall>, name: String, arguments: String) {
    calls.push(ToolCall {
        id: format!("text_call_{}", calls.len()),
        kind: "function".into(),
        function: FunctionCall { name, arguments },
    });
}

fn shorten(s: &str) -> String {
    const MAX: usize = 120;
    match s.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TOOLS: &[&str] = &[
        "read_file",
        "edit_file",
        "list_files",
        "search",
        "run_command",
    ];

    fn args(c: &ToolCall) -> Value {
        serde_json::from_str(&c.function.arguments).unwrap()
    }

    #[test]
    fn reads_tagged_call_and_keeps_surrounding_text() {
        let r = parse_text_tool_calls(
            "Let me look.\n<tool_call>\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"a.rs\"}}\n</tool_call>",
            TOOLS,
        );
        assert_eq!(r.text, "Let me look.");
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.calls[0].function.name, "read_file");
        assert_eq!(r.calls[0].id, "text_call_0");
        assert_eq!(args(&r.calls[0]), json!({"path": "a.rs"}));
        assert!(r.errors.is_empty());
    }

    #[test]
    fn reads_several_tagged_calls_and_unclosed_last_tag() {
        let r = parse_text_tool_calls(
            "<tool_call>{\"name\":\"list_files\",\"arguments\":{}}</tool_call>\n\
             <tool_call>{\"name\":\"search\",\"arguments\":{\"pattern\":\"fn main\",}}",
            TOOLS,
        );
        let names: Vec<_> = r.calls.iter().map(|c| c.function.name.as_str()).collect();
        assert_eq!(names, ["list_files", "search"]);
        assert_eq!(r.calls[1].id, "text_call_1");
        assert_eq!(args(&r.calls[1]), json!({"pattern": "fn main"}));
    }

    #[test]
    fn accepts_alternate_shapes() {
        let r = parse_text_tool_calls(
            "<tool_call>{\"tool\":\"read_file\",\"parameters\":{\"path\":\"x\"}}</tool_call>\
             <tool_call>{\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"y\\\"}\"}}</tool_call>\
             <tool_call>{\"name\":\"list_files\"}</tool_call>",
            TOOLS,
        );
        assert_eq!(r.calls.len(), 3);
        assert_eq!(args(&r.calls[0]), json!({"path": "x"}));
        assert_eq!(args(&r.calls[1]), json!({"path": "y"}));
        assert_eq!(r.calls[2].function.arguments, "{}");
    }

    #[test]
    fn reports_unreadable_tagged_call() {
        let r = parse_text_tool_calls("<tool_call>read the file please</tool_call>", TOOLS);
        assert!(r.calls.is_empty());
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].contains("read the file please"));
    }

    #[test]
    fn tagged_unknown_tool_is_still_returned() {
        let r = parse_text_tool_calls(
            "<tool_call>{\"name\":\"delete_everything\",\"arguments\":{}}</tool_call>",
            TOOLS,
        );
        assert_eq!(r.calls[0].function.name, "delete_everything");
    }

    #[test]
    fn reads_fenced_call_to_known_tool() {
        let r = parse_text_tool_calls(
            "I'll edit it.\n```json\n{\"name\": \"edit_file\", \"arguments\": {\"path\": \"a\", \"search\": \"x\", \"replace\": \"y\"}}\n```\nDone soon.",
            TOOLS,
        );
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.calls[0].function.name, "edit_file");
        assert_eq!(r.text, "I'll edit it.\n\nDone soon.");
    }

    #[test]
    fn ignores_ordinary_json_in_answers() {
        let reply =
            "Your config should be:\n```json\n{\"name\": \"my-app\", \"version\": \"1.0.0\"}\n```";
        let r = parse_text_tool_calls(reply, TOOLS);
        assert!(r.calls.is_empty());
        assert_eq!(r.text, reply);

        let bare = "{\"name\": \"my-app\", \"private\": true}";
        assert!(parse_text_tool_calls(bare, TOOLS).calls.is_empty());
    }

    #[test]
    fn reads_bare_json_reply() {
        let r = parse_text_tool_calls(
            " {\"name\": \"run_command\", \"arguments\": {\"command\": \"cargo test\"}} ",
            TOOLS,
        );
        assert_eq!(r.calls[0].function.name, "run_command");
        assert_eq!(r.text, "");
    }

    #[test]
    fn plain_answer_has_no_calls() {
        let r = parse_text_tool_calls("  The bug is on line 4.  ", TOOLS);
        assert_eq!(
            r,
            TextToolParse {
                text: "The bug is on line 4.".into(),
                ..Default::default()
            }
        );
    }
}
