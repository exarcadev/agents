//! Where projects live: an app-wide default folder for new projects (any
//! disk, including an external drive), projects whose drive is unplugged,
//! and moving a project to another place.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::hub::Hub;
use crate::model::*;

const HOME_KEY: &str = "projects_home";

fn documents() -> String {
    std::env::var("HOME").map(|h| format!("{h}/Documents")).unwrap_or_else(|_| "/tmp".into())
}

impl Hub {
    /// Where new projects go: your chosen folder if it's there right now
    /// (an external drive may be unplugged), else ~/Documents. The second
    /// value is your chosen folder, if any.
    pub fn projects_home(&self) -> (String, Option<String>) {
        let chosen = self.store().get_setting(HOME_KEY).ok().flatten().filter(|s| !s.trim().is_empty());
        let usable = chosen.clone().filter(|c| Path::new(c).is_dir() || Path::new(c).parent().is_some_and(Path::is_dir));
        (usable.unwrap_or_else(documents), chosen)
    }

    pub fn set_projects_home(&self, folder: &str) -> Result<()> {
        if !folder.is_empty() {
            std::fs::create_dir_all(folder).with_context(|| format!("couldn't use {folder}"))?;
        }
        self.store().set_setting(HOME_KEY, folder)?;
        Ok(())
    }

    /// The project's folder is reachable (its drive is connected).
    pub fn folder_available(&self, project_id: Id) -> bool {
        self.project(project_id).is_ok_and(|p| Path::new(&p.folder).is_dir())
    }

    pub(crate) fn require_folder(&self, project_id: Id) -> Result<()> {
        let p = self.project(project_id)?;
        if !Path::new(&p.folder).is_dir() {
            bail!("this project's folder isn't available ({}). If it's on an external drive, connect the drive.", p.folder);
        }
        Ok(())
    }

    /// Move a project's folder into `new_parent`. Same disk: a rename.
    /// Another disk: copied, checked, and the old folder goes to the Trash.
    pub async fn move_project(self: &Arc<Self>, project_id: Id, new_parent: String) -> Result<String> {
        let p = self.project(project_id)?;
        if p.settings.run_active {
            bail!("stop the run before moving the project");
        }
        self.require_folder(project_id)?;
        let src = PathBuf::from(&p.folder);
        let name = src.file_name().map(|n| n.to_owned()).context("odd project folder")?;
        let dst = Path::new(&new_parent).join(&name);
        if dst.exists() {
            bail!("{} already exists there", dst.display());
        }
        if dst.starts_with(&src) {
            bail!("can't move a project inside itself");
        }
        for a in self.list_agents(project_id)? {
            self.stop_agent(a.id).await;
        }
        std::fs::create_dir_all(&new_parent)?;
        if std::fs::rename(&src, &dst).is_err() {
            // Another disk: copy everything (keeping file details), then
            // check the copy before the original goes.
            let st = tokio::process::Command::new("ditto").arg(&src).arg(&dst).status().await?;
            if !st.success() {
                let _ = std::fs::remove_dir_all(&dst);
                bail!("copying to {} failed; nothing was moved", dst.display());
            }
            // Compare file by file (names, links and contents), not disk
            // usage: drives store the same files in different amounts of space.
            let (s2, d2) = (src.clone(), dst.clone());
            let same = tokio::task::spawn_blocking(move || same_tree(&s2, &d2)).await?;
            if let Err(e) = same {
                let _ = std::fs::remove_dir_all(&dst);
                bail!("the copy didn't match the original ({e}); nothing was moved");
            }
            let trash = std::env::var("HOME").map(|h| PathBuf::from(h).join(".Trash")).ok();
            match trash.filter(|t| t.is_dir() && src.starts_with(t.parent().unwrap_or(Path::new("/")))) {
                Some(t) => {
                    let mut to = t.join(format!("{} (moved)", name.to_string_lossy()));
                    let mut n = 2;
                    while to.exists() {
                        to = t.join(format!("{} (moved {n})", name.to_string_lossy()));
                        n += 1;
                    }
                    std::fs::rename(&src, &to)?;
                }
                None => {
                    let left = src.with_file_name(format!("{} (moved)", name.to_string_lossy()));
                    std::fs::rename(&src, &left)?;
                }
            }
        }
        let folder = dst.display().to_string();
        self.store().set_project_folder(project_id, &folder)?;
        self.refresh_vault(project_id);
        self.board(project_id, format!("Project moved to {folder}."));
        self.emit(crate::hub::HubEvent::Changed { project_id: Some(project_id) });
        Ok(folder)
    }
}

