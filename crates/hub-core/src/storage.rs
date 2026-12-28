//! Disk use per project. Toolchains and download caches are shared (see
//! `sandbox`), so what grows per project is build output: Rust `target/`,
//! `node_modules/`, Swift `.build/`. Those can always be rebuilt, so "Clean
//! build files" deletes them.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiskUse {
    /// The whole project folder, in bytes.
    pub total: u64,
    /// Rebuildable build output, in bytes.
    pub build: u64,
    /// The build folders found, relative to the project.
    pub build_dirs: Vec<String>,
}

const BUILD_DIRS: &[&str] = &["target", "node_modules", ".build"];

/// Bytes under `p`, via `du` (fast, and counts what's really on disk).
fn size(p: &Path) -> u64 {
    std::process::Command::new("du")
        .arg("-sk")
        .arg(p)
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().next().and_then(|k| k.parse::<u64>().ok()))
        .map(|k| k * 1024)
        .unwrap_or(0)
}

fn is_build_dir(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    match name {
        // Cargo marks its target folders; don't touch a folder that only happens to be called "target".
        "target" => p.join("CACHEDIR.TAG").exists() || p.join("debug").is_dir() || p.join("release").is_dir(),
        n => BUILD_DIRS.contains(&n),
    }
}

/// Build folders under `root`, at most 4 levels down, skipping protected
/// paths and the team vault.
pub fn build_dirs(root: &Path, protected: &[String]) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let s = p.display().to_string();
            if crate::protect::is_protected(protected, &s).is_some() || p.ends_with(crate::vault::VAULT_DIR) || s.contains("/.git") {
                continue;
            }
            if is_build_dir(&p) {
                out.push(p);
            } else if depth < 4 {
                stack.push((p, depth + 1));
            }
        }
    }
    out
}

pub fn disk_use(root: &Path, protected: &[String]) -> DiskUse {
    let dirs = build_dirs(root, protected);
    DiskUse {
        total: size(root),
        build: dirs.iter().map(|d| size(d)).sum(),
        build_dirs: dirs.iter().map(|d| d.strip_prefix(root).unwrap_or(d).display().to_string()).collect(),
    }
}

/// Delete the build folders; returns bytes freed.
pub fn clean(root: &Path, protected: &[String]) -> u64 {
    let mut freed = 0;
    for d in build_dirs(root, protected) {
        let n = size(&d);
        if std::fs::remove_dir_all(&d).is_ok() {
            freed += n;
        }
    }
    freed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_cleans_only_build_output() {
        let root = std::env::temp_dir().join(format!("disk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("app/target/debug")).unwrap();
        std::fs::write(root.join("app/target/debug/big"), vec![0u8; 50_000]).unwrap();
        std::fs::create_dir_all(root.join("web/node_modules/x")).unwrap();
        std::fs::create_dir_all(root.join("notes/target")).unwrap(); // just a folder called target
        std::fs::write(root.join("app/main.rs"), "fn main(){}").unwrap();
        let u = disk_use(&root, &[]);
        assert_eq!(u.build_dirs.len(), 2);
        assert!(u.build >= 50_000);
        clean(&root, &[]);
        assert!(!root.join("app/target").exists() && !root.join("web/node_modules").exists());
        assert!(root.join("app/main.rs").exists() && root.join("notes/target").exists());
    }
}
