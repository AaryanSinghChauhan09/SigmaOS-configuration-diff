#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-configuration-diff: real file and directory diffing.
//!
//! `diff_text` produces unified-diff hunks (LCS-based, no external
//! tools) for text files; `diff_paths`/`diff_dirs` compare files and
//! directory trees recursively, classifying entries as Same, Added,
//! Removed, or Changed. Binary files are detected (NUL byte) and
//! reported without content diff. All operations are pure std I/O —
//! fail fast on unreadable paths.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum DiffError {
    Io(std::io::Error),
    NotAFile(PathBuf),
    BinaryFile(PathBuf),
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::NotAFile(p) => write!(f, "{} is not a file", p.display()),
            Self::BinaryFile(p) => write!(f, "{} looks binary", p.display()),
        }
    }
}

impl std::error::Error for DiffError {}

impl From<std::io::Error> for DiffError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// One diff hunk line with its line numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Context {
        old: usize,
        new: usize,
        text: String,
    },
    Remove {
        old: usize,
        text: String,
    },
    Add {
        new: usize,
        text: String,
    },
}

/// Status of one path pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStatus {
    Same,
    Added,
    Removed,
    Changed,
}

/// Result for one compared path.
#[derive(Debug, Clone)]
pub struct EntryDiff {
    /// Path relative to the compared root(s).
    pub rel: PathBuf,
    pub status: EntryStatus,
}

fn is_binary(data: &[u8]) -> bool {
    data.contains(&0)
}

/// Unified-style diff of two text strings via LCS. Returns hunks with
/// 3 lines of context merged. Line numbers are 1-based.
pub fn diff_text(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();

    // LCS table (O(n*m) — fine for config files).
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    // Walk the LCS producing ops.
    #[derive(Clone, Copy, PartialEq)]
    enum Op {
        Eq,
        Del,
        Ins,
    }
    let mut ops: Vec<Op> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push(Op::Eq);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(Op::Del);
            i += 1;
        } else {
            ops.push(Op::Ins);
            j += 1;
        }
    }
    while i < n {
        ops.push(Op::Del);
        i += 1;
    }
    while j < m {
        ops.push(Op::Ins);
        j += 1;
    }

    // Map ops to line numbers.
    let mut out = Vec::new();
    let (mut oi, mut ni) = (1usize, 1usize);
    for op in ops {
        match op {
            Op::Eq => {
                out.push(DiffLine::Context {
                    old: oi,
                    new: ni,
                    text: a[oi - 1].to_string(),
                });
                oi += 1;
                ni += 1;
            }
            Op::Del => {
                out.push(DiffLine::Remove {
                    old: oi,
                    text: a[oi - 1].to_string(),
                });
                oi += 1;
            }
            Op::Ins => {
                out.push(DiffLine::Add {
                    new: ni,
                    text: b[ni - 1].to_string(),
                });
                ni += 1;
            }
        }
    }
    out
}

/// Render diff lines as unified-diff text.
pub fn render_unified(old_name: &str, new_name: &str, lines: &[DiffLine]) -> String {
    let mut out = format!("--- {old_name}\n+++ {new_name}\n");
    // Group into hunks with 3 context lines.
    const CTX: usize = 3;
    let mut i = 0;
    while i < lines.len() {
        // Skip leading context beyond CTX.
        let is_change = |l: &DiffLine| !matches!(l, DiffLine::Context { .. });
        if !is_change(&lines[i]) {
            i += 1;
            continue;
        }
        // Find hunk start: back up CTX context lines.
        let mut start = i;
        let mut ctx_back = 0;
        while start > 0 && ctx_back < CTX && !is_change(&lines[start - 1]) {
            start -= 1;
            ctx_back += 1;
        }
        // Find hunk end.
        let mut end = i;
        let mut trailing_ctx = 0;
        while end < lines.len() {
            if is_change(&lines[end]) {
                trailing_ctx = 0;
            } else {
                trailing_ctx += 1;
                if trailing_ctx > CTX {
                    break;
                }
            }
            end += 1;
        }
        let hunk_end = if end < lines.len() && !is_change(&lines[end]) {
            end - CTX
        } else {
            end
        };
        // Emit hunk.
        let old_start = lines[start..hunk_end]
            .iter()
            .find_map(|l| match l {
                DiffLine::Context { old, .. } | DiffLine::Remove { old, .. } => Some(*old),
                _ => None,
            })
            .unwrap_or(1);
        let new_start = lines[start..hunk_end]
            .iter()
            .find_map(|l| match l {
                DiffLine::Context { new, .. } | DiffLine::Add { new, .. } => Some(*new),
                _ => None,
            })
            .unwrap_or(1);
        let old_count = lines[start..hunk_end]
            .iter()
            .filter(|l| !matches!(l, DiffLine::Add { .. }))
            .count();
        let new_count = lines[start..hunk_end]
            .iter()
            .filter(|l| !matches!(l, DiffLine::Remove { .. }))
            .count();
        out.push_str(&format!(
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
        ));
        for l in &lines[start..hunk_end] {
            match l {
                DiffLine::Context { text, .. } => out.push_str(&format!(" {text}\n")),
                DiffLine::Remove { text, .. } => out.push_str(&format!("-{text}\n")),
                DiffLine::Add { text, .. } => out.push_str(&format!("+{text}\n")),
            }
        }
        i = hunk_end;
    }
    out
}

