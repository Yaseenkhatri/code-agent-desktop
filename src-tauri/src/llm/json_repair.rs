//! Tolerant JSON parsing for tool arguments.
//!
//! Small models often write almost-JSON. Valid JSON is always parsed
//! strictly first; only when that fails is the text normalised, fixing:
//! code fences, text around the object, single-quoted strings, unquoted
//! keys, Python literals (`True`, `False`, `None`), raw line breaks and
//! stray double quotes inside strings, trailing commas, and replies cut off
//! before the closing quotes and brackets.

use serde_json::{Value, json};

/// Parses tool arguments, repairing common small-model mistakes.
pub fn repair_json(raw: &str) -> Result<Value, String> {
    let mut text = raw.trim();
    if let Some(inner) = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
    {
        text = inner.trim_end_matches("```").trim();
    }
    if text.is_empty() {
        return Ok(json!({}));
    }
    if let Some(v) = parse_strict(text) {
        return Ok(v);
    }
    // Skip any words before the object ("Here are the arguments: {...}").
    let start = text.find(['{', '[']).ok_or_else(error_message)?;
    parse_strict(&normalize(&text[start..])).ok_or_else(error_message)
}

fn error_message() -> String {
    "tool arguments are not valid JSON. Send a JSON object.".into()
}

fn parse_strict(text: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(text).ok()?;
    // Some models double-encode: "{\"path\": ...}"
    if let Some(s) = v.as_str()
        && let Ok(inner) = serde_json::from_str::<Value>(s)
    {
        return Some(inner);
    }
    Some(v)
}

/// Rewrites almost-JSON into JSON. Only called after strict parsing failed.
fn normalize(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut closers: Vec<char> = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' | '\'' => {
                i = read_string(&chars, i, &mut out);
                continue;
            }
            '{' => closers.push('}'),
            '[' => closers.push(']'),
            '}' | ']' => {
                trim_trailing_comma(&mut out);
                if closers.last() == Some(&c) {
                    closers.pop();
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                if next_non_space(&chars, i) == Some(':') {
                    out.push_str(&format!("\"{word}\""));
                } else {
                    out.push_str(match word.as_str() {
                        "True" | "TRUE" => "true",
                        "False" | "FALSE" => "false",
                        "None" | "NULL" | "Null" | "nil" => "null",
                        other => other,
                    });
                }
                continue;
            }
            _ => {}
        }
        out.push(c);
        i += 1;
    }

    // Cut off mid-object: drop a dangling comma, give a dangling key a
    // value, then close whatever is still open.
    let end = out.trim_end().len();
    out.truncate(end);
    if out.ends_with(':') {
        out.push_str("null");
    }
    while let Some(closer) = closers.pop() {
        trim_trailing_comma(&mut out);
        out.push(closer);
    }
    out
}

/// Copies one string starting at the quote at `start` as a JSON string and
/// returns the index after it. A quote only ends the string when what
/// follows could come after a JSON value, so quotes inside code survive.
fn read_string(chars: &[char], start: usize, out: &mut String) -> usize {
    let quote = chars[start];
    let mut i = start + 1;
    out.push('"');
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            match chars.get(i + 1) {
                // A lone backslash at the very end would escape our quote.
                None => {}
                // `\'` is not a JSON escape.
                Some('\'') => out.push('\''),
                Some(&next) => {
                    out.push('\\');
                    out.push(next);
                }
            }
            i += 2;
            continue;
        }
        if ch == quote && ends_value(chars, i + 1) {
            out.push('"');
            return i + 1;
        }
        match ch {
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
        i += 1;
    }
    // Cut off inside the string.
    out.push('"');
    i
}

/// Whether a string closing quote may sit just before `at`: the next
/// non-space character must be one that can follow a JSON value.
fn ends_value(chars: &[char], at: usize) -> bool {
    matches!(
        next_non_space(chars, at),
        None | Some(',' | '}' | ']' | ':')
    )
}

fn next_non_space(chars: &[char], from: usize) -> Option<char> {
    chars[from.min(chars.len())..]
        .iter()
        .copied()
        .find(|c| !c.is_whitespace())
}

fn trim_trailing_comma(out: &mut String) {
    let end = out.trim_end().len();
    if out[..end].ends_with(',') {
        out.truncate(end - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_existing_repairs() {
        assert_eq!(repair_json("").unwrap(), json!({}));
        assert_eq!(
            repair_json(r#"{"path": "a.rs",}"#).unwrap(),
            json!({"path": "a.rs"})
        );
        assert_eq!(
            repair_json("```json\n{\"path\": \"a.rs\"}\n```").unwrap(),
            json!({"path": "a.rs"})
        );
        assert_eq!(
            repair_json(r#""{\"path\": \"a.rs\"}""#).unwrap(),
            json!({"path": "a.rs"})
        );
        assert!(repair_json("not json").is_err());
    }

    #[test]
    fn fixes_single_quotes_unquoted_keys_and_python_literals() {
        assert_eq!(
            repair_json("{'path': 'a.rs', literal: True, start_line: None}").unwrap(),
            json!({"path": "a.rs", "literal": true, "start_line": null})
        );
        assert_eq!(
            repair_json(r#"{'command': 'echo \'hi\' and \"there\"'}"#).unwrap(),
            json!({"command": "echo 'hi' and \"there\""})
        );
        assert_eq!(
            repair_json("{'note': \"don't stop\"}").unwrap(),
            json!({"note": "don't stop"})
        );
    }

    #[test]
    fn fixes_raw_newlines_and_stray_quotes_in_code() {
        let raw = "{\"path\": \"a.rs\", \"replace\": \"fn main() {\n    println!(\"hi\");\n}\"}";
        assert_eq!(
            repair_json(raw).unwrap(),
            json!({"path": "a.rs", "replace": "fn main() {\n    println!(\"hi\");\n}"})
        );
    }

    #[test]
    fn closes_cut_off_json() {
        assert_eq!(
            repair_json(r#"{"path": "a.rs", "search": "let x"#).unwrap(),
            json!({"path": "a.rs", "search": "let x"})
        );
        assert_eq!(
            repair_json(r#"{"path": "a.rs", "start_line":"#).unwrap(),
            json!({"path": "a.rs", "start_line": null})
        );
        assert_eq!(
            repair_json(r#"{"paths": ["a", "b","#).unwrap(),
            json!({"paths": ["a", "b"]})
        );
    }

    #[test]
    fn skips_text_before_the_object() {
        assert_eq!(
            repair_json("Arguments: {\"path\": \"a.rs\"}").unwrap(),
            json!({"path": "a.rs"})
        );
    }

    #[test]
    fn leaves_valid_json_untouched() {
        // Strict parsing wins, so the stray-quote heuristic never runs here.
        let valid = r#"{"replace": "f(\"a\", \"b\")"}"#;
        assert_eq!(
            repair_json(valid).unwrap(),
            json!({"replace": "f(\"a\", \"b\")"})
        );
    }
}