/// Every file, folder and link in `a` is in `b` with the same contents.
fn same_tree(a: &Path, b: &Path) -> Result<usize> {
    use std::io::Read;
    let mut n = 0;
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for e in std::fs::read_dir(a.join(&rel))? {
            let e = e?;
            let r = rel.join(e.file_name());
            let (pa, pb) = (a.join(&r), b.join(&r));
            let ma = std::fs::symlink_metadata(&pa)?;
            let mb = std::fs::symlink_metadata(&pb).with_context(|| format!("{} is missing", r.display()))?;
            if ma.file_type().is_symlink() {
                if !mb.file_type().is_symlink() || std::fs::read_link(&pa)? != std::fs::read_link(&pb)? {
                    bail!("link {} differs", r.display());
                }
            } else if ma.is_dir() {
                if !mb.is_dir() {
                    bail!("{} isn't a folder in the copy", r.display());
                }
                stack.push(r);
            } else {
                if ma.len() != mb.len() {
                    bail!("{} has a different size", r.display());
                }
                let (mut fa, mut fb) = (std::fs::File::open(&pa)?, std::fs::File::open(&pb)?);
                let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
                loop {
                    let k = fa.read(&mut ba)?;
                    if k == 0 {
                        break;
                    }
                    fb.read_exact(&mut bb[..k])?;
                    if ba[..k] != bb[..k] {
                        bail!("{} has different contents", r.display());
                    }
                }
                n += 1;
            }
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn projects_can_move_and_new_ones_go_home() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let base = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let home = base.join("Drive/Exarca Agents Projects");
        hub.set_projects_home(&home.display().to_string())?;
        assert_eq!(hub.projects_home().0, home.display().to_string());
        let p = hub.create_project("Song".into(), hub.projects_home().0)?;
        std::fs::write(Path::new(&p.folder).join("a.txt"), "x")?;
        let to = base.join("Elsewhere");
        let folder = hub.move_project(p.id, to.display().to_string()).await?;
        assert!(Path::new(&folder).join("a.txt").is_file());
        // The check used for moves to another disk.
        let c = base.join("Copy");
        std::fs::create_dir_all(&c)?;
        // The app copies with ditto (macOS); cp -R stands in elsewhere.
        let mut copy = std::process::Command::new(if cfg!(target_os = "macos") { "ditto" } else { "cp" });
        if !cfg!(target_os = "macos") {
            copy.arg("-R");
        }
        assert!(copy.arg(&folder).arg(c.join("Song")).status()?.success());
        assert!(same_tree(Path::new(&folder), &c.join("Song")).is_ok());
        std::fs::write(c.join("Song/a.txt"), "y")?;
        assert!(same_tree(Path::new(&folder), &c.join("Song")).is_err());
        assert!(!Path::new(&p.folder).exists());
        assert_eq!(hub.project(p.id)?.folder, folder);
        // An unplugged drive: the project can't run and new ones fall back.
        std::fs::remove_dir_all(&base)?;
        assert!(!hub.folder_available(p.id));
        assert!(hub.require_folder(p.id).is_err());
        assert!(hub.projects_home().0.ends_with("/Documents"));
        Ok(())
    }

    #[tokio::test]
    async fn deleting_a_project_keeps_or_trashes_its_folder() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let base = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let keep = hub.create_project("Keep".into(), base.display().to_string())?;
        hub.remove_project(keep.id, false).await?;
        assert!(hub.project(keep.id).is_err() && Path::new(&keep.folder).is_dir());
        // A protected folder inside the project stops the Trash.
        let guarded = hub.create_project("Guarded".into(), base.display().to_string())?;
        let mut s = guarded.settings.clone();
        s.rules.protected.push(format!("{}/output", guarded.folder));
        hub.update_project(guarded.id, guarded.name.clone(), s)?;
        assert!(hub.remove_project(guarded.id, true).await.is_err());
        assert!(hub.project(guarded.id).is_ok() && Path::new(&guarded.folder).is_dir());
        std::fs::remove_dir_all(&base)?;
        Ok(())
    }
}
