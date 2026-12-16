//! Workspace checkpoints for one-click Undo.
//!
//! Uses a *shadow* git repository stored in the app-data directory, with the
//! workspace as its work tree. The user's own `.git` (if any) is never
//! touched, and workspaces that are not git repos work too. The workspace's
//! `.gitignore` files are honoured, plus a few heavy folders excluded by default.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::ToolError;

const DEFAULT_EXCLUDES: &str =
    "node_modules/\ntarget/\ndist/\nbuild/\n.venv/\nvenv/\n__pycache__/\n.next/\n";

pub struct Checkpoints {
    git_dir: PathBuf,
    work_tree: PathBuf,
}

/// What an undo changed, for display.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RestoreReport {
    pub restored: Vec<String>,
    pub deleted: Vec<String>,
}

impl Checkpoints {
    /// Opens (creating if needed) the shadow repo for `workspace`.
    pub fn open(data_dir: &Path, workspace: &Path) -> Result<Self, ToolError> {
        let work_tree = workspace
            .canonicalize()
            .map_err(|e| ToolError::Io(e.to_string()))?;
        let id = fnv1a(work_tree.to_string_lossy().as_bytes());
        let git_dir = data_dir.join("checkpoints").join(format!("{id:016x}"));
        let cp = Self { git_dir, work_tree };

        if !cp.git_dir.join("HEAD").exists() {
            std::fs::create_dir_all(&cp.git_dir).map_err(|e| ToolError::Io(e.to_string()))?;
            cp.git(&["init", "-q"])?;
            let info = cp.git_dir.join("info");
            std::fs::create_dir_all(&info).map_err(|e| ToolError::Io(e.to_string()))?;
            std::fs::write(info.join("exclude"), DEFAULT_EXCLUDES)
                .map_err(|e| ToolError::Io(e.to_string()))?;
        }
        Ok(cp)
    }

    /// Records the current state of the workspace. Returns the commit id.
    pub fn snapshot(&self, label: &str) -> Result<String, ToolError> {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-q", "--allow-empty", "--no-verify", "-m", label])?;
        Ok(self.git(&["rev-parse", "HEAD"])?.trim().to_string())
    }

    /// Puts every file changed since `commit` back the way it was, and deletes
    /// files created since then.
    pub fn restore(&self, commit: &str) -> Result<RestoreReport, ToolError> {
        self.git(&["add", "-A"])?;
        let changes = self.git(&[
            "diff",
            "--cached",
            "--name-status",
            "--no-renames",
            "-z",
            commit,
        ])?;

        let mut report = RestoreReport {
            restored: Vec::new(),
            deleted: Vec::new(),
        };
        let mut fields = changes.split('\0').filter(|f| !f.is_empty());
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            if status.starts_with('A') {
                let _ = std::fs::remove_file(self.work_tree.join(path));
                report.deleted.push(path.to_string());
            } else {
                self.git(&["checkout", commit, "--", path])?;
                report.restored.push(path.to_string());
            }
        }
        // Make the index match the restored tree for the next snapshot.
        self.git(&["add", "-A"])?;
        Ok(report)
    }

    fn git(&self, args: &[&str]) -> Result<String, ToolError> {
        let output = Command::new("git")
            .arg(format!("--git-dir={}", self.git_dir.display()))
            .arg(format!("--work-tree={}", self.work_tree.display()))
            .args([
                "-c",
                "core.autocrlf=false",
                "-c",
                "core.safecrlf=false",
                "-c",
                "core.quotepath=false",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Code Agent Desktop",
                "-c",
                "user.email=checkpoints@localhost",
            ])
            .args(args)
            .current_dir(&self.work_tree)
            .output()
            .map_err(|e| {
                ToolError::Io(format!(
                    "git is required for checkpoints and Undo, but could not run: {e}"
                ))
            })?;
        if !output.status.success() {
            return Err(ToolError::Io(format!(
                "git {} failed: {}",
                args.first().unwrap_or(&""),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// Stable 64-bit FNV-1a hash (std's hasher may change between Rust releases).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::fs_tools::temp_workspace;

    fn git_available() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    #[test]
    fn undo_restores_edits_and_removes_new_files() {
        if !git_available() {
            return;
        }
        let ws = temp_workspace("checkpoint");
        let data = temp_workspace("checkpoint-data");
        std::fs::write(ws.join("src/a.rs"), "original\n").unwrap();
        std::fs::write(ws.join("src/gone.rs"), "will be deleted\n").unwrap();

        let cp = Checkpoints::open(&data, &ws).unwrap();
        let commit = cp.snapshot("before edit").unwrap();

        std::fs::write(ws.join("src/a.rs"), "changed\n").unwrap();
        std::fs::write(ws.join("src/new.rs"), "new\n").unwrap();
        std::fs::remove_file(ws.join("src/gone.rs")).unwrap();

        let report = cp.restore(&commit).unwrap();
        assert_eq!(
            std::fs::read_to_string(ws.join("src/a.rs")).unwrap(),
            "original\n"
        );
        assert!(ws.join("src/gone.rs").exists());
        assert!(!ws.join("src/new.rs").exists());
        assert_eq!(report.deleted, ["src/new.rs"]);
        assert_eq!(report.restored.len(), 2);
    }

    #[test]
    fn hash_is_stable() {
        assert_eq!(fnv1a(b"abc"), 0xe71fa2190541574b);
    }
}
