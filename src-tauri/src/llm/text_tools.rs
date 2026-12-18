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

use std::collections::HashMap;

use regex::Regex;
use serde_json::Value;

use super::json_repair::repair_json;
use super::{FunctionCall, Message, ToolCall};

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

/// Names of the tools in an OpenAI-style `tools` array.
pub fn tool_names(tools: &Value) -> Vec<&str> {
    tools
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect()
}

/// Explains the tools and the `<tool_call>` format to a model that has no
/// native tool support. Built from the same definitions the native API gets.
pub fn instructions(tools: &Value) -> String {
    let mut out = String::from(
        "# Tools\n\
         You can call tools. To call one, write a block exactly like this:\n\
         <tool_call>\n\
         {\"name\": \"read_file\", \"arguments\": {\"path\": \"src/main.rs\"}}\n\
         </tool_call>\n\
         Rules:\n\
         - The block holds one JSON object with \"name\" and \"arguments\". Use double quotes.\n\
         - You may write one short sentence before the block. Write nothing after it.\n\
         - You may write several blocks to call several tools.\n\
         - Results come back in <tool_result> blocks. Wait for them; never write them yourself.\n\
         - When the task is done, reply normally with no <tool_call> block.\n\
         \n\
         Available tools:\n",
    );
    for t in tools.as_array().into_iter().flatten() {
        let f = &t["function"];
        let Some(name) = f["name"].as_str() else {
            continue;
        };
        out.push_str(&format!(
            "\n## {name}\n{}\n",
            f["description"].as_str().unwrap_or_default()
        ));
        let required: Vec<&str> = f["parameters"]["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let props = f["parameters"]["properties"].as_object();
        if props.is_none_or(|p| p.is_empty()) {
            out.push_str("Arguments: none ({}).\n");
            continue;
        }
        out.push_str("Arguments:\n");
        for (arg, spec) in props.into_iter().flatten() {
            let kind = spec["type"].as_str().unwrap_or("string");
            let need = if required.contains(&arg.as_str()) {
                "required"
            } else {
                "optional"
            };
            out.push_str(&format!("- {arg} ({kind}, {need})"));
            if let Some(d) = spec["description"].as_str() {
                out.push_str(&format!(": {d}"));
            }
            out.push('\n');
        }
    }
    out
}

/// Rewrites a conversation for a model without native tools: the tool
/// instructions join the system prompt, earlier tool calls become
/// `<tool_call>` text, and tool results become `<tool_result>` user
/// messages. The conversation itself keeps the native form, so the router
/// can still switch to a tool-capable model mid-task.
pub fn to_text_messages(messages: &[Message], tools: &Value) -> Vec<Message> {
    let mut names: HashMap<&str, &str> = HashMap::new();
    let mut out: Vec<Message> = Vec::with_capacity(messages.len() + 1);
    let guide = instructions(tools);

    if messages.first().is_none_or(|m| m.role != "system") {
        out.push(Message::system(guide.clone()));
    }
    for m in messages {
        match m.role.as_str() {
            "system" if out.is_empty() => {
                let base = m.content.as_deref().unwrap_or_default();
                out.push(Message::system(format!("{base}\n\n{guide}")));
            }
            "assistant" if m.tool_calls.is_some() => {
                let mut text = m.content.clone().unwrap_or_default();
                for c in m.tool_calls.iter().flatten() {
                    names.insert(&c.id, &c.function.name);
                    let args: Value = repair_json(&c.function.arguments)
                        .unwrap_or_else(|_| Value::String(c.function.arguments.clone()));
                    let call = serde_json::json!({ "name": c.function.name, "arguments": args });
                    text.push_str(&format!("\n<tool_call>\n{call}\n</tool_call>"));
                }
                out.push(Message::assistant(text.trim_start()));
            }
            "tool" => {
                let id = m.tool_call_id.as_deref().unwrap_or_default();
                let name = names.get(id).copied().unwrap_or("tool");
                let block = format!(
                    "<tool_result name=\"{name}\">\n{}\n</tool_result>",
                    m.content.as_deref().unwrap_or_default()
                );
                // Results of one turn's calls go back as a single message.
                match out.last_mut() {
                    Some(last)
                        if last.role == "user"
                            && last
                                .content
                                .as_deref()
                                .is_some_and(|c| c.starts_with("<tool_result")) =>
                    {
                        let joined = format!("{}\n{block}", last.content.as_deref().unwrap_or(""));
                        last.content = Some(joined);
                    }
                    _ => out.push(Message::user(block)),
                }
            }
            _ => out.push(m.clone()),
        }
    }
    out
}

/// Hides `<tool_call>` blocks from the live chat while a text-mode reply
/// streams in. Everything from the first `<tool_call>` on is held back; a
/// tail that might be the start of the tag waits for the next token.
#[derive(Debug, Default)]
pub struct StreamFilter {
    pending: String,
    hiding: bool,
}

const OPEN_TAG: &str = "<tool_call>";

impl StreamFilter {
    /// Adds a token; returns the text that is safe to show now.
    pub fn push(&mut self, token: &str) -> String {
        if self.hiding {
            return String::new();
        }
        self.pending.push_str(token);
        if let Some(i) = self.pending.find(OPEN_TAG) {
            self.hiding = true;
            let shown = self.pending[..i].to_string();
            self.pending.clear();
            return shown;
        }
        // Keep back the longest tail that could still grow into the tag.
        let keep = (1..OPEN_TAG.len())
            .rev()
            .find(|&n| self.pending.ends_with(&OPEN_TAG[..n]))
            .unwrap_or(0);
        let split = self.pending.len() - keep;
        let shown = self.pending[..split].to_string();
        self.pending.drain(..split);
        shown
    }

    /// Text still held back when the stream ends without a tool call.
    pub fn finish(&mut self) -> String {
        if self.hiding {
            String::new()
        } else {
            std::mem::take(&mut self.pending)
        }
    }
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

    fn sample_tools() -> Value {
        json!([
            {"type": "function", "function": {
                "name": "read_file", "description": "Read a file.",
                "parameters": {"type": "object",
                    "properties": {"path": {"type": "string", "description": "File path."},
                                   "start_line": {"type": "integer"}},
                    "required": ["path"]}}},
            {"type": "function", "function": {
                "name": "list_files", "description": "List files.",
                "parameters": {"type": "object", "properties": {}, "required": []}}}
        ])
    }

    #[test]
    fn instructions_list_tools_and_arguments() {
        let text = instructions(&sample_tools());
        assert!(text.contains("<tool_call>"));
        assert!(text.contains("## read_file\nRead a file."));
        assert!(text.contains("- path (string, required): File path."));
        assert!(text.contains("- start_line (integer, optional)"));
        assert!(text.contains("## list_files\nList files.\nArguments: none ({})."));
        assert_eq!(tool_names(&sample_tools()), ["read_file", "list_files"]);
    }

    #[test]
    fn converts_native_history_to_text() {
        let call = |id: &str, name: &str, args: &str| ToolCall {
            id: id.into(),
            kind: "function".into(),
            function: FunctionCall {
                name: name.into(),
                arguments: args.into(),
            },
        };
        let history = vec![
            Message::system("You are a coding agent."),
            Message::user("Fix main."),
            Message {
                role: "assistant".into(),
                content: Some("Looking.".into()),
                tool_calls: Some(vec![
                    call("c1", "read_file", r#"{"path":"main.rs"}"#),
                    call("c2", "list_files", "{}"),
                ]),
                tool_call_id: None,
            },
            Message::tool_result("c1", "1: fn main() {}"),
            Message::tool_result("c2", "main.rs"),
        ];
        let out = to_text_messages(&history, &sample_tools());
        assert_eq!(out.len(), 4);
        let system = out[0].content.as_deref().unwrap();
        assert!(system.starts_with("You are a coding agent.\n\n# Tools"));
        assert_eq!(out[1], Message::user("Fix main."));
        assert_eq!(out[2].role, "assistant");
        assert!(out[2].tool_calls.is_none());
        let said = out[2].content.as_deref().unwrap();
        assert!(said.starts_with("Looking.\n<tool_call>\n"));
        // Round trip: the text form parses back to the same calls.
        let back = parse_text_tool_calls(said, TOOLS);
        assert_eq!(back.calls.len(), 2);
        assert_eq!(args(&back.calls[0]), json!({"path": "main.rs"}));
        assert_eq!(out[3].role, "user");
        assert_eq!(
            out[3].content.as_deref().unwrap(),
            "<tool_result name=\"read_file\">\n1: fn main() {}\n</tool_result>\n\
             <tool_result name=\"list_files\">\nmain.rs\n</tool_result>"
        );
        assert!(
            out.iter()
                .all(|m| m.role != "tool" && m.tool_call_id.is_none())
        );
    }

    #[test]
    fn adds_system_message_when_missing() {
        let out = to_text_messages(&[Message::user("hi")], &sample_tools());
        assert_eq!(out[0].role, "system");
        assert!(out[0].content.as_deref().unwrap().starts_with("# Tools"));
        assert_eq!(out[1], Message::user("hi"));
    }

    #[test]
    fn stream_filter_hides_tool_calls_split_across_tokens() {
        let mut f = StreamFilter::default();
        let mut shown = String::new();
        for t in [
            "Let me ",
            "check.\n<to",
            "ol_c",
            "all>\n{\"name\"",
            ": \"x\"}</tool_call>",
        ] {
            shown.push_str(&f.push(t));
        }
        shown.push_str(&f.finish());
        assert_eq!(shown, "Let me check.\n");
    }

    #[test]
    fn stream_filter_releases_lookalike_text() {
        let mut f = StreamFilter::default();
        let mut shown = String::new();
        for t in ["a < b and <to", "do> list, ends with <"] {
            shown.push_str(&f.push(t));
        }
        shown.push_str(&f.finish());
        assert_eq!(shown, "a < b and <todo> list, ends with <");
    }
}
