//! Workspace-scoped file tools: path resolution, .gitignore-aware listing,
//! and unified diff generation for the approval cards.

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

/// Lists files under `workspace`, honouring .gitignore, .ignore and hidden-file rules.
/// Paths are returned relative to the workspace, with `/` separators.
pub fn list_files(workspace: &Path, max_results: usize) -> Vec<String> {
    ignore::WalkBuilder::new(workspace)
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|entry| {
            entry
                .path()
                .strip_prefix(workspace)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .take(max_results)
        .collect()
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
mod tests {
    use super::*;

    fn temp_workspace(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cad-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        dir
    }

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
    fn diff_marks_added_line() {
        let diff = unified_diff("README.md", "# Project\n", "# Project\nHello\n");
        assert!(diff.contains("--- a/README.md"));
        assert!(diff.contains("+++ b/README.md"));
        assert!(diff.contains("+Hello"));
    }
}
