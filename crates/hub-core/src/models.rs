//! Model families: defaults are kept as "the newest Opus", "the top ChatGPT
//! model" and so on, and resolved against what each agent CLI lists today,
//! so a new version (Opus 5.5 to 5.6) is picked up without an app update.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

use crate::acp::{AcpConnection, AcpEvent};
use crate::hub::Hub;
use crate::model::*;
use crate::providers;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
}

/// What each CLI lists, saved so the app knows it without asking each time.
pub type Catalog = HashMap<String, Vec<ModelChoice>>;

const CATALOG_KEY: &str = "model_catalog";
const AUTO_KEY: &str = "auto_upgrade_models";

/// The provider's key in the catalog.
pub fn kind_key(p: &Provider) -> Option<&'static str> {
    match p {
        Provider::ClaudeCode => Some("claudeCode"),
        Provider::Codex => Some("codex"),
        Provider::Antigravity => Some("antigravity"),
        Provider::Grok => Some("grok"),
        _ => None,
    }
}

/// A model id split into its family and version:
/// "gpt-6.3-astra" -> ("gpt-astra", [6, 3]); "claude-opus-5-5" ->
/// ("claude-opus", [5, 5]); "gemini-4-neon" -> ("gemini-neon", [4]).
pub fn family(id: &str) -> (String, Vec<u32>) {
    let id = id.trim().trim_end_matches("[1m]");
    let mut name: Vec<String> = vec![];
    let mut version: Vec<u32> = vec![];
    for part in id.split(['-', '_']).filter(|p| !p.is_empty()) {
        let nums: Vec<&str> = part.split('.').collect();
        if nums.iter().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            version.extend(nums.iter().filter_map(|n| n.parse::<u32>().ok()));
        } else {
            name.push(part.to_lowercase());
        }
    }
    (name.join("-"), version)
}

/// The newest id in `list` of the same family as `id`, if it is newer.
pub fn newer_in_family(id: &str, list: &[ModelChoice]) -> Option<String> {
    let (fam, ver) = family(id);
    if ver.is_empty() || fam.is_empty() {
        return None; // aliases like "opus" already follow the newest version
    }
    let long_context = id.ends_with("[1m]");
    // Previews, betas and experiments are only used when picked by hand
    // (their tag is part of the family name, so they're also never mixed).
    let trial = |s: &str| ["preview", "beta", "alpha", "experimental", "exp", "rc"].iter().any(|t| s.split(['-', '_']).any(|p| p.eq_ignore_ascii_case(t)));
    list.iter()
        .filter(|m| m.id.ends_with("[1m]") == long_context)
        .filter(|m| trial(id) || !trial(&m.id))
        .map(|m| (family(&m.id), m.id.clone()))
        .filter(|((f, v), _)| *f == fam && *v > ver)
        .max_by(|a, b| a.0 .1.cmp(&b.0 .1))
        .map(|(_, id)| id)
}

/// Ask a CLI for its model list (session/new lists them as config options).
pub async fn list_models(provider: &Provider) -> Result<Vec<ModelChoice>> {
    list_models_of(provider, providers::launch_spec(provider).ok_or_else(|| anyhow!("no model list for this provider"))?).await
}

