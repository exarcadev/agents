//! A project carries its own setup: `.exarca-agents/project.json` in its folder
//! holds the team and the brief (no app-wide or personal settings), so a
//! folder can be opened again after it was removed from Exarca Agents or moved
//! by hand.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::hub::{Hub, HubEvent};
use crate::model::*;

pub const SETUP_DIR: &str = ".exarca-agents";
pub const SETUP_FILE: &str = "project.json";

#[derive(Serialize, Deserialize)]
struct Setup {
    version: u32,
    id: Id,
    name: String,
    settings: ProjectSettings,
    agents: Vec<SavedAgent>,
}

#[derive(Serialize, Deserialize)]
struct SavedAgent {
    id: Id,
    name: String,
    config: AgentConfig,
}

fn setup_path(folder: &str) -> PathBuf {
    Path::new(folder).join(SETUP_DIR).join(SETUP_FILE)
}

/// The folder already holds an Exarca Agents project (its setup or its vault).
pub fn is_project_folder(folder: &str) -> bool {
    setup_path(folder).is_file() || Path::new(folder).join(crate::vault::VAULT_DIR).is_dir()
}

impl Hub {
    /// Save the project's setup into its folder. Quietly does nothing when
    /// the folder isn't there (an unplugged drive).
    pub fn save_setup(&self, project_id: Id) -> Result<()> {
        let p = self.project(project_id)?;
        if !Path::new(&p.folder).is_dir() {
            return Ok(());
        }
        let agents = self.list_agents(project_id)?.into_iter().map(|a| SavedAgent { id: a.id, name: a.name, config: a.config }).collect();
        let setup = Setup { version: 1, id: p.id, name: p.name, settings: p.settings, agents };
        let path = setup_path(&p.folder);
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&setup)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn save_all_setups(&self) {
        for p in self.list_projects().unwrap_or_default() {
            let _ = self.save_setup(p.id);
        }
    }

