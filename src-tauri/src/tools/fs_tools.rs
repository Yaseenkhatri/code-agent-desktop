//! Workspace-scoped file tools: path resolution, .gitignore-aware listing,
//! reading, text search, and unified diff generation for the approval cards.

use std::path::{Component, Path, PathBuf};

use super::ToolError;

/// Resolves `relative` inside `workspace`, refusing anything that escapes it
/// (`..`, absolute paths elsewhere, or symlinks pointing outside).
///
/// The target does not need to exist, so this also works for new files.
pub fn resolve_in_workspace(workspace: &Path, relative: &str) -> Result<PathBuf, ToolError> {
    let root = workspace
        .canonicalize()
        .map_err(|e| ToolError::Io(format!("workspace {}: {e}", workspace.display())))?;

    // Normalise lexically first so `..` cannot climb out of the root.
    let mut resolved = PathBuf::new();
    for component in root.join(relative).components() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            other => resolved.push(other.as_os_str()),
        }
    }
    if !resolved.starts_with(&root) {
        return Err(ToolError::OutsideWorkspace(relative.to_string()));
    }

    // If it exists, also resolve symlinks and check again.
    if let Ok(real) = resolved.canonicalize() {
        if !real.starts_with(&root) {
            return Err(ToolError::OutsideWorkspace(relative.to_string()));
        }
        return Ok(real);
    }
    Ok(resolved)
}

/// Lists files under `dir` (inside `workspace`), honouring .gitignore, .ignore
/// and hidden-file rules. Paths are relative to the workspace, with `/` separators.
pub fn list_files(workspace: &Path, dir: &Path, max_results: usize) -> Vec<String> {
    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    ignore::WalkBuilder::new(dir)
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|entry| relative_label(&root, entry.path()))
        .take(max_results)
        .collect()
}

/// Workspace-relative label with `/` separators, used in tool output.
pub fn relative_label(root: &Path, path: &Path) -> Option<String> {
    let path = path.canonicalize().ok()?;
    path.strip_prefix(root)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
}

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_READ_LINES: usize = 400;

/// Reads a text file with line numbers. Shows at most 400 lines per call.
pub fn read_file(
    path: &Path,
    label: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
) -> Result<String, ToolError> {
    let meta = std::fs::metadata(path).map_err(|_| ToolError::NotFound(label.to_string()))?;
    if meta.is_dir() {
        return Err(ToolError::InvalidInput(format!(
            "{label} is a directory; use list_files"
        )));
    }
    if meta.len() > MAX_READ_BYTES {
        return Err(ToolError::InvalidInput(format!(
            "{label} is too large to read ({} KB); use search instead",
            meta.len() / 1024
        )));
    }
    let bytes = std::fs::read(path).map_err(|e| ToolError::Io(e.to_string()))?;
    if bytes.contains(&0) {
        return Err(ToolError::InvalidInput(format!("{label} is a binary file")));
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return Ok(format!("{label} is empty."));
    }
    let start = start_line.unwrap_or(1).clamp(1, total);
    let end = end_line
        .unwrap_or(start + MAX_READ_LINES - 1)
        .clamp(start, total)
        .min(start + MAX_READ_LINES - 1);

    let width = end.to_string().len();
    let mut out = String::new();
    for (i, line) in lines[start - 1..end].iter().enumerate() {
        out.push_str(&format!("{:>width$}| {line}\n", start + i));
    }
    if start > 1 || end < total {
        out.push_str(&format!(
            "[showing lines {start}-{end} of {total}; pass start_line/end_line for more]\n"
        ));
    }
    Ok(out)
}

const MAX_SEARCH_FILE_BYTES: u64 = 1024 * 1024;