pub(crate) async fn list_models_of(provider: &Provider, mut spec: providers::LaunchSpec) -> Result<Vec<ModelChoice>> {
    // Its connector may have been downloading since it was asked for.
    crate::disconnect::require_on(provider)?;
    let cwd = std::env::temp_dir().display().to_string();
    // The connectors come from npm's cache, which agents can write to: they
    // only ever run behind the wall.
    if crate::sandbox::available() {
        let access = crate::sandbox::Access::for_agent(provider, false);
        spec = crate::sandbox::wrap_for(&spec, &cwd, &crate::protect::Guard::default(), &[], &[], &access)?;
    } else {
        spec = crate::sandbox::unwalled(spec, provider)?;
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let conn = AcpConnection::spawn(&spec, &cwd, tx)?;
    let drain = {
        let conn = conn.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                match ev {
                    AcpEvent::Request { rpc_id, .. } => {
                        let _ = conn.respond(rpc_id, Err("listing models only".into()));
                    }
                    AcpEvent::Exited(_) => break,
                    _ => {}
                }
            }
        })
    };
    let run = async {
        conn.initialize(false).await?;
        let (_, info) = conn.new_session_full(&cwd, &[]).await?;
        Ok::<Value, anyhow::Error>(info)
    };
    let info = tokio::select! {
        r = tokio::time::timeout(Duration::from_secs(60), run) => r,
        e = crate::disconnect::until_off(provider) => Ok(Err(e)),
    };
    conn.kill().await;
    drain.abort();
    let info = info.map_err(|_| anyhow!("timed out"))??;
    let mut out = vec![];
    let opts = info.get("configOptions").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(m) = opts.iter().find(|o| o.get("category").and_then(Value::as_str) == Some("model")) {
        for o in m.get("options").and_then(Value::as_array).into_iter().flatten() {
            let Some(id) = o.get("value").and_then(Value::as_str) else { continue };
            if id == "default" {
                continue;
            }
            let name = o.get("name").and_then(Value::as_str).unwrap_or(id);
            let label = match o.get("description").and_then(Value::as_str).filter(|d| !d.is_empty()) {
                Some(d) if d.starts_with(name) => d.to_owned(),
                Some(d) => format!("{name} · {d}"),
                None => name.to_owned(),
            };
            out.push(ModelChoice { id: id.to_owned(), label });
        }
    } else if let Some(models) = info.pointer("/models/availableModels").and_then(Value::as_array) {
        for m in models {
            if let Some(id) = m.get("modelId").and_then(Value::as_str) {
                let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                out.push(ModelChoice { id: id.to_owned(), label: name.to_owned() });
            }
        }
    }
    if out.is_empty() {
        return Err(anyhow!("the agent listed no models"));
    }
    Ok(out)
}