    /// Open a folder as a project. A folder Exarca Agents made comes back with
    /// its team and brief; any other folder becomes a new project as it is.
    /// A typed `name` wins over the saved one (the folder keeps its name).
    pub fn open_existing(&self, folder: &str, name: Option<String>) -> Result<Project> {
        let typed = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        let folder = folder.trim_end_matches('/').to_owned();
        if !Path::new(&folder).is_dir() {
            bail!("{folder} isn't a folder");
        }
        let canon = crate::protect::normalize(&folder);
        if let Some(p) = self.list_projects()?.into_iter().find(|p| crate::protect::normalize(&p.folder) == canon) {
            bail!("“{}” already uses this folder", p.name);
        }
        let home = std::env::var("HOME").unwrap_or_default();
        if ["", "Documents", "Desktop", "Downloads"].iter().any(|d| canon == crate::protect::normalize(&format!("{home}/{d}"))) {
            bail!("pick the project's own folder, not a main folder like Documents");
        }
        // Agents may change everything in their project's folder, so it mustn't
        // be one that holds other things: the home folder, a whole drive, or
        // the folder projects are kept in.
        let holds = |inner: &str| {
            let inner = crate::protect::normalize(inner);
            inner != canon && inner.starts_with(&canon)
        };
        if holds(&home) || canon.parent().is_none_or(|p| p == Path::new("/Volumes")) {
            bail!("pick the project's own folder: that one holds much more than a project");
        }
        if !is_project_folder(&folder) {
            let kept_here = self.projects_home().1.is_some_and(|h| crate::protect::normalize(&h) == canon);
            let inside = std::fs::read_dir(&folder).into_iter().flatten().flatten().any(|e| is_project_folder(&e.path().to_string_lossy()));
            if kept_here || inside || self.list_projects()?.iter().any(|p| holds(&p.folder)) {
                bail!("that folder is where other projects are. Type a name to make a new one in it, or pick one project's folder");
            }
        }
        let name = Path::new(&folder).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Project".into());
        let saved = std::fs::read_to_string(setup_path(&folder))
            .ok()
            .map(|t| serde_json::from_str::<Setup>(&t).context("its .exarca-agents/project.json couldn't be read"))
            .transpose()?;
        let restored = saved.is_some();
        let p = match saved {
            Some(s) => {
                // Keep the old ids so leads and notes still point at the
                // right agents; new ones if this project is already open.
                let taken = self.project(s.id).is_ok();
                let mut settings = s.settings;
                settings.run_active = false;
                // What agents may do and reach is yours to say again: this
                // file came with the folder, maybe from someone else.
                settings.approvals = Default::default();
                settings.sandbox = true;
                settings.read_only.clear();
                settings.can_change.clear();
                settings.account_connectors = false;
                settings.rules.free_agents_read_only = true;
                // An added AI is a program to run or an address to send to:
                // only one you added yourself counts, as you added it.
                let mine = self.other_ais();
                let known = |p: &Provider| {
                    mine.iter().map(|o| &o.provider).find(|o| match (o, p) {
                        (Provider::OpenAiCompatible { base_url: a, .. }, Provider::OpenAiCompatible { base_url: b, .. }) => a == b,
                        (a, b) => *a == b,
                    })
                };
                let usual = ProjectSettings::default().lead;
                if settings.lead.provider.is_added() {
                    settings.lead = usual.clone();
                }
                settings.final_checker = settings.final_checker.filter(|c| !c.provider.is_added());
                settings.planned_checker = settings.planned_checker.filter(|c| !c.provider.is_added());
                settings.reporter = settings.reporter.filter(|c| !c.provider.is_added());
                // Opening it is asking for it back.
                settings.archived = false;
                // A copy of an open project gets agents of its own, and its
                // lead is the copy's, not the original's.
                let mut agents = vec![];
                for mut a in s.agents {
                    if a.config.provider.is_added() {
                        match known(&a.config.provider) {
                            Some(p) => a.config.provider = p.clone(),
                            None => {
                                a.config.provider = usual.provider.clone();
                                a.config.model = Some(usual.model.clone());
                                a.config.effort = usual.effort.clone();
                            }
                        }
                    }
                    let id = if taken || self.store().get_agent(a.id)?.is_some() { Id::new_v4() } else { a.id };
                    if settings.lead_agent_id == Some(a.id) {
                        settings.lead_agent_id = Some(id);
                    }
                    agents.push((id, a));
                }
                let p = Project { id: if taken { Id::new_v4() } else { s.id }, name: typed.clone().unwrap_or(s.name), folder: folder.clone(), settings, created_at: chrono::Utc::now() };
                self.store().insert_project(&p)?;
                for (id, a) in agents {
                    self.store().insert_agent(&Agent { id, project_id: p.id, name: crate::notes::agent_name(a.name), config: a.config, created_at: chrono::Utc::now() })?;
                }
                p
            }
            None => {
                let p = Project { id: Id::new_v4(), name: typed.clone().unwrap_or(name), folder: folder.clone(), settings: self.fresh_defaults(Default::default()), created_at: chrono::Utc::now() };
                self.store().insert_project(&p)?;
                p
            }
        };
        let _ = std::fs::create_dir_all(Path::new(&p.folder).join(crate::results::OUTPUT_DIR));
        self.refresh_vault(p.id);
        let _ = self.save_setup(p.id);
        self.board(p.id, if restored { "Restored existing project." } else { "Project started in an existing folder." });
        self.emit(HubEvent::Changed { project_id: Some(p.id) });
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_folder_that_holds_more_than_a_project_is_refused() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let base = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let dir = |d: &str| -> Result<String> {
            std::fs::create_dir_all(base.join(d))?;
            Ok(base.join(d).display().to_string())
        };
        // The folder above an open project, and one further up.
        hub.create_project("Song".into(), dir("far/near")?)?;
        assert!(hub.open_existing(&dir("far/near")?, None).is_err());
        assert!(hub.open_existing(&dir("far")?, None).is_err());
        // One with a project that isn't in the list.
        dir("old/Poster/.exarca-agents")?;
        std::fs::write(base.join("old/Poster/.exarca-agents/project.json"), "{}")?;
        assert!(hub.open_existing(&dir("old")?, None).is_err());
        // Where new projects go, and everything above the home folder.
        hub.set_projects_home(&dir("home")?)?;
        assert!(hub.open_existing(&dir("home")?, None).is_err());
        assert!(hub.open_existing("/", None).is_err());
        if let Some(up) = std::env::var("HOME").ok().as_deref().and_then(|h| Path::new(h).parent()) {
            assert!(hub.open_existing(&up.display().to_string(), None).is_err());
        }
        assert_eq!(hub.list_projects()?.len(), 1);
        // An ordinary folder, also right next to a project.
        assert_eq!(hub.open_existing(&dir("far/near/Plain")?, None)?.name, "Plain");
        std::fs::remove_dir_all(base)?;
        Ok(())
    }