/// Searches file contents under `dir`. Smart case: case-insensitive unless the
/// pattern has an uppercase letter. Returns `path:line: text` lines.
pub fn search(
    workspace: &Path,
    dir: &Path,
    pattern: &str,
    literal: bool,
    max_matches: usize,
) -> Result<String, ToolError> {
    if pattern.is_empty() {
        return Err(ToolError::InvalidInput("pattern must not be empty".into()));
    }
    let source = if literal {
        regex::escape(pattern)
    } else {
        pattern.to_string()
    };
    let regex = regex::RegexBuilder::new(&source)
        .case_insensitive(!pattern.chars().any(char::is_uppercase))
        .build()
        .map_err(|e| ToolError::InvalidInput(format!("invalid regex (try literal=true): {e}")))?;

    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let mut out = Vec::new();
    let mut truncated = false;
    'files: for entry in ignore::WalkBuilder::new(dir).build().filter_map(Result::ok) {
        if !entry.file_type().is_some_and(|t| t.is_file())
            || entry.metadata().map(|m| m.len()).unwrap_or(0) > MAX_SEARCH_FILE_BYTES
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let label = relative_label(&root, entry.path()).unwrap_or_default();
        for (n, line) in text.lines().enumerate() {
            if regex.is_match(line) {
                if out.len() >= max_matches {
                    truncated = true;
                    break 'files;
                }
                let snippet: String = line.trim().chars().take(200).collect();
                out.push(format!("{label}:{}: {snippet}", n + 1));
            }
        }
    }
    if out.is_empty() {
        return Ok("No matches.".into());
    }
    let mut result = out.join("\n");
    if truncated {
        result.push_str(&format!(
            "\n[stopped at {max_matches} matches; narrow the pattern or path]"
        ));
    }
    Ok(result)
}

/// Builds a unified diff (3 lines of context) for showing a proposed edit.
pub fn unified_diff(file_label: &str, old: &str, new: &str) -> String {
    similar::TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{file_label}"), &format!("b/{file_label}"))
        .to_string()
}

#[cfg(test)]
pub(crate) fn temp_workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cad-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_paths_inside_workspace() {
        let ws = temp_workspace("inside");
        let path = resolve_in_workspace(&ws, "src/new_file.rs").unwrap();
        assert!(path.starts_with(ws.canonicalize().unwrap()));
        assert!(path.ends_with("src/new_file.rs"));
    }

    #[test]
    fn rejects_parent_dir_escape() {
        let ws = temp_workspace("escape");
        let err = resolve_in_workspace(&ws, "../../etc/passwd").unwrap_err();
        assert!(matches!(err, ToolError::OutsideWorkspace(_)));
    }

    #[test]
    fn rejects_absolute_path_elsewhere() {
        let ws = temp_workspace("absolute");
        let outside = std::env::temp_dir().join("somewhere-else.txt");
        let err = resolve_in_workspace(&ws, outside.to_str().unwrap()).unwrap_err();
        assert!(matches!(err, ToolError::OutsideWorkspace(_)));
    }

    #[test]
    fn reads_with_line_numbers_and_ranges() {
        let ws = temp_workspace("read");
        let file = ws.join("src/lib.rs");
        std::fs::write(&file, "a\nb\nc\n").unwrap();
        let all = read_file(&file, "src/lib.rs", None, None).unwrap();
        assert_eq!(all, "1| a\n2| b\n3| c\n");
        let part = read_file(&file, "src/lib.rs", Some(2), Some(2)).unwrap();
        assert!(part.starts_with("2| b\n"));
        assert!(part.contains("of 3"));
    }

    #[test]
    fn searches_with_smart_case() {
        let ws = temp_workspace("search");
        std::fs::write(ws.join("src/main.rs"), "fn main() {}\nfn Helper() {}\n").unwrap();
        let hits = search(&ws, &ws, "helper", false, 10).unwrap();
        assert!(hits.contains("src/main.rs:2:"));
        let none = search(&ws, &ws, "HELPER", false, 10).unwrap();
        assert_eq!(none, "No matches.");
        let literal = search(&ws, &ws, "main()", true, 10).unwrap();
        assert!(literal.contains("src/main.rs:1:"));
    }

    #[test]
    fn lists_files_relative_to_workspace() {
        let ws = temp_workspace("list");
        std::fs::write(ws.join("src/a.rs"), "").unwrap();
        let files = list_files(&ws, &ws.join("src"), 10);
        assert_eq!(files, ["src/a.rs"]);
    }

    #[test]
    fn diff_marks_added_line() {
        let diff = unified_diff("README.md", "# Project\n", "# Project\nHello\n");
        assert!(diff.contains("--- a/README.md"));
        assert!(diff.contains("+++ b/README.md"));
        assert!(diff.contains("+Hello"));
    }
}