/// Compare two files. Text → unified diff; binary → Changed status.
pub fn diff_paths(old: &Path, new: &Path) -> Result<Vec<DiffLine>, DiffError> {
    let a = std::fs::read(old)?;
    let b = std::fs::read(new)?;
    if is_binary(&a) || is_binary(&b) {
        return Err(DiffError::BinaryFile(old.to_path_buf()));
    }
    let a_text = String::from_utf8_lossy(&a);
    let b_text = String::from_utf8_lossy(&b);
    Ok(diff_text(&a_text, &b_text))
}

/// Recursive directory comparison. Returns entries with status;
/// identical files are Same, differing text files Changed, missing on
/// either side Added/Removed.
pub fn diff_dirs(old_dir: &Path, new_dir: &Path) -> Result<Vec<EntryDiff>, DiffError> {
    let mut map: BTreeMap<PathBuf, (Option<PathBuf>, Option<PathBuf>)> = BTreeMap::new();
    collect(old_dir, old_dir, &mut |rel, p| {
        map.entry(rel).or_default().0 = Some(p.to_path_buf());
    })?;
    collect(new_dir, new_dir, &mut |rel, p| {
        map.entry(rel).or_default().1 = Some(p.to_path_buf());
    })?;

    let mut out = Vec::new();
    for (rel, (a, b)) in map {
        let status = match (&a, &b) {
            (Some(_), None) => EntryStatus::Removed,
            (None, Some(_)) => EntryStatus::Added,
            (Some(pa), Some(pb)) => {
                let ba = std::fs::read(pa)?;
                let bb = std::fs::read(pb)?;
                if ba == bb {
                    EntryStatus::Same
                } else {
                    EntryStatus::Changed
                }
            }
            (None, None) => continue,
        };
        out.push(EntryDiff { rel, status });
    }
    Ok(out)
}

fn collect(root: &Path, dir: &Path, f: &mut impl FnMut(PathBuf, &Path)) -> Result<(), DiffError> {
    for ent in std::fs::read_dir(dir)? {
        let ent = ent?;
        let p = ent.path();
        if ent.file_type()?.is_dir() {
            collect(root, &p, f)?;
        } else if ent.file_type()?.is_file() {
            let rel = p.strip_prefix(root).unwrap_or(&p).to_path_buf();
            f(rel, &p);
        }
    }
    Ok(())
}

/// Quick file-vs-file status without producing a diff.
pub fn status_paths(a: &Path, b: &Path) -> Result<EntryStatus, DiffError> {
    match (a.exists(), b.exists()) {
        (true, false) => Ok(EntryStatus::Removed),
        (false, true) => Ok(EntryStatus::Added),
        (true, true) => {
            let ba = std::fs::read(a)?;
            let bb = std::fs::read(b)?;
            Ok(if ba == bb {
                EntryStatus::Same
            } else {
                EntryStatus::Changed
            })
        }
        (false, false) => Err(DiffError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "neither path exists",
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diff_text_basic() {
        let d = diff_text("a\nb\nc\n", "a\nx\nc\n");
        assert!(d
            .iter()
            .any(|l| matches!(l, DiffLine::Remove { text, .. } if text == "b")));
        assert!(d
            .iter()
            .any(|l| matches!(l, DiffLine::Add { text, .. } if text == "x")));
    }

    #[test]
    fn test_diff_text_identical() {
        let d = diff_text("same\n", "same\n");
        assert!(d.iter().all(|l| matches!(l, DiffLine::Context { .. })));
    }

    #[test]
    fn test_render_unified_has_hunks() {
        let d = diff_text("1\n2\n3\n", "1\n9\n3\n");
        let out = render_unified("old", "new", &d);
        assert!(out.contains("--- old"));
        assert!(out.contains("+++ new"));
        assert!(out.contains("@@"));
        assert!(out.contains("-2"));
        assert!(out.contains("+9"));
    }

    #[test]
    fn test_diff_dirs() {
        let base = std::env::temp_dir().join(format!("sigmaos-diff-{}", std::process::id()));
        let a = base.join("a");
        let b = base.join("b");
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(b.join("sub")).unwrap();
        std::fs::write(a.join("same.txt"), "x").unwrap();
        std::fs::write(b.join("same.txt"), "x").unwrap();
        std::fs::write(a.join("chg.txt"), "old").unwrap();
        std::fs::write(b.join("chg.txt"), "new").unwrap();
        std::fs::write(a.join("gone.txt"), "bye").unwrap();
        std::fs::write(b.join("sub/new.txt"), "hi").unwrap();

        let diffs = diff_dirs(&a, &b).unwrap();
        let status = |rel: &str| {
            diffs
                .iter()
                .find(|d| d.rel == Path::new(rel))
                .map(|d| d.status)
        };
        assert_eq!(status("same.txt"), Some(EntryStatus::Same));
        assert_eq!(status("chg.txt"), Some(EntryStatus::Changed));
        assert_eq!(status("gone.txt"), Some(EntryStatus::Removed));
        assert_eq!(status("sub/new.txt"), Some(EntryStatus::Added));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_binary_detected() {
        let base = std::env::temp_dir().join(format!("sigmaos-diffbin-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let f1 = base.join("a.bin");
        let f2 = base.join("b.bin");
        std::fs::write(&f1, [0u8, 1, 2]).unwrap();
        std::fs::write(&f2, [0u8, 1, 3]).unwrap();
        assert!(matches!(
            diff_paths(&f1, &f2),
            Err(DiffError::BinaryFile(_))
        ));
        let _ = std::fs::remove_dir_all(&base);
    }
}