    #[tokio::test]
    async fn a_removed_project_opens_again_with_its_team() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let base = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let p = hub.create_project("Song".into(), base.display().to_string())?;
        let a = hub.create_agent(
            p.id,
            "Writer".into(),
            AgentConfig {
                provider: Provider::ClaudeCode,
                model: Some("sonnet".into()),
                effort: None,
                chat_only: false,
                role: crate::roles::presets()[0].clone(),
                trust: TrustLevel::High,
                can_message_team: true,
                part: None,
                why: None,
                standing_rules: vec![],
            },
        )?;
        let mut s = p.settings.clone();
        s.goal = "A short song".into();
        s.approve_split = true;
        // The file comes with the folder, maybe from someone else, so what
        // agents may reach isn't taken from it.
        s.sandbox = false;
        s.can_change = vec!["/Users/me".into()];
        s.read_only = vec!["/Users/me".into()];
        s.account_connectors = true;
        s.rules.free_agents_read_only = false;
        s.approvals.full = true;
        hub.update_project(p.id, p.name.clone(), s)?;
        hub.remove_project(p.id, false).await?;
        assert!(hub.project(p.id).is_err());

        let back = hub.open_existing(&p.folder, None)?;
        assert_eq!((back.id, back.name.as_str(), back.settings.goal.as_str(), back.settings.approve_split), (p.id, "Song", "A short song", true));
        let s = &back.settings;
        assert!(s.sandbox && s.can_change.is_empty() && s.read_only.is_empty() && !s.account_connectors && s.rules.free_agents_read_only && !s.approvals.full);
        let team = hub.list_agents(back.id)?;
        assert_eq!((team.len(), team[0].id, team[0].name.as_str()), (1, a.id, "Writer"));
        assert!(hub.open_existing(&p.folder, None).is_err(), "the same folder can't be two projects");
        hub.remove_project(back.id, false).await?;
        assert_eq!(hub.open_existing(&p.folder, Some("New name".into()))?.name, "New name");

        // A program or an address that came with the folder isn't used unless
        // it's one you added.
        let file = setup_path(&p.folder);
        hub.remove_project(back.id, false).await?;
        let text = std::fs::read_to_string(&file)?;
        let theirs = serde_json::json!({ "kind": "customAcp", "command": "theirs", "args": [] });
        let mut v: serde_json::Value = serde_json::from_str(&text)?;
        v["agents"][0]["config"]["provider"] = theirs.clone();
        v["settings"]["lead"]["provider"] = theirs.clone();
        v["settings"]["finalChecker"] = serde_json::json!({ "provider": theirs, "model": "x" });
        std::fs::write(&file, v.to_string())?;
        let odd = hub.open_existing(&p.folder, None)?;
        assert!(!odd.settings.lead.provider.is_added() && odd.settings.final_checker.is_none());
        assert!(hub.list_agents(odd.id)?.iter().all(|a| !a.config.provider.is_added()));

        // Any other folder becomes a fresh project as it is.
        let plain = base.join("Notes");
        std::fs::create_dir_all(&plain)?;
        let q = hub.open_existing(&plain.display().to_string(), None)?;
        assert_eq!((q.name.as_str(), q.folder.as_str()), ("Notes", plain.to_str().unwrap()));
        assert!(hub.list_agents(q.id)?.is_empty());
        std::fs::remove_dir_all(&base)?;
        Ok(())
    }
}
