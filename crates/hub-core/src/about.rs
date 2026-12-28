//! "About me": one short note about the owner that every agent in every
//! project reads first. It lives in the app's local data folder, the owner
//! edits it, and agents can only suggest additions (the owner approves).

use crate::hub::Hub;
use anyhow::Result;

/// What a new note starts with: empty headings for the owner to fill in.
pub const STARTER: &str = "# About me\n\n\
Every agent reads this first, in every project. When suggesting a new line for this note, keep it to one short line, and only for something I've corrected more than once.\n\n\
## How to explain things\n\n\
- \n\n\
## Taste\n\n\
- \n\n\
## When to ask me\n\n\
- \n";

const MAX: usize = 3000;

impl Hub {
    pub fn about_me_path(&self) -> Option<std::path::PathBuf> {
        self.about_path.lock().unwrap().clone()
    }

    pub fn about_me(&self) -> String {
        self.about_me_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default()
    }

    pub fn set_about_me(&self, text: String) -> Result<()> {
        let p = self.about_me_path().ok_or_else(|| anyhow::anyhow!("no About me note"))?;
        std::fs::write(p, text)?;
        Ok(())
    }

    /// Append one line under "## Added by agents (you approved)".
    pub(crate) fn add_to_about_me(&self, line: &str) -> Result<()> {
        let mut t = self.about_me();
        const H: &str = "## Added by agents (you approved)";
        if !t.contains(H) {
            t = format!("{}\n\n{H}\n", t.trim_end());
        }
        t = format!("{}\n- {}\n", t.trim_end(), line.trim().trim_start_matches("- "));
        self.set_about_me(t)
    }

    pub(crate) fn about_me_for_prompt(&self) -> Option<String> {
        let t = self.about_me();
        let t = t.trim();
        if t.is_empty() {
            return None;
        }
        let t: String = t.chars().take(MAX).collect();
        Some(format!(
            "\n[About the owner: read this first and follow it. If the owner corrects you on the same thing more than once, \
             suggest adding it here with suggest_about_me; they approve it first]\n{t}\n"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn about_me_is_local_read_first_and_grows_only_with_approval() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir)?;
        let hub = Hub::start(&dir.join("hub.db"), None).await?;
        assert_eq!(hub.about_me_path().unwrap(), dir.join("About me.md"));
        assert!(hub.about_me().contains("## When to ask me"));
        assert!(hub.about_me_for_prompt().unwrap().contains("[About the owner"));
        hub.add_to_about_me("Use metric units.")?;
        assert!(hub.about_me().contains("## Added by agents (you approved)\n- Use metric units."));
        Ok(())
    }
}