impl Hub {
    /// With the lists of disconnected AIs, for when they're back.
    fn saved_catalog(&self) -> Catalog {
        self.store().get_setting(CATALOG_KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// What each AI you use lists.
    pub fn model_catalog(&self) -> Catalog {
        let mut all = self.saved_catalog();
        all.retain(|k, _| !crate::disconnect::is_off(k));
        all
    }

    pub fn auto_upgrade_models(&self) -> bool {
        self.store().get_setting(AUTO_KEY).ok().flatten().map_or(true, |v| v != "false")
    }

    pub fn set_auto_upgrade_models(&self, on: bool) -> Result<()> {
        self.store().set_setting(AUTO_KEY, if on { "true" } else { "false" })?;
        Ok(())
    }

    /// The newest version of `id`'s family that the CLI lists (or `id`).
    pub fn latest_of(&self, provider: &Provider, id: &str) -> String {
        let cat = self.model_catalog();
        kind_key(provider)
            .and_then(|k| cat.get(k))
            .and_then(|list| newer_in_family(id, list))
            .unwrap_or_else(|| id.to_owned())
    }

    /// The provider's top model: the one its CLI calls "most capable", else
    /// the newest of `fallback`'s family.
    pub fn top_of(&self, provider: &Provider, fallback: &str) -> String {
        let cat = self.model_catalog();
        let list = kind_key(provider).and_then(|k| cat.get(k));
        let top = list
            .and_then(|l| l.iter().find(|m| m.label.to_lowercase().contains("most capable")))
            .map(|m| m.id.clone());
        top.unwrap_or_else(|| self.latest_of(provider, fallback))
    }

    /// Keep model names ("Opus 5.5") in step with what the CLIs list.
    pub(crate) fn load_model_labels(&self) {
        let cat = self.model_catalog();
        if let Some(list) = cat.get("claudeCode") {
            let map = list
                .iter()
                .filter(|m| !m.id.contains('-'))
                .filter_map(|m| {
                    let name = m.label.split(" · ").next()?.trim();
                    name.chars().any(|c| c.is_ascii_digit()).then(|| (m.id.clone(), name.to_owned()))
                })
                .collect();
            providers::set_alias_labels(map);
        }
    }

    /// New defaults follow the newest versions the CLIs list.
    pub fn fresh_defaults(&self, mut s: ProjectSettings) -> ProjectSettings {
        s.lead.model = self.latest_of(&s.lead.provider, &s.lead.model);
        s
    }

    /// A new project on a computer with only some of the AIs connected: its
    /// lead uses one that is. `ready` holds the connected
    /// kinds; with none, the defaults stay.
    pub fn use_connected(&self, id: Id, ready: &[&str]) -> Result<()> {
        let is_ready = |p: &Provider| kind_key(p).is_some_and(|k| ready.contains(&k) && !crate::disconnect::is_off(k));
        let p = self.project(id)?;
        let mut s = p.settings;
        let before = s.lead.clone();
        if !is_ready(&s.lead.provider) {
            let Some(provider) = ready.iter().filter(|k| !crate::disconnect::is_off(k)).find_map(|k| crate::connect::provider(k)) else { return Ok(()) };
            let Some(model) = providers::default_model(&provider) else { return Ok(()) };
            s.lead.model = self.latest_of(&provider, model);
            s.lead.provider = provider;
        }
        if before != s.lead {
            self.update_project(id, p.name, s)?;
        }
        Ok(())
    }

    /// Re-read every CLI's model list, then upgrade or offer upgrades.
    pub async fn refresh_models(self: &Arc<Self>) -> Catalog {
        // Side by side: a slow download for one doesn't hold up the others.
        let read = |p: Provider| async move {
            let k = kind_key(&p)?;
            crate::disconnect::require_on(&p).ok()?;
            providers::launch_spec(&p)?;
            let list = async {
                crate::connect::connector_ready(&p).await?;
                list_models(&p).await
            };
            list.await.map_err(|e| tracing::info!("model list for {k}: {e:#}")).ok().map(|l| (k, l))
        };
        let (a, b, c, d) = tokio::join!(read(Provider::ClaudeCode), read(Provider::Codex), read(Provider::Antigravity), read(Provider::Grok));
        self.keep_models([a, b, c, d].into_iter().flatten())
    }

    /// Save fresh model lists, then upgrade or offer upgrades.
    pub(crate) fn keep_models(self: &Arc<Self>, lists: impl IntoIterator<Item = (&'static str, Vec<ModelChoice>)>) -> Catalog {
        let mut cat = self.saved_catalog();
        // One may have been disconnected while its list was read.
        cat.extend(lists.into_iter().filter(|(k, _)| !crate::disconnect::is_off(k)).map(|(k, l)| (k.to_owned(), l)));
        let _ = self.store().set_setting(CATALOG_KEY, &serde_json::to_string(&cat).unwrap_or_default());
        self.load_model_labels();
        // "opus" may be a newer version now.
        self.relabel_agents(false);
        self.upgrade_between_runs();
        self.emit(crate::hub::HubEvent::Changed { project_id: None });
        self.model_catalog()
    }

    /// Agents on an older version of a model family, per project not in a
    /// run: (agent, newer id).
    fn upgradable(&self, project_id: Id) -> Vec<(Agent, String)> {
        let Ok(p) = self.project(project_id) else { return vec![] };
        if p.settings.run_active {
            return vec![];
        }
        self.list_agents(project_id)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|a| {
                let m = a.config.model.clone()?;
                let newer = self.latest_of(&a.config.provider, &m);
                (newer != m).then_some((a, newer))
            })
            .collect()
    }

    /// Between runs: upgrade agents to the newest version of their model
    /// (setting on), or offer it once (setting off).
    pub(crate) fn upgrade_between_runs(self: &Arc<Self>) {
        let auto = self.auto_upgrade_models();
        for p in self.list_projects().unwrap_or_default() {
            let ups = self.upgradable(p.id);
            if ups.is_empty() {
                continue;
            }
            if auto {
                self.apply_upgrades(p.id, &ups);
                continue;
            }
            let mut pairs: Vec<(String, String)> = ups
                .iter()
                .map(|(a, n)| (providers::model_label(&a.config.provider, a.config.model.as_deref()), providers::model_label(&a.config.provider, Some(n))))
                .collect();
            pairs.sort();
            pairs.dedup();
            let key = format!("model_offer:{}:{}", p.id, pairs.iter().map(|(a, b)| format!("{a}>{b}")).collect::<Vec<_>>().join(","));
            if self.store().get_setting(&key).ok().flatten().is_some() {
                continue; // offered before; "Not now" means not again for these versions
            }
            let _ = self.store().set_setting(&key, "offered");
            let text = pairs
                .iter()
                .map(|(old, new)| format!("{new} is available. Update agents using {old}?"))
                .collect::<Vec<_>>()
                .join("\n");
            self.ask(
                p.id,
                None,
                StepIn::Suggestion,
                text,
                vec![
                    crate::model::PermissionOption { option_id: "update".into(), name: "Update all".into(), kind: "allow_once".into() },
                    crate::model::PermissionOption { option_id: "later".into(), name: "Not now".into(), kind: "reject_once".into() },
                ],
                None,
                crate::team::Pending::ModelUpgrade,
            );
        }
    }

    pub(crate) fn apply_upgrades(self: &Arc<Self>, project_id: Id, ups: &[(Agent, String)]) {
        for (a, newer) in ups {
            let mut c = a.config.clone();
            c.model = Some(newer.clone());
            // Two agents can move to the same model; their names (and pages) stay apart.
            let Ok(name) = self.unique_label(project_id, &c, Some(a.id)) else { continue };
            let _ = self.store().update_agent(a.id, &name, &c);
            self.move_agent_page(a, &name);
            // The next message starts a session on the new version.
            self.stop_runtime_later(a.id);
        }
        // The lead's pick follows its agent.
        if let Ok(p) = self.project(project_id) {
            if let Some((_, newer)) = ups.iter().find(|(a, _)| Some(a.id) == p.settings.lead_agent_id) {
                let mut s = p.settings.clone();
                s.lead.model = newer.clone();
                let _ = self.store().update_project(p.id, &p.name, &s);
            }
        }
        if !ups.is_empty() {
            let list = ups.iter().map(|(a, n)| format!("{} → {}", a.name, providers::model_label(&a.config.provider, Some(n)))).collect::<Vec<_>>();
            self.board(project_id, format!("Updated to the newest model versions: {}.", list.join(", ")));
            self.refresh_vault(project_id);
            self.emit(crate::hub::HubEvent::Changed { project_id: Some(project_id) });
        }
    }

    pub(crate) fn upgrade_now(self: &Arc<Self>, project_id: Id) {
        let ups = self.upgradable(project_id);
        self.apply_upgrades(project_id, &ups);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str) -> ModelChoice {
        ModelChoice { id: id.into(), label: id.into() }
    }

    #[test]
    fn families_follow_new_versions() {
        assert_eq!(family("gpt-6.3-astra"), ("gpt-astra".into(), vec![6, 3]));
        assert_eq!(family("claude-opus-5-5"), ("claude-opus".into(), vec![5, 5]));
        assert_eq!(family("gemini-4-neon"), ("gemini-neon".into(), vec![4]));
        let list = [m("gpt-6.4-astra"), m("gpt-6.3-astra"), m("gpt-6.2-sol"), m("gemini-5-neon"), m("claude-opus-5-6"), m("claude-fable-5-3[1m]")];
        assert_eq!(newer_in_family("gpt-6.3-astra", &list).as_deref(), Some("gpt-6.4-astra"));
        assert_eq!(newer_in_family("gpt-6.2-sol", &list), None);
        assert_eq!(newer_in_family("gemini-4-neon", &list).as_deref(), Some("gemini-5-neon"));
        assert_eq!(newer_in_family("claude-opus-5-5", &list).as_deref(), Some("claude-opus-5-6"));
        assert_eq!(newer_in_family("claude-fable-5-2[1m]", &list).as_deref(), Some("claude-fable-5-3[1m]"));
        assert_eq!(newer_in_family("opus", &list), None, "aliases already follow the newest");
        let list = [m("gpt-6.4-astra-preview"), m("gpt-6.4-astra-mini"), m("gpt-7-sol"), m("gpt-6.3-astra")];
        assert_eq!(newer_in_family("gpt-6.3-astra", &list), None, "no previews, minis or other families");
    }

    #[tokio::test]
    async fn agents_move_to_the_newest_version_only_between_runs() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&d)?;
        let p = hub.create_project("Demo".into(), d.display().to_string())?;
        for _ in 0..2 {
            let cfg = AgentConfig {
                provider: Provider::Codex,
                model: Some("gpt-6.3-astra".into()),
                effort: None,
                chat_only: false,
                role: crate::roles::preset(crate::roles::WORKER),
                trust: TrustLevel::High,
                can_message_team: true,
                part: None,
                why: None,
                standing_rules: vec![],
            };
            hub.create_agent(p.id, String::new(), cfg)?;
        }
        let mut cat = Catalog::new();
        cat.insert("codex".into(), vec![m("gpt-6.4-astra"), m("gpt-6.3-astra")]);
        hub.store().set_setting(CATALOG_KEY, &serde_json::to_string(&cat)?)?;
        let astra = |hub: &Hub| hub.list_agents(p.id).unwrap().into_iter().filter(|a| a.config.provider == Provider::Codex).map(|a| a.config.model.unwrap()).collect::<Vec<_>>();

        // During a run nothing changes.
        let mut s = hub.project(p.id)?.settings;
        s.run_active = true;
        hub.store().update_project(p.id, "Demo", &s)?;
        hub.upgrade_between_runs();
        assert!(astra(&hub).iter().all(|m| m == "gpt-6.3-astra"));

        // Names neither: agents write to each other by name.
        let first = hub.list_agents(p.id)?[0].clone();
        hub.store().update_agent(first.id, "Old name", &first.config)?;
        hub.relabel_agents(false);
        assert_eq!(hub.agent(first.id)?.name, "Old name");
        let pages = crate::vault::Vault::for_project(&hub.project(p.id)?).root().join("Agents");
        std::fs::create_dir_all(&pages)?;
        std::fs::write(pages.join("Old name.md"), "kept")?;

        // Between runs, with the setting off, you're asked once.
        s.run_active = false;
        hub.store().update_project(p.id, "Demo", &s)?;
        hub.relabel_agents(false);
        assert_ne!(hub.agent(first.id)?.name, "Old name");
        assert!(!pages.join("Old name.md").exists() && std::fs::read_dir(&pages)?.flatten().any(|f| std::fs::read_to_string(f.path()).is_ok_and(|t| t == "kept")), "the agent's page goes with it");
        hub.set_auto_upgrade_models(false)?;
        hub.upgrade_between_runs();
        assert!(astra(&hub).iter().all(|m| m == "gpt-6.3-astra"));
        assert_eq!(hub.pending.lock().unwrap().values().filter(|(p, _)| matches!(p, crate::team::Pending::ModelUpgrade)).count(), 1);
        hub.upgrade_between_runs();
        assert_eq!(hub.pending.lock().unwrap().len(), 1, "not asked twice for the same versions");

        // With it on, they move by themselves; new defaults use it too.
        hub.set_auto_upgrade_models(true)?;
        hub.upgrade_between_runs();
        assert!(astra(&hub).iter().all(|m| m == "gpt-6.4-astra"), "{:?}", astra(&hub));
        let names: std::collections::HashSet<String> = hub.list_agents(p.id)?.into_iter().map(|a| a.name).collect();
        assert_eq!(names.len(), hub.list_agents(p.id)?.len(), "each agent keeps a name of its own: {names:?}");
        assert_eq!(hub.latest_of(&Provider::Codex, "gpt-6.3-astra"), "gpt-6.4-astra");
        Ok(())
    }
}

#[cfg(test)]
mod connected_tests {
    use super::*;

    #[tokio::test]
    async fn a_new_project_uses_the_ais_that_are_connected() -> Result<()> {
        let hub = Hub::with_store(crate::store::Store::in_memory()?, None).await?;
        let picks = |ready: &[&str]| -> Result<Provider> {
            let d = std::env::temp_dir().join(format!("connected-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&d)?;
            let p = hub.create_project("P".into(), d.display().to_string())?;
            hub.use_connected(p.id, ready)?;
            Ok(hub.project(p.id)?.settings.lead.provider)
        };
        use Provider::*;
        assert_eq!(picks(&[])?, ClaudeCode);
        assert_eq!(picks(&["claudeCode", "codex", "antigravity"])?, ClaudeCode);
        assert_eq!(picks(&["claudeCode"])?, ClaudeCode);
        assert_eq!(picks(&["codex"])?, Codex);
        assert_eq!(picks(&["codex", "antigravity"])?, Codex);
        assert_eq!(picks(&["claudeCode", "antigravity"])?, ClaudeCode);
        assert_eq!(picks(&["antigravity", "grok"])?, Antigravity);
        assert_eq!(picks(&["grok"])?, Grok);
        Ok(())
    }
}
