//! Disconnecting one of the official AIs: the app stops using it, its agents
//! and any run it has a part in stop, and projects and chats stay. The tool
//! itself stays installed, and signed in unless the owner also signs out.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{bail, Result};

use crate::hub::Hub;
use crate::model::{Agent, Id, Provider};
use crate::{connect, models::kind_key, providers};

const KEY: &str = "disconnected_ais";
const SIGNED_OUT: &str = "signed_out_ais";

/// The kinds the owner disconnected: every place that starts one of the tools
/// looks here. Each unit test has its own.
#[cfg(not(test))]
static OFF: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());
#[cfg(test)]
thread_local!(static OFF: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) });

fn set_off(list: Vec<String>) {
    #[cfg(not(test))]
    {
        *OFF.write().unwrap() = list;
    }
    #[cfg(test)]
    OFF.with(|o| *o.borrow_mut() = list);
}

/// The owner disconnected this AI.
pub fn is_off(kind: &str) -> bool {
    #[cfg(not(test))]
    let off = OFF.read().unwrap();
    #[cfg(test)]
    let off = OFF.with(|o| o.borrow().clone());
    off.iter().any(|k| k == kind)
}

/// An error in plain words when the owner disconnected this AI.
pub(crate) fn require_on(p: &Provider) -> Result<()> {
    if kind_key(p).is_some_and(is_off) {
        bail!("{} is disconnected. Connect it under Connections, or pick another AI.", providers::label(p));
    }
    Ok(())
}

