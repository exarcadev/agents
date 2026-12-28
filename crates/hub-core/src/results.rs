//! Results: the files a run delivered, taken from the "Results" part of the
//! step handoffs (falling back to an output/ folder), so the owner can open
//! them without digging through the project.

use anyhow::{bail, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::hub::Hub;
use crate::model::*;
use crate::vault::{Vault, VAULT_DIR};

/// Every project's results folder. Final deliverables go here; working
/// files go elsewhere.
pub const OUTPUT_DIR: &str = "output";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Deliverable {
    /// Path inside the project folder, e.g. "output/track.wav".
    pub path: String,
    pub bytes: u64,
    /// Last changed, local time ("18:11"), so a rewrite is visible.
    #[serde(default)]
    pub changed: String,
}

/// File paths mentioned in `text` that exist under `root` (not in the vault).
pub(crate) fn paths_in(text: &str, root: &Path) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for raw in text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';' | '`' | '"' | '[' | ']' | '|' | '*')) {
        let t = raw.trim_matches(|c: char| matches!(c, '.' | ':' | '\'')).trim_start_matches("./");
        if t.is_empty() || t.starts_with('/') || t.contains("..") || t.starts_with(VAULT_DIR) {
            continue;
        }
        let looks_like_file = t.rsplit('/').next().is_some_and(|name| name.contains('.') && !name.ends_with('.'));
        if !looks_like_file {
            continue;
        }
        let p = root.join(t);
        if p.is_file() && !out.iter().any(|o| o == t) {
            out.push(t.to_owned());
        }
    }
    out
}

/// The "### Results" part of a handoff, or all of it when it has none.
impl Hub {
    pub fn deliverables(&self, project_id: Id) -> Result<Vec<Deliverable>> {
        let mut all = self.output_files(&self.project(project_id)?);
        all.truncate(12);
        Ok(all)
    }

    /// Every file in output/'s top level, and the ones deeper in it that the
    /// agents' pages name.
    pub(crate) fn output_files(&self, p: &Project) -> Vec<Deliverable> {
        let root = PathBuf::from(&p.folder);
        let v = Vault::for_project(p);
        let mut paths: Vec<String> = vec![];
        // Files the agents' pages name, newest page first.
        for n in v.list().into_iter().filter(|n| n.kind == "agent") {
            if let Ok(text) = v.read(&n.path) {
                for f in paths_in(&text, &root) {
                    if !paths.contains(&f) {
                        paths.push(f);
                    }
                }
            }
        }
        // Results are what's in output/: the ones the agents' pages name first
        // (in their order), then the rest of output/'s top level.
        let prefix = format!("{OUTPUT_DIR}/");
        let mut picked: Vec<String> = paths.into_iter().filter(|f| f.starts_with(&prefix)).collect();
        if let Ok(rd) = std::fs::read_dir(root.join(OUTPUT_DIR)) {
            let mut files: Vec<String> = rd
                .flatten()
                .filter(|e| e.path().is_file() && !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| format!("{prefix}{}", e.file_name().to_string_lossy()))
                .filter(|f| !picked.contains(f))
                .collect();
            files.sort();
            picked.extend(files);
        }
        picked
            .into_iter()
            .map(|path| {
                let meta = std::fs::metadata(root.join(&path)).ok();
                let bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let changed = meta
                    .and_then(|m| m.modified().ok())
                    .map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%b %-d, %-I:%M %p").to_string())
                    .unwrap_or_default();
                Deliverable { path, bytes, changed }
            })
            .collect()
    }

    /// The absolute path of a deliverable, refusing anything outside the
    /// project folder.
    pub fn deliverable_path(&self, project_id: Id, path: &str) -> Result<PathBuf> {
        let p = self.project(project_id)?;
        let root = std::fs::canonicalize(&p.folder)?;
        let full = std::fs::canonicalize(root.join(path))?;
        if !full.starts_with(&root) || full.starts_with(root.join(VAULT_DIR)) {
            bail!("that file isn't one of this project's results");
        }
        Ok(full)
    }
}

/// Kinds of file that open in an app that shows them.
const SHOWN: &[&str] = &[
    "md", "markdown", "txt", "text", "log", "csv", "tsv", "json", "xml", "yaml", "yml", "html", "htm", "css", "pdf", "rtf", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
    "odt", "ods", "odp", "pages", "numbers", "key", "epub", "png", "jpg", "jpeg", "gif", "webp", "heic", "tif", "tiff", "bmp", "svg", "avif", "ico", "psd", "wav", "mp3",
    "aif", "aiff", "flac", "m4a", "aac", "ogg", "opus", "caf", "mid", "midi", "mp4", "mov", "m4v", "webm", "mkv", "srt", "vtt", "ttf", "otf", "zip",
];

/// Whether opening `path` only shows it. Agents make these files, and opening
/// a script or an app would run it outside the wall: those are shown in
/// Finder instead. `path` must have its links resolved.
pub fn only_shows(path: &Path) -> bool {
    match path.extension() {
        Some(e) => SHOWN.contains(&e.to_string_lossy().to_lowercase().as_str()) && (path.is_file() || ["pages", "numbers", "key"].iter().any(|b| e.eq_ignore_ascii_case(b))),
        None => path.is_dir(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_never_runs_an_agents_program() {
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(d.join("Tool.app")).unwrap();
        std::fs::create_dir_all(d.join("reports")).unwrap();
        std::fs::create_dir_all(d.join("bundle.pdf")).unwrap();
        for f in ["a.md", "b.PDF", "run.command", "run.sh", "tool", "x.py", "y.terminal", "z.webloc"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        for (f, ok) in [("a.md", true), ("b.PDF", true), ("reports", true), ("Tool.app", false), ("bundle.pdf", false), ("run.command", false), ("run.sh", false), ("tool", false), ("x.py", false), ("y.terminal", false), ("z.webloc", false)] {
            assert_eq!(only_shows(&d.join(f)), ok, "{f}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[tokio::test]
    async fn rewriting_keeps_the_old_report() -> Result<()> {
        // write_report needs a model; this checks the keep-the-old-one move
        // and that Results only lists the current report.
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&d)?;
        let p = hub.create_project("Demo".into(), d.display().to_string())?;
        let out = PathBuf::from(&p.folder).join(OUTPUT_DIR);
        std::fs::create_dir_all(out.join(crate::report::REPORTS_DIR))?;
        std::fs::write(out.join(crate::report::REPORT_FILE), "new")?;
        std::fs::write(out.join(crate::report::REPORTS_DIR).join("Project report (2026-12-14 18.04).md"), "old")?;
        assert_eq!(hub.older_reports(p.id), 1);
        let listed: Vec<String> = hub.deliverables(p.id)?.into_iter().map(|f| f.path).collect();
        assert_eq!(listed, ["output/Project report.md"]);
        Ok(())
    }

    #[test]
    fn finds_output_files_named_in_results() {
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(d.join("output/site")).unwrap();
        std::fs::write(d.join("output/Post.md"), b"x").unwrap();
        std::fs::write(d.join("output/site/plants.list.json"), b"x").unwrap();
        std::fs::write(d.join("README.md"), b"x").unwrap();
        let h = "The watering app is ready: see README.md. Made output/Post.md (a1b2), output/site/plants.list.json (c3d4) + Photos/ and output/missing.md.";
        assert_eq!(paths_in(h, &d), ["README.md", "output/Post.md", "output/site/plants.list.json"]);
    }
}
