//! Other AIs: the ones the owner adds next to the signed-in plans, such
//! as a local model on Ollama, a model on OpenRouter, or an open-source agent
//! that speaks ACP. The lead can give them parts by name. They are read-only
//! unless a project turns that rule off (see [`Hub::read_only`]).

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

use crate::hub::{Hub, HubEvent};
use crate::model::*;

const KEY: &str = "other_ais";
/// Key settings are per AI, apart from the list, so nothing that shows or
/// exports the list can carry a key along.
pub(crate) const API_KEY: &str = "other_ai_key:";

/// Names that mean one of the plans when the lead says them.
const TAKEN: &[&str] = &[
    "claude", "claude code", "anthropic", "opus", "sonnet", "haiku", "fable", "codex", "openai", "chatgpt", "gpt", "antigravity", "agy", "gemini", "google", "grok", "grok build", "xai", ADDED,
];

/// The provider word the lead uses for any of these.
pub const ADDED: &str = "added";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OtherAi {
    pub id: Id,
    /// The owner's name for it, which the lead uses too.
    pub name: String,
    pub provider: Provider,
    /// Model id as the endpoint or agent names it; empty: the agent's default.
    #[serde(default)]
    pub model: String,
    /// What the owner says it's good for, passed to the lead.
    #[serde(default)]
    pub good_for: String,
    /// Whether a key is saved for it (the key itself is never listed).
    #[serde(default)]
    pub has_key: bool,
}

/// An agent the app was tested with, found on this Mac.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FoundAgent {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

/// Agents tested with the app: name, program, the folder in home its own
/// installer uses, and what makes it talk to other apps.
const TESTED: &[(&str, &str, &str, &[&str])] = &[("OpenCode", "opencode", ".opencode/bin", &["acp"])];

/// Which of those are installed. Only looks for the program's file: nothing
/// is started, and no settings or sign-ins are read.
pub fn found_agents() -> Vec<FoundAgent> {
    let home = std::env::var("HOME").unwrap_or_default();
    TESTED
        .iter()
        .filter_map(|(name, program, dir, args)| {
            let own = std::path::Path::new(&home).join(dir).join(program);
            let command = if crate::providers::find_on_path(program).is_some() {
                (*program).to_owned()
            } else if own.is_file() {
                own.display().to_string()
            } else {
                return None;
            };
            Some(FoundAgent { name: (*name).into(), command, args: args.iter().map(|a| (*a).into()).collect() })
        })
        .collect()
}

fn local_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_unspecified(),
            std::net::IpAddr::V6(v) => v.is_loopback(),
        };
    }
    host == "localhost" || host.ends_with(".local")
}

