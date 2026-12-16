//! Search/replace edits.
//!
//! The model sends the exact text to find and its replacement; the app builds
//! the diff itself. Small models get unified-diff line numbers wrong, but they
//! copy text well. Matching is forgiving in a fixed order:
//! 1. exact text,
//! 2. line by line ignoring trailing whitespace,
//! 3. line by line ignoring indentation (the replacement is re-indented).
//!
//! A match must be unique; otherwise the model is asked for more context.

use std::path::{Path, PathBuf};

use super::ToolError;

/// A checked edit, ready to show as a diff and then apply.
#[derive(Debug, Clone)]
pub struct EditPlan {
    pub path: PathBuf,
    pub label: String,
    pub old_content: String,
    pub new_content: String,
    pub creates_file: bool,
}

impl EditPlan {
    pub fn apply(&self) -> Result<(), ToolError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ToolError::Io(e.to_string()))?;
        }
        std::fs::write(&self.path, &self.new_content).map_err(|e| ToolError::Io(e.to_string()))
    }
}

pub fn plan_edit(
    path: &Path,
    label: &str,
    search: &str,
    replace: &str,
) -> Result<EditPlan, ToolError> {
    let plan = |old: String, new: String, creates_file: bool| EditPlan {
        path: path.to_path_buf(),
        label: label.to_string(),
        old_content: old,
        new_content: new,
        creates_file,
    };

    if !path.exists() {
        if search.trim().is_empty() {
            return Ok(plan(String::new(), replace.to_string(), true));
        }
        return Err(ToolError::NotFound(format!(
            "{label} does not exist. To create it, call edit_file with an empty `search`."
        )));
    }

    let old = std::fs::read_to_string(path).map_err(|e| ToolError::Io(e.to_string()))?;
    if search.trim().is_empty() {
        if old.trim().is_empty() {
            return Ok(plan(old, replace.to_string(), false));
        }
        return Err(ToolError::InvalidInput(format!(
            "`search` is empty but {label} already has content. Copy the exact lines to change into `search`."
        )));
    }

    let new = replace_once(&old, search, replace).map_err(|e| e.with_label(label))?;
    if new == old {
        return Err(ToolError::InvalidInput(
            "`search` and `replace` are identical; nothing would change.".into(),
        ));
    }
    Ok(plan(old, new, false))
}

#[derive(Debug, PartialEq)]
enum MatchError {
    NotFound,
    Ambiguous(usize),
}

impl MatchError {
    fn with_label(self, label: &str) -> ToolError {
        match self {
            MatchError::NotFound => ToolError::InvalidInput(format!(
                "`search` text was not found in {label}. Read the file again and copy the lines exactly."
            )),
            MatchError::Ambiguous(n) => ToolError::InvalidInput(format!(
                "`search` text matches {n} places in {label}. Add a few surrounding lines so it matches once."
            )),
        }
    }
}

/// Replaces the single occurrence of `search` in `content`, preserving the
/// file's line endings.
fn replace_once(content: &str, search: &str, replace: &str) -> Result<String, MatchError> {
    let crlf = content.contains("\r\n");
    let content_lf = content.replace("\r\n", "\n");
    let search_lf = search.replace("\r\n", "\n");
    let replace_lf = replace.replace("\r\n", "\n");

    let result = match content_lf.matches(&search_lf).count() {
        1 => content_lf.replacen(&search_lf, &replace_lf, 1),
        0 => replace_by_lines(&content_lf, &search_lf, &replace_lf)?,
        n => return Err(MatchError::Ambiguous(n)),
    };
    Ok(if crlf {
        result.replace('\n', "\r\n")
    } else {
        result
    })
}