/// Ends, with that error, once the owner disconnects this AI: for a short
/// session with its tool, which no agent's Stop reaches.
pub(crate) async fn until_off(p: &Provider) -> anyhow::Error {
    loop {
        if let Err(e) = require_on(p) {
            return e;
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}

/// When the app signed Codex out (seconds since 1970): older numbers in its
/// logs are about another account.
static CODEX_SINCE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

pub(crate) fn codex_since() -> i64 {
    CODEX_SINCE.load(std::sync::atomic::Ordering::Relaxed)
}

impl Hub {
    /// The AIs the app signed out, and when.
    fn signed_out(&self) -> HashMap<String, i64> {
        self.store().get_setting(SIGNED_OUT).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub(crate) fn load_disconnected(&self) {
        CODEX_SINCE.store(self.signed_out().get("codex").copied().unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
        set_off(self.store().get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default());
    }

    fn save_off(&self, kind: &str, off: bool) -> Result<()> {
        let mut list: Vec<String> = crate::usage::PLAN_PROVIDERS.iter().filter(|k| is_off(k) && **k != kind).map(|k| k.to_string()).collect();
        if off {
            list.push(kind.to_owned());
        }
        self.store().set_setting(KEY, &serde_json::to_string(&list)?)?;
        set_off(list);
        Ok(())
    }

    /// Its agents, by project.
    fn agents_on(&self, kind: &str) -> Result<Vec<(Id, String, bool, Vec<Agent>)>> {
        let mut out = vec![];
        for p in self.list_projects()? {
            let on: Vec<Agent> = self.list_agents(p.id)?.into_iter().filter(|a| kind_key(&a.config.provider) == Some(kind)).collect();
            // As the lead, a part, the final check, or in a plan that waits for a yes.
            let s = &p.settings;
            let picked = [Some(&s.lead), s.owners_checker(), s.lead_checker()].into_iter().flatten().any(|m| kind_key(&m.provider) == Some(kind));
            let stops = s.run_active && (picked || !on.is_empty() || self.plan_uses(p.id, kind));
            if stops || !on.is_empty() {
                out.push((p.id, p.name, stops, on));
            }
        }
        Ok(out)
    }

    /// The projects whose run stops if this AI is disconnected now.
    pub fn runs_on(&self, kind: &str) -> Result<Vec<String>> {
        Ok(self.agents_on(kind)?.into_iter().filter(|(_, _, stops, _)| *stops).map(|(_, name, ..)| name).collect())
    }

    /// Stop using this AI. With `sign_out`, its tool is signed out as well,
    /// for everything on this computer.
    pub async fn disconnect(self: &Arc<Self>, kind: &str, sign_out: bool) -> Result<()> {
        let Some(provider) = connect::provider(kind) else { bail!("unknown AI") };
        // First, so that nothing new starts on it.
        self.save_off(kind, true)?;
        for (project, _, stops, agents) in self.agents_on(kind)? {
            if stops {
                self.stop_run_saying(project, format!("The run stopped because you disconnected {}.", providers::label(&provider))).await?;
            }
            for a in agents {
                if self.is_busy(a.id) {
                    self.cancel_turn(a.id).await?;
                }
                self.stop_agent(a.id).await;
            }
        }
        // The old account's numbers.
        crate::usage::forget_probes();
        let forget = || if provider == Provider::Grok { crate::sandbox::forget_grok_sign_in() } else { Ok(()) };
        let forgot = forget();
        self.emit(crate::hub::HubEvent::Changed { project_id: None });
        let mut out = self.signed_out();
        if !sign_out {
            out.remove(kind).filter(|_| kind != "codex").map(|_| self.save_signed_out(&out)).transpose()?;
            return Ok(forgot?);
        }
        let done = connect::sign_out(kind).await;
        // Asking it whether it worked made a copy again.
        let forgot = forget();
        done?;
        out.insert(kind.to_owned(), chrono::Utc::now().timestamp());
        self.save_signed_out(&out)?;
        Ok(forgot?)
    }

    fn save_signed_out(&self, out: &HashMap<String, i64>) -> Result<()> {
        self.store().set_setting(SIGNED_OUT, &serde_json::to_string(out)?)?;
        self.load_disconnected();
        Ok(())
    }

    /// The owner connects it again. Returns whether the app signed it out, so
    /// that it needs a sign-in even when its tool can't tell.
    pub fn reconnect(&self, kind: &str) -> Result<bool> {
        if is_off(kind) {
            if kind == "grok" {
                crate::sandbox::forget_grok_sign_in()?;
            }
            self.save_off(kind, false)?;
        }
        Ok(self.signed_out().contains_key(kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn hub_parts() -> Vec<crate::team::Part> {
        vec![crate::team::Part { part: "Build".into(), task: "x".into(), provider: Provider::Codex, model: "gpt-6.3-astra".into(), effort: None, why: String::new() }]
    }

    #[tokio::test]
    async fn a_disconnected_ai_stays_off_until_connected_again() -> Result<()> {
        let hub = Hub::with_store(Store::in_memory()?, None).await?;
        let dir = std::env::temp_dir().join(format!("off-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let p = hub.create_project("Garden".into(), dir.display().to_string())?;
        let mut s = p.settings.clone();
        (s.goal, s.lead.provider, s.lead.model) = ("x".into(), Provider::Codex, "gpt-6.3-astra".into());
        hub.update_project(p.id, p.name.clone(), s)?;
        let lead = hub.sync_lead(p.id).await?;
        hub.store().set_setting("model_catalog", r#"{"codex":[{"id":"gpt-6.3-astra","label":"GPT-6.3 Astra"}],"grok":[{"id":"grok-4.7","label":"Grok 4.7"}]}"#)?;
        assert!(hub.runs_on("codex")?.is_empty(), "no run is going");
        hub.set_run_active(p.id, true)?;
        assert_eq!(hub.runs_on("codex")?, ["Garden"]);
        assert!(hub.runs_on("claudeCode")?.is_empty());
        // The final check is a part in the run too.
        let mut s = hub.project(p.id)?.settings;
        s.final_checker = Some(crate::model::ModelPick { provider: Provider::Antigravity, model: "gemini-4-neon".into(), effort: None, chat_only: None });
        hub.update_project(p.id, p.name.clone(), s)?;
        assert_eq!(hub.runs_on("antigravity")?, ["Garden"]);

        hub.disconnect("codex", false).await?;
        assert!(!hub.project(p.id)?.settings.run_active);
        assert!(hub.list_messages(p.id, 50)?.iter().any(|m| m.text.contains("stopped because you disconnected Codex")));
        // Not offered, not asked, not started; the others are as before.
        assert_eq!(hub.model_catalog().keys().collect::<Vec<_>>(), ["grok"]);
        assert!(hub.plan_providers(None).is_empty());
        assert!(hub.set_run_active(p.id, true).is_err(), "no other way starts it either");
        let split_card = hub.start_parts(&lead, hub_parts());
        assert!(split_card.unwrap_err().to_string().contains("Codex is disconnected"));
        let e = hub.start_run(p.id).await.unwrap_err().to_string();
        assert!(e.contains("Codex is disconnected") && !hub.project(p.id)?.settings.run_active, "{e}");
        let split = serde_json::json!({ "parts": [{ "part": "Build", "task": "x", "model": "gpt-6.3-astra" }] });
        assert!(hub.parse_parts(&split).unwrap_err().to_string().contains("Codex is disconnected"));
        let found = providers::detect().await;
        assert!(found.iter().all(|d| d.disconnected == (d.kind == "codex")) && !found[1].ready());
        // Reading the others' lists again keeps its own for later.
        hub.keep_models([("grok", vec![])]);
        assert!(!hub.model_catalog().contains_key("codex"));
        let gone = until_off(&Provider::Codex).await.to_string();
        assert!(gone.contains("disconnected"));
        // It's still off after a restart.
        set_off(vec![]);
        hub.load_disconnected();
        assert!(is_off("codex") && hub.agent(lead.id).is_ok());

        assert!(!hub.reconnect("codex")?, "the app never signed it out");
        assert!(hub.model_catalog().contains_key("codex"));
        assert!(!is_off("codex") && hub.parse_parts(&split).is_ok());
        assert!(hub.disconnect("bing", false).await.is_err());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