/// Tidy and check an endpoint address: "…/v1/chat/completions/" becomes "…/v1".
pub fn clean_url(url: &str, has_key: bool) -> Result<String> {
    let u = url.trim().trim_end_matches('/');
    let u = u.strip_suffix("/chat/completions").unwrap_or(u).trim_end_matches('/');
    let parsed = reqwest::Url::parse(u).map_err(|_| anyhow!("\"{url}\" isn't a web address; it should start with http:// or https://"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        bail!("the address should start with http:// or https://");
    }
    if has_key && parsed.scheme() == "http" && !local_host(parsed.host_str().unwrap_or_default()) {
        bail!("use an https:// address when it needs a key, so the key can't be read on the way");
    }
    Ok(u.to_owned())
}

impl Hub {
    pub fn other_ais(&self) -> Vec<OtherAi> {
        let mut list: Vec<OtherAi> =
            self.store().get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        for a in &mut list {
            a.has_key = self.has_saved_key(a.id);
        }
        list
    }

    fn has_saved_key(&self, id: Id) -> bool {
        self.has_key(&format!("{API_KEY}{id}"))
    }

    pub(crate) fn saved_key(&self, id: Id) -> Result<Option<String>> {
        self.key(&format!("{API_KEY}{id}"))
    }

    /// Check what was typed, and tidy it. `key`: `None` keeps the saved one.
    fn checked(&self, mut ai: OtherAi, key: Option<&str>) -> Result<OtherAi> {
        ai.name = ai.name.split_whitespace().collect::<Vec<_>>().join(" ");
        ai.model = ai.model.trim().to_owned();
        ai.good_for = ai.good_for.trim().to_owned();
        if ai.name.is_empty() {
            bail!("give it a name");
        }
        // One added before its name was taken (Grok Build) keeps it.
        let kept = self.other_ais().iter().any(|o| o.id == ai.id && o.name.eq_ignore_ascii_case(&ai.name));
        if !kept && TAKEN.contains(&ai.name.to_lowercase().as_str()) {
            bail!("\"{}\" is taken; pick another name", ai.name);
        }
        if self.other_ais().iter().any(|o| o.id != ai.id && o.name.eq_ignore_ascii_case(&ai.name)) {
            bail!("you already added one called \"{}\"", ai.name);
        }
        let has_key = key.map_or_else(|| self.has_saved_key(ai.id), |k| !k.trim().is_empty());
        match &mut ai.provider {
            Provider::OpenAiCompatible { base_url, .. } => {
                *base_url = clean_url(base_url, has_key)?;
                if ai.model.is_empty() {
                    bail!("pick a model");
                }
            }
            Provider::CustomAcp { command, .. } => {
                *command = command.trim().to_owned();
                if let (Some(rest), Ok(home)) = (command.strip_prefix("~/"), std::env::var("HOME")) {
                    *command = format!("{home}/{rest}");
                }
                if command.is_empty() {
                    bail!("give the command that starts it");
                }
            }
            _ => bail!("Claude Code, Codex, Antigravity and Grok Build have their own Connect button"),
        }
        Ok(ai)
    }

    /// Add an AI, or change one (same id). `key`: `None` keeps the saved key,
    /// an empty one removes it.
    pub fn save_other_ai(&self, ai: OtherAi, key: Option<String>) -> Result<Vec<OtherAi>> {
        let ai = self.checked(ai, key.as_deref())?;
        let mut list = self.other_ais();
        // A key belongs to the address it was typed for: never carried to another.
        let moved = list.iter().find(|o| o.id == ai.id).is_some_and(|o| o.provider != ai.provider);
        if key.is_some() || moved {
            self.save_key(&format!("{API_KEY}{}", ai.id), key.as_deref().unwrap_or_default())?;
        }
        match list.iter_mut().find(|o| o.id == ai.id) {
            Some(o) => *o = ai,
            None => list.push(ai),
        }
        self.store().set_setting(KEY, &serde_json::to_string(&list)?)?;
        self.emit(HubEvent::Changed { project_id: None });
        Ok(self.other_ais())
    }

    /// Take an AI off the list, and forget its key. Agents already using it
    /// keep their chats.
    pub fn remove_other_ai(&self, id: Id) -> Result<Vec<OtherAi>> {
        let list: Vec<OtherAi> = self.other_ais().into_iter().filter(|o| o.id != id).collect();
        self.save_key(&format!("{API_KEY}{id}"), "")?;
        self.store().set_setting(KEY, &serde_json::to_string(&list)?)?;
        self.emit(HubEvent::Changed { project_id: None });
        Ok(list)
    }

    /// The key for an endpoint: only one saved for that same address.
    pub(crate) fn endpoint_key(&self, provider: &Provider, model: &str) -> Result<Option<String>> {
        let Provider::OpenAiCompatible { base_url, api_key_env } = provider else { return Ok(None) };
        let list = self.other_ais();
        let same = |o: &&OtherAi| matches!(&o.provider, Provider::OpenAiCompatible { base_url: b, .. } if b == base_url) && o.has_key;
        let saved = match list.iter().filter(same).find(|o| o.model == model).or_else(|| list.iter().find(same)) {
            Some(o) => self.saved_key(o.id)?,
            None => None,
        };
        Ok(saved.or_else(|| api_key_env.as_ref().and_then(|k| std::env::var(k).ok())))
    }

    /// The models an endpoint lists, for the picker. `id`: use its saved key.
    pub async fn endpoint_models(&self, base_url: &str, key: Option<String>, id: Option<Id>) -> Result<Vec<String>> {
        let typed = key.map(|k| k.trim().to_owned()).filter(|k| !k.is_empty());
        let url = clean_url(base_url, typed.is_some())?;
        // A saved key only goes to the address it was saved for.
        let same = |o: &OtherAi| Some(o.id) == id && matches!(&o.provider, Provider::OpenAiCompatible { base_url: b, .. } if *b == url);
        let key = match (typed, self.other_ais().into_iter().find(same)) {
            (None, Some(ai)) => self.saved_key(ai.id)?,
            (typed, _) => typed,
        };
        let mut req = self.http.get(format!("{url}/models")).timeout(Duration::from_secs(15));
        if let Some(k) = key {
            req = req.bearer_auth(k);
        }
        let probe = Provider::OpenAiCompatible { base_url: url, api_key_env: None };
        let plain = |e: String| anyhow!(crate::providers::plain_error(&probe, &e));
        let res = req.send().await.map_err(|e| plain(format!("{:#}", anyhow!(e))))?;
        if !res.status().is_success() {
            return Err(plain(format!("endpoint returned {}", res.status())));
        }
        let body: Value = res.json().await.map_err(|_| anyhow!("that address answered, but not with a list of models"))?;
        let mut out: Vec<String> =
            body.get("data").and_then(Value::as_array).into_iter().flatten().filter_map(|m| m.get("id").and_then(Value::as_str)).map(str::to_owned).collect();
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// Ask it for one short answer before it's added, in an empty folder and
    /// read-only. Returns what it said.
    pub async fn test_other_ai(self: &Arc<Self>, ai: OtherAi, key: Option<String>) -> Result<String> {
        let ai = self.checked(ai, key.as_deref())?;
        // Inside the wall a missing program looks like one that stopped.
        if let Provider::CustomAcp { command, .. } = &ai.provider {
            if !crate::providers::is_installed(command) {
                let name = command.rsplit('/').next().unwrap_or(command);
                bail!("\"{name}\" wasn't found on this Mac. Install it and sign in with its own program first, then try again.");
            }
        }
        let unchanged = self.other_ais().iter().any(|o| o.id == ai.id && o.provider == ai.provider);
        let key = match key {
            Some(k) => Some(k.trim().to_owned()).filter(|k| !k.is_empty()),
            None if unchanged => self.saved_key(ai.id)?,
            None => None,
        };
        let dir = std::env::temp_dir().join(format!("exarca-agents-try-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let seat = ModelPick { provider: ai.provider.clone(), model: ai.model.clone(), effort: None, chat_only: None };
        let res = crate::ask::ask_added(&self.http, &seat, key, &dir.display().to_string(), "Reply with one word: ready").await;
        let _ = std::fs::remove_dir_all(&dir);
        let text = res.map_err(|e| {
            if format!("{e:#}").contains(crate::providers::STOPPED) {
                anyhow!("It stopped before it answered. Check the command, and that you're signed in with its own program.")
            } else {
                e
            }
        })?;
        if text.trim().is_empty() {
            bail!("it started but gave no answer; check the model name");
        }
        Ok(text.trim().chars().take(200).collect())
    }

    /// The added AI a lead means by this provider and model, if any.
    pub(crate) fn find_other(&self, provider: &str, model: &str) -> Option<OtherAi> {
        let (p, m) = (provider.trim(), model.trim());
        let list = self.other_ais();
        let by = |f: &dyn Fn(&OtherAi) -> bool| list.iter().find(|o| f(o)).cloned();
        // Naming one of the plans means the plan, even if one added earlier shares its name.
        if p.to_lowercase() != ADDED && TAKEN.contains(&p.to_lowercase().as_str()) {
            return None;
        }
        if let Some(o) = by(&|o| o.name.eq_ignore_ascii_case(p)) {
            return Some(o);
        }
        by(&|o| o.name.eq_ignore_ascii_case(m)).or_else(|| by(&|o| !o.model.is_empty() && o.model.eq_ignore_ascii_case(m)))
    }

    /// The owner's name for the added AI an agent runs on.
    pub(crate) fn other_name(&self, provider: &Provider, model: Option<&str>) -> Option<String> {
        if !provider.is_added() {
            return None;
        }
        self.other_ais().into_iter().find(|o| o.provider == *provider && o.model == model.unwrap_or_default()).map(|o| o.name)
    }

    /// What the lead is told about the added AIs (empty when there are none).
    pub(crate) fn others_brief(&self, p: &Project) -> String {
        let list = self.other_ais();
        if list.is_empty() {
            return String::new();
        }
        let read_only = p.settings.rules.free_agents_read_only;
        let mut out = String::from("Other AIs the owner added (in split_work: provider \"added\", and the name here as the model):\n");
        for o in &list {
            let can = match (&o.provider, read_only) {
                (Provider::OpenAiCompatible { .. }, _) => "chat only: it can't open files, so put everything it needs in the task",
                (_, true) => "read-only: it can read the project but not change anything",
                (_, false) => "can read and change files in the project",
            };
            let good = if o.good_for.is_empty() { String::new() } else { format!(" The owner says it's good for: {}.", o.good_for) };
            out.push_str(&format!("- {}: {can}.{good}\n", o.name));
        }
        out.push_str(
            "Pick one when the owner asks for it or its note fits the part; they may have no benchmark scores, so keep hard or risky \
             parts on scored models. A chat-only or read-only one gives its whole result in its report: if the result should be a \
             file, save it yourself or give that to another agent.\n",
        );
        out
    }

    /// May this agent only read? True at Low trust, and for every added AI
    /// while the project's "AIs you added are read-only" rule is on, whatever
    /// trust the agent was given.
    pub fn read_only(&self, agent: &Agent) -> bool {
        agent.config.trust == TrustLevel::Low
            || (agent.config.provider.is_added()
                && self.project(agent.project_id).map_or(true, |p| p.settings.rules.free_agents_read_only))
    }

    /// Stop agents whose session could still write after they became
    /// read-only (a rule or trust change); they start again walled in.
    pub async fn enforce_read_only(&self, project_id: Id) {
        for a in self.list_agents(project_id).unwrap_or_default() {
            let writable = self.runtimes.lock().await.get(&a.id).is_some_and(|rt| !rt.read_only);
            if writable && self.read_only(&a) && self.stop_agent(a.id).await {
                self.system(&a, "Stopped: this agent is read-only now. It starts again, read-only, with its next message.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roles;
    use crate::store::Store;
    use serde_json::json;

    fn ai(name: &str, url: &str, model: &str) -> OtherAi {
        OtherAi {
            id: Uuid::new_v4(),
            name: name.into(),
            provider: Provider::OpenAiCompatible { base_url: url.into(), api_key_env: None },
            model: model.into(),
            good_for: String::new(),
            has_key: false,
        }
    }

    async fn hub() -> Result<(Arc<Hub>, Project, Agent)> {
        let hub = Hub::with_store(Store::in_memory()?, Some(("hub-bus".into(), vec![]))).await?;
        let d = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&d)?;
        let p = hub.create_project("Demo".into(), d.display().to_string())?;
        let mut s = p.settings.clone();
        s.approve_split = false;
        let p = hub.update_project(p.id, p.name.clone(), s)?;
        let lead = hub.sync_lead(p.id).await?;
        hub.save_research("Lead", &crate::research::sample(&["GPT-6.3 Astra"]))?;
        Ok((hub, p, lead))
    }

    #[test]
    fn addresses_are_tidied_and_keys_need_https() {
        assert_eq!(clean_url(" http://localhost:11434/v1/ ", true).unwrap(), "http://localhost:11434/v1");
        assert_eq!(clean_url("https://x.example/v1/chat/completions", true).unwrap(), "https://x.example/v1");
        assert!(clean_url("http://x.example/v1", false).is_ok());
        assert!(clean_url("http://x.example/v1", true).is_err());
        assert!(clean_url("http://localhost.x.example/v1", true).is_err());
        assert!(clean_url("http://10.x.example/v1", true).is_err());
        assert!(clean_url("file:///etc/passwd", false).is_err());
        assert!(clean_url("localhost", false).is_err());
    }

    #[tokio::test]
    async fn trying_an_agent_says_when_its_program_is_missing_or_stops() -> Result<()> {
        let (hub, _p, _lead) = hub().await?;
        let mut one = ai("Agent", "", "");
        for (command, want) in [("no-such-agent-here", "\"no-such-agent-here\" wasn't found"), ("/no/such/agent", "\"agent\" wasn't found"), ("true", "stopped before it answered")] {
            one.provider = Provider::CustomAcp { command: command.into(), args: vec!["acp".into()] };
            let e = hub.test_other_ai(one.clone(), None).await.unwrap_err().to_string();
            assert!(e.contains(want), "{command}: {e}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn keys_stay_out_of_lists_projects_and_other_addresses() -> Result<()> {
        let (hub, p, _) = hub().await?;
        let mut a = ai("Router", "https://a.example/v1", "openai/gpt-oss");
        let list = hub.save_other_ai(a.clone(), Some("s3cret".into()))?;
        assert!(list[0].has_key && !serde_json::to_string(&list)?.contains("s3cret"));
        assert_eq!(hub.endpoint_key(&a.provider, "openai/gpt-oss")?.as_deref(), Some("s3cret"));
        assert_eq!(hub.endpoint_key(&ai("x", "https://b.example/v1", "openai/gpt-oss").provider, "openai/gpt-oss")?, None);
        hub.save_setup(p.id)?;
        assert!(!std::fs::read_to_string(format!("{}/.exarca-agents/project.json", p.folder))?.contains("s3cret"));
        // Renaming keeps the key; another address drops it.
        a.name = "Router 2".into();
        assert!(hub.save_other_ai(a.clone(), None)?[0].has_key);
        a.provider = Provider::OpenAiCompatible { base_url: "https://b.example/v1".into(), api_key_env: None };
        assert!(!hub.save_other_ai(a.clone(), None)?[0].has_key);
        assert!(hub.save_other_ai(ai("router 2", "https://c.example/v1", "m"), None).is_err(), "names are unique");
        hub.save_other_ai(a.clone(), Some("again".into()))?;
        assert!(hub.remove_other_ai(a.id)?.is_empty());
        assert_eq!(hub.endpoint_key(&a.provider, &a.model)?, None);
        Ok(())
    }

    #[tokio::test]
    async fn the_lead_can_pick_an_added_ai_and_it_is_read_only() -> Result<()> {
        let (hub, p, lead) = hub().await?;
        let split = |provider: &str, model: &str| json!({ "parts": [{ "part": format!("{provider}/{model}"), "task": "t", "provider": provider, "model": model }], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } });
        // Not added: refused, never quietly sent to a plan instead.
        for (pr, m) in [("openrouter", "openai/gpt-oss"), ("openai-compatible", "gpt-oss"), ("added", "gemini-thing"), ("ollama", "qwen3")] {
            assert!(hub.bus_call(lead.id, "split_work", split(pr, m)).await.is_err(), "{pr} {m}");
        }
        // Takes connections and never answers, so no turn ends (and none
        // reports back, which would start the lead's own agent).
        let quiet = std::net::TcpListener::bind("127.0.0.1:0")?;
        hub.save_other_ai(ai("Router", &format!("http://{}/v1", quiet.local_addr()?), "openai/gpt-oss"), None)?;
        assert!(hub.others_brief(&p).contains("- Router: chat only"));
        for (pr, m) in [("added", "Router"), ("openrouter", "openai/gpt-oss"), ("router", "anything"), ("", "openai/gpt-oss")] {
            hub.bus_call(lead.id, "split_work", split(pr, m)).await?;
        }
        let team = hub.list_agents(p.id)?;
        let added: Vec<&Agent> = team.iter().filter(|a| a.config.role.id == roles::WORKER).collect();
        assert_eq!(added.len(), 4);
        for a in added {
            assert!(a.config.provider.is_added() && a.name.starts_with("Router"), "{a:?}");
            assert!(a.config.trust == TrustLevel::Low && hub.read_only(a) && !hub.team_enabled(a));
        }
        Ok(())
    }

    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("never happened: {what}");
    }

    #[tokio::test]
    async fn a_read_only_report_is_filed_and_ending_the_session_ends_the_wait() -> Result<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (hub, p, lead) = hub().await?;
        // Answers the first message it gets, and keeps later ones waiting.
        let endpoint = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1", endpoint.local_addr()?);
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            let mut held = vec![];
            while let Ok((mut c, _)) = endpoint.accept().await {
                let _ = c.read(&mut [0u8; 65536]).await;
                if count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    let body = r#"{"choices":[{"message":{"content":"PELICAN found"}}]}"#;
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                } else {
                    held.push(c);
                }
            }
        });
        hub.save_other_ai(ai("Router", &url, "m"), None)?;
        let part = json!({ "parts": [{ "part": "Look", "task": "t", "provider": "added", "model": "Router" }], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } });
        hub.bus_call(lead.id, "split_work", part.clone()).await?;
        let a = hub.list_agents(p.id)?.into_iter().find(|a| a.config.part.as_deref() == Some("Look")).unwrap();
        until("the first turn ends", || !hub.is_busy(a.id)).await;
        let page = crate::vault::Vault::for_project(&p).agent_page(&lead.name, &a, "t")?;
        let page = std::fs::read_to_string(std::path::Path::new(&p.folder).join(crate::vault::VAULT_DIR).join(page))?;
        assert!(page.contains("PELICAN found"), "{page}");

        hub.bus_call(lead.id, "split_work", part).await?;
        until("the second message is sent", || asked.load(std::sync::atomic::Ordering::SeqCst) == 2).await;
        assert!(hub.is_busy(a.id));
        assert!(hub.stop_agent(a.id).await);
        until("the wait ends", || !hub.is_busy(a.id)).await;
        Ok(())
    }

    #[tokio::test]
    async fn the_read_only_rule_beats_the_agents_own_trust() -> Result<()> {
        let (hub, p, lead) = hub().await?;
        let mut c = lead.config.clone();
        c.role = roles::preset(roles::WORKER);
        c.provider = Provider::CustomAcp { command: "opencode".into(), args: vec!["acp".into()] };
        c.trust = TrustLevel::High;
        let a = hub.create_agent(p.id, String::new(), c)?;
        assert!(hub.read_only(&a) && !hub.team_enabled(&a), "High trust, but the rule is on");
        assert!(!hub.read_only(&lead));
        let mut s = hub.project(p.id)?.settings;
        s.rules.free_agents_read_only = false;
        hub.update_project(p.id, p.name.clone(), s)?;
        let mut c = hub.list_agents(p.id)?.into_iter().find(|x| x.id == a.id).unwrap().config;
        assert_eq!(c.trust, TrustLevel::Low, "saved as what it could do");
        c.trust = TrustLevel::High;
        let a = hub.update_agent(a.id, String::new(), c).await?;
        assert!(!hub.read_only(&a), "the owner turned the rule off here, and raised it");
        Ok(())
    }
}