/// Line-based fallback: first ignoring trailing whitespace, then indentation.
fn replace_by_lines(content: &str, search: &str, replace: &str) -> Result<String, MatchError> {
    let lines: Vec<&str> = content.split('\n').collect();
    let needle: Vec<&str> = search.trim_end_matches('\n').split('\n').collect();
    if needle.is_empty() || needle.len() > lines.len() {
        return Err(MatchError::NotFound);
    }

    let find = |normalize: fn(&str) -> &str| -> Result<Option<usize>, MatchError> {
        let starts: Vec<usize> = (0..=lines.len() - needle.len())
            .filter(|&i| {
                needle
                    .iter()
                    .zip(&lines[i..])
                    .all(|(n, l)| normalize(n) == normalize(l))
            })
            .collect();
        match starts.len() {
            0 => Ok(None),
            1 => Ok(Some(starts[0])),
            n => Err(MatchError::Ambiguous(n)),
        }
    };

    let (start, reindent) = if let Some(i) = find(str::trim_end)? {
        (i, false)
    } else if let Some(i) = find(str::trim)? {
        (i, true)
    } else {
        return Err(MatchError::NotFound);
    };

    let mut replacement: Vec<String> = replace
        .trim_end_matches('\n')
        .split('\n')
        .map(str::to_string)
        .collect();
    if replace.is_empty() {
        replacement.clear();
    }
    if reindent {
        let file_indent = leading_ws(lines[start]);
        let search_indent = leading_ws(needle[0]);
        if let Some(extra) = file_indent.strip_prefix(search_indent) {
            for line in replacement.iter_mut().filter(|l| !l.trim().is_empty()) {
                line.insert_str(0, extra);
            }
        }
    }

    let mut out: Vec<String> = lines[..start].iter().map(|s| s.to_string()).collect();
    out.extend(replacement);
    out.extend(lines[start + needle.len()..].iter().map(|s| s.to_string()));
    Ok(out.join("\n"))
}

fn leading_ws(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_exact_match() {
        let out = replace_once("a\nb\nc\n", "b\n", "B\n").unwrap();
        assert_eq!(out, "a\nB\nc\n");
    }

    #[test]
    fn rejects_ambiguous_match() {
        let err = replace_once("x\nx\n", "x", "y").unwrap_err();
        assert_eq!(err, MatchError::Ambiguous(2));
    }

    #[test]
    fn ignores_trailing_whitespace() {
        let out = replace_once(
            "fn a() {   \n    1\n}\n",
            "fn a() {\n    1\n}",
            "fn a() {\n    2\n}",
        )
        .unwrap();
        assert_eq!(out, "fn a() {\n    2\n}\n");
    }

    #[test]
    fn reindents_when_model_drops_indentation() {
        let file = "impl X {\n    fn a() {\n        old();\n    }\n}\n";
        let out = replace_once(file, "fn a() {\n    old();\n}", "fn a() {\n    new();\n}").unwrap();
        assert_eq!(out, "impl X {\n    fn a() {\n        new();\n    }\n}\n");
    }

    #[test]
    fn preserves_crlf_line_endings() {
        let out = replace_once("a\r\nb\r\n", "b\n", "c\n").unwrap();
        assert_eq!(out, "a\r\nc\r\n");
    }

    #[test]
    fn reports_missing_text() {
        assert_eq!(
            replace_once("a\n", "zzz", "y").unwrap_err(),
            MatchError::NotFound
        );
    }

    #[test]
    fn creates_new_file_with_empty_search() {
        let ws = super::super::fs_tools::temp_workspace("edit-create");
        let path = ws.join("src/new.rs");
        let plan = plan_edit(&path, "src/new.rs", "", "fn main() {}\n").unwrap();
        assert!(plan.creates_file);
        plan.apply().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "fn main() {}\n");
    }

    #[test]
    fn refuses_empty_search_on_existing_file() {
        let ws = super::super::fs_tools::temp_workspace("edit-existing");
        let path = ws.join("src/a.rs");
        std::fs::write(&path, "content\n").unwrap();
        assert!(plan_edit(&path, "src/a.rs", "", "x").is_err());
    }
}
