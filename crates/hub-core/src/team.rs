//! Team coordination: the lead you pick talks with you in the What, splits
//! the work into parts and gives each part to an agent on the model it picked
//! from the scores. Each agent reports only to the lead. When the lead says
//! the work is done, a final check flags issues for you (it never sends work
//! back) and the report is written. Also: the moments that stop for you,
//! runs, and the team bus tools agents call.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

use crate::hub::{Hub, Runtime};
use crate::model::*;
use crate::notes::quoted;
use crate::providers;
use crate::roles::{self, FINAL_CHECK, LEAD, WORKER};
use crate::vault::{Vault, VAULT_DIR};

/// One part of the lead's split: what to do, on which model, and why.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub(crate) struct Part {
    pub part: String,
    pub task: String,
    pub provider: Provider,
    pub model: String,
    pub effort: Option<String>,
    pub why: String,
}

/// What a waiting request will do once you answer it. Saved, so cards
/// still work after the app restarts.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) enum Pending {
    /// An ACP permission request (a risky or costly action).
    Acp {
        agent_id: Id,
        rpc_id: Value,
        /// What "Allow for this project" on the card would allow.
        #[serde(default)]
        actions: Vec<Action>,
    },
    /// An agent wants to send sound files to a model that can hear.
    Listen {
        agent_id: Id,
        files: Vec<String>,
        question: String,
        /// The files as they were when you were asked (see `listen::marks`).
        #[serde(default)]
        marks: Vec<String>,
    },
    /// The lead's split, waiting for your OK ("Show me the plan first" on).
    Split {
        lead: Agent,
        parts: Vec<Part>,
        /// The model the lead chose for the final check, if this plan has one.
        #[serde(default)]
        check: Option<ModelPick>,
    },
    /// The lead's question to you; answered in words.
    Question { agent_id: Id },
    /// An agent repeating itself.
    Stuck { agent_id: Id },
    /// Just so you know (a blocked attempt on a protected folder).
    Notice,
    /// Newer versions of the agents' models are available.
    ModelUpgrade,
    /// An agent's suggested line for the owner's About me note.
    AboutMe { line: String },
    /// An agent asks to use the connectors on the owner's Claude account.
    Connectors { agent_id: Id },
}

pub const APPROVE: &str = "approve";
pub const REJECT: &str = "reject";
/// The choice on a card that allows the same kind of action from now on.
pub const ALLOW_PROJECT: &str = "hub-allow-project";
/// What the lead is told whenever agents start on something.
const REPORTS_COME: &str = "Each report comes to you as a new message, but only after your turn ends. So when you have nothing else to do now, end your turn; don't sleep or check again and again.";

pub const STOP_TURN: &str = "stop";
pub const LET_RUN: &str = "continue";

fn opt(id: &str, name: &str, kind: &str) -> PermissionOption {
    PermissionOption { option_id: id.into(), name: name.into(), kind: kind.into() }
}

/// A permission card's choices with "for this project" added. It replaces the
/// agent's own "always", which the hub couldn't show you or take back.
pub(crate) fn with_project_choice(mut options: Vec<PermissionOption>, actions: &[Action]) -> Vec<PermissionOption> {
    let name = match actions {
        [Action::SendAudio] => "Allow sound files for this project",
        [Action::Delete] => "Allow deleting for this project",
        [Action::SendOut] => "Allow sending for this project",
        [_, ..] => "Allow both for this project",
        [] => return options,
    };
    let Some(at) = options.iter().position(|o| o.kind == "allow_once") else { return options };
    options.insert(at + 1, opt(ALLOW_PROJECT, name, "allow_project"));
    options.retain(|o| o.kind != "allow_always");
    options
}

/// The trust a part's agent starts with: added AIs stay read-only while
/// that team rule is on.
fn part_trust(rules: &TeamRules, provider: &Provider) -> TrustLevel {
    if rules.free_agents_read_only && provider.is_added() { TrustLevel::Low } else { TrustLevel::High }
}

/// Added AIs must stay read-only (a team rule).
pub fn check_part(rules: &TeamRules, provider: &Provider, trust: TrustLevel) -> Option<String> {
    (rules.free_agents_read_only && provider.is_added() && trust != TrustLevel::Low)
        .then(|| "Breaks a team rule: AIs you added are read-only.".to_owned())
}

/// The provider a lead names ("claude", "Codex", "gemini"…), or the one its
/// model belongs to when it names none.
pub(crate) fn parse_provider(name: &str, model: &str) -> Result<Provider> {
    let n = name.trim().to_lowercase();
    let m = model.to_lowercase();
    let pick = |s: &str| -> Option<Provider> {
        if s.contains("claude") || s.contains("anthropic") || ["opus", "sonnet", "haiku", "fable"].iter().any(|k| s.contains(k)) {
            Some(Provider::ClaudeCode)
        } else if s.contains("codex") || s.contains("openai") || s.contains("gpt") || s.contains("chatgpt") {
            Some(Provider::Codex)
        } else if s.contains("antigravity") || s.contains("gemini") || s.contains("google") || s == "agy" {
            Some(Provider::Antigravity)
        } else if s.contains("grok") || ["xai", "x.ai", "spacexsi"].contains(&s) {
            Some(Provider::Grok)
        } else {
            None
        }
    };
    // A named provider that isn't one of the plans ("openrouter", "ollama")
    // must not fall through to a plan because of its model's name.
    let named = !n.is_empty();
    let other = ["compatible", "router", crate::others::ADDED].iter().any(|k| n.contains(k));
    let found = if other { None } else { pick(&n).or_else(|| if named { None } else { pick(&m) }) };
    found.ok_or_else(|| anyhow!("say which provider runs \"{model}\": claude, codex, antigravity or grok"))
}

/// What the final check came to, in one line. It lists issues as
/// "- **High**: …"; its other bullets (checklist items it found met) aren't issues.
const NO_ISSUES: &str = "The final check found no issues.";

fn check_summary(text: &str) -> String {
    let issues = text
        .lines()
        .map(|l| l.trim_start().trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | '*' | '.' | ')' | ' ')).to_lowercase())
        .filter(|l| ["high", "medium", "low"].iter().any(|k| l.strip_prefix(k).is_some_and(|r| r.starts_with([':', '*']))))
        .count();
    match issues {
        0 if text.contains("couldn't run") => "The final check couldn't run, so nobody has checked the work (Final check in Notes says why).".into(),
        0 if text.to_lowercase().contains("no issues found") => NO_ISSUES.into(),
        0 => "Read what the final check said in Notes (Final check).".into(),
        1 => "The final check flagged 1 issue (Final check in Notes).".into(),
        n => format!("The final check flagged {n} issues (Final check in Notes)."),
    }
}

/// The AIs in a tool call's `ruled_out`, by the app's own names. None: not given.
fn ruled_out(args: &Value) -> Result<Option<Vec<String>>> {
    let Some(v) = args.get("ruled_out").filter(|v| !v.is_null()) else { return Ok(None) };
    let wrong = || anyhow!("ruled_out is a list of claude, codex, antigravity and grok, not {v}");
    let mut out = vec![];
    for name in v.as_array().ok_or_else(wrong)? {
        out.push(match name.as_str().unwrap_or_default().trim().to_lowercase().as_str() {
            "claude" | "claude code" | "claudecode" => "claudeCode",
            "codex" | "chatgpt" => "codex",
            "antigravity" | "gemini" => "antigravity",
            "grok" | "grok build" => "grok",
            _ => return Err(wrong()),
        }
        .to_owned());
    }
    Ok(Some(out))
}

fn configs(team: &[Agent]) -> Vec<AgentConfig> {
    team.iter().map(|a| a.config.clone()).collect()
}

impl Hub {
    /// Put something in front of you and remember what to do with the answer.
    pub(crate) fn ask(
        &self,
        project_id: Id,
        agent_id: Option<Id>,
        category: StepIn,
        text: String,
        options: Vec<PermissionOption>,
        flag: Option<String>,
        pending: Pending,
    ) -> String {
        let request_id = Uuid::new_v4().to_string();
        let message = ChatMessage::new(
            project_id,
            agent_id,
            MessageKind::Permission { request_id: request_id.clone(), category, options, resolved: None, flag },
            text,
        );
        self.record(&message);
        self.pending.lock().unwrap().insert(request_id.clone(), (pending, message));
        self.save_pending();
        request_id
    }

    /// A card whose request is gone (answered elsewhere, or its agent
    /// stopped): close it so it leaves every view. Returns whether one closed.
    pub(crate) fn close_stale(&self, request_id: &str) -> bool {
        let mut closed = false;
        for p in self.list_projects().unwrap_or_default() {
            for mut m in self.list_messages(p.id, 5000).unwrap_or_default() {
                let MessageKind::Permission { request_id: r, resolved, .. } = &mut m.kind else { continue };
                if r == request_id && resolved.is_none() {
                    *resolved = Some("Expired".into());
                    self.record(&m);
                    closed = true;
                }
            }
        }
        closed
    }

    /// An update from the owner that every agent on the project must see
    /// (a changed What, an answer that changes the plan). Each agent gets it
    /// at the start of its next turn, once; saved, so a restart keeps it.
    pub(crate) fn owner_update(&self, project_id: Id, except: Option<Id>, text: String) {
        let key = format!("owner_updates:{project_id}");
        let mut list: Vec<Value> = self.store().get_setting(&key).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        list.push(json!({ "at": chrono::Utc::now().to_rfc3339(), "except": except.map(|i| i.to_string()), "text": text }));
        let start = list.len().saturating_sub(20);
        let _ = self.store().set_setting(&key, &Value::Array(list[start..].to_vec()).to_string());
    }

    /// An owner update for one agent only.
    pub(crate) fn owner_update_to(&self, project_id: Id, only: Id, text: String) {
        let key = format!("owner_updates:{project_id}");
        let mut list: Vec<Value> = self.store().get_setting(&key).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        list.push(json!({ "at": chrono::Utc::now().to_rfc3339(), "only": only.to_string(), "text": text }));
        let start = list.len().saturating_sub(20);
        let _ = self.store().set_setting(&key, &Value::Array(list[start..].to_vec()).to_string());
    }

    /// Owner updates this agent hasn't seen yet, as prompt text; marks them seen.
    pub(crate) fn owner_updates_for(&self, agent: &Agent) -> Option<String> {
        let key = format!("owner_updates:{}", agent.project_id);
        let list: Vec<Value> = self.store().get_setting(&key).ok().flatten().and_then(|s| serde_json::from_str(&s).ok())?;
        let seen_key = format!("update_seen:{}", agent.id);
        let seen = self.store().get_setting(&seen_key).ok().flatten().unwrap_or_default();
        let me = agent.id.to_string();
        let fresh: Vec<&str> = list
            .iter()
            .filter(|u| u["at"].as_str().unwrap_or_default() > seen.as_str())
            .filter(|u| u["except"].as_str() != Some(me.as_str()))
            .filter(|u| u["only"].as_str().is_none_or(|o| o == me))
            .filter_map(|u| u["text"].as_str())
            .collect();
        let _ = self.store().set_setting(&seen_key, &chrono::Utc::now().to_rfc3339());
        if fresh.is_empty() {
            return None;
        }
        let keep = &fresh[fresh.len().saturating_sub(5)..];
        Some(format!("[Updates from the owner since your last turn. They override anything older]\n{}\n", keep.join("\n\n")))
    }

    /// Keep waiting requests in the database, so a restart doesn't strand them.
    pub(crate) fn save_pending(&self) {
        let map: HashMap<String, (Pending, ChatMessage)> = self.pending.lock().unwrap().clone();
        if let Ok(s) = serde_json::to_string(&map) {
            let _ = self.store().set_setting("pending", &s);
        }
    }

    /// At startup: bring back what can still be answered. Requests tied to a
    /// live agent process (an action it was waiting to run, a stuck turn) died
    /// with the old app, so those cards close as expired. Older cards without
    /// a saved request are rebuilt from their text where possible.
    pub(crate) fn restore_pending(&self) {
        // Read each card on its own, so one from an older version (a Council
        // or step handoff card) can't drop the rest.
        let saved: HashMap<String, Value> = self
            .store()
            .get_setting("pending")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut keep = HashMap::new();
        let expire = |mut m: ChatMessage, why: &str| {
            if let MessageKind::Permission { resolved, .. } = &mut m.kind {
                *resolved = Some(why.into());
            }
            self.record(&m);
        };
        for (id, v) in saved {
            match serde_json::from_value::<(Pending, ChatMessage)>(v.clone()) {
                Ok((Pending::Acp { .. } | Pending::Stuck { .. }, m)) => expire(m, "Expired: the app restarted, so that agent stopped"),
                Ok((p, m)) => {
                    keep.insert(id, (p, m));
                }
                Err(_) => {
                    if let Some(m) = v.get(1).and_then(|m| serde_json::from_value::<ChatMessage>(m.clone()).ok()) {
                        expire(m, "Expired: the app works differently now");
                    }
                }
            }
        }
        // Any other open card left over from an older version.
        for project in self.list_projects().unwrap_or_default() {
            for m in self.list_messages(project.id, 5000).unwrap_or_default() {
                if let MessageKind::Permission { request_id, resolved: None, .. } = &m.kind {
                    if !keep.contains_key(request_id) {
                        expire(m.clone(), "Expired: the app restarted");
                    }
                }
            }
        }
        *self.pending.lock().unwrap() = keep;
        self.save_pending();
    }

    /// Whether a moment stops for you in this project.
    pub(crate) fn stops(&self, project_id: Id, what: StepIn) -> bool {
        self.project(project_id).map(|p| what.stops(&p.settings)).unwrap_or(true)
    }

    /// An agent called the same tool `STUCK_REPEATS` times in one turn.
    pub(crate) fn flag_stuck(&self, agent: &Agent, what: &str) {
        let text = format!("Seems stuck: repeated \"{what}\" {} times this turn.", crate::hub::STUCK_REPEATS);
        if self.stops(agent.project_id, StepIn::Stuck) {
            self.ask(
                agent.project_id,
                Some(agent.id),
                StepIn::Stuck,
                text,
                vec![opt(STOP_TURN, "Stop this turn", "reject_once"), opt(LET_RUN, "Let it keep going", "allow_once")],
                None,
                Pending::Stuck { agent_id: agent.id },
            );
        } else {
            self.system(agent, text);
        }
    }

    /// Put a message in `to`'s chat and start their turn. Counts against
    /// `to`'s turn limit for this run. With `route_reply`, `to`'s reply goes
    /// back to `from` (an agent's report to the lead).
    /// `Err` says why it wasn't delivered.
    pub(crate) fn deliver(self: &Arc<Self>, from: &Agent, to: Agent, text: String, route_reply: bool) -> Result<(), String> {
        if let Ok(p) = self.project(to.project_id) {
            if !p.settings.run_active {
                self.system(&to, format!("Not delivered from {}: the run isn't going.", from.name));
                return Err("the run isn't going".into());
            }
            let mut turns = self.run_turns.lock().unwrap();
            let used = turns.entry(to.id).or_insert(0);
            if *used >= p.settings.turn_limit {
                drop(turns);
                self.board(
                    p.id,
                    format!("{} reached your limit on messages from other AIs in a run ({}), so it stopped. Raise that in ⚙ (Advanced, Stop an AI after) or start the run again.", to.name, p.settings.turn_limit),
                );
                return Err(format!("it reached the owner's limit on messages from other agents in a run ({})", p.settings.turn_limit));
            }
            *used += 1;
            if p.settings.rules.stop_near_limit {
                self.check_plan_limits(p.id);
            }
        }
        self.record(&ChatMessage::new(
            to.project_id,
            Some(to.id),
            MessageKind::FromAgent { from_agent_id: from.id, from_name: from.name.clone() },
            text.clone(),
        ));
        let label = if roles::is_lead(from) { format!("[From the lead, {}]", from.name) } else { format!("[Report from {}]", from.name) };
        let prompt = format!("{label}\n{text}");
        if from.config.role.id == WORKER && roles::is_lead(&to) && !route_reply {
            self.spawn_report(to, prompt);
        } else {
            self.spawn_turn(to, prompt, route_reply.then(|| from.clone()));
        }
        Ok(())
    }

    /// Check a split the lead sent: each part names a model the owner can use.
    pub(crate) fn parse_parts(&self, args: &Value) -> Result<Vec<Part>> {
        let list = args.get("parts").and_then(Value::as_array).ok_or_else(|| anyhow!("give parts: a list of parts"))?;
        if list.is_empty() {
            bail!("give at least one part");
        }
        let cat = self.model_catalog();
        let mut out = vec![];
        for (i, v) in list.iter().enumerate() {
            let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
            let (part, task, model) = (get("part"), get("task"), get("model"));
            if part.is_empty() || task.is_empty() || model.is_empty() {
                bail!("part {} needs a part title, a task and a model", i + 1);
            }
            if let Some(o) = self.find_other(&get("provider"), &model) {
                out.push(Part { part, task, provider: o.provider, model: o.model, effort: None, why: get("why") });
                continue;
            }
            let provider = parse_provider(&get("provider"), &model).map_err(|e| {
                let names: Vec<String> = self.other_ais().into_iter().map(|o| o.name).collect();
                if names.is_empty() { e } else { anyhow!("{e}; or provider \"added\" with one of: {}", names.join(", ")) }
            })?;
            crate::disconnect::require_on(&provider)?;
            // Only models the owner's CLIs offer.
            let model = match crate::models::kind_key(&provider).and_then(|k| cat.get(k)).filter(|l| !l.is_empty()) {
                Some(list) => {
                    let m = model.to_lowercase();
                    list.iter()
                        .find(|c| c.id.eq_ignore_ascii_case(&m))
                        .or_else(|| list.iter().find(|c| c.label.to_lowercase().split(" · ").next().is_some_and(|l| l == m || l.contains(&m) || m.contains(l))))
                        .or_else(|| list.iter().find(|c| c.id.to_lowercase().contains(&m)))
                        .map(|c| c.id.clone())
                        .ok_or_else(|| {
                            anyhow!(
                                "\"{model}\" isn't a model the owner can use on {}. Pick one of: {}",
                                providers::label(&provider),
                                list.iter().map(|c| c.id.clone()).collect::<Vec<_>>().join(", ")
                            )
                        })?
                }
                None => model,
            };
            let effort = Some(get("effort")).filter(|e| !e.is_empty());
            out.push(Part { part, task, provider, model, effort, why: get("why") });
        }
        Ok(out)
    }

    /// Give each part to its agent and start them all at once. A part with
    /// the same title as an earlier one goes to that part's agent (moved to
    /// the new model if the lead picked another). Returns the agents' names.
    pub(crate) fn start_parts(self: &Arc<Self>, lead: &Agent, parts: Vec<Part>) -> Result<String> {
        // One may have been disconnected while the plan waited for a yes.
        for part in &parts {
            crate::disconnect::require_on(&part.provider)?;
        }
        let p = self.project(lead.project_id)?;
        if !p.settings.run_active {
            self.set_run_active(p.id, true)?;
        }
        let vault = Vault::for_project(&p);
        let mut names = vec![];
        for part in parts {
            let team = self.list_agents(p.id)?;
            let existing = team
                .iter()
                .find(|a| a.config.role.id == WORKER && a.config.part.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(&part.part)))
                .cloned();
            let config = AgentConfig {
                provider: part.provider.clone(),
                model: Some(part.model.clone()).filter(|m| !m.is_empty()),
                effort: part.effort.clone(),
                chat_only: false,
                role: roles::preset(WORKER),
                trust: part_trust(&p.settings.rules, &part.provider),
                can_message_team: true,
                part: Some(part.part.clone()),
                why: Some(part.why.clone()).filter(|w| !w.is_empty()),
                standing_rules: existing.as_ref().map(|a| a.config.standing_rules.clone()).unwrap_or_default(),
            };
            let set_up = || -> Result<Agent> {
                Ok(match existing {
                    Some(a) if a.config.provider == config.provider && a.config.model == config.model && a.config.effort == config.effort
                        // Trust you set on a plan agent stays as you set it; an
                        // added AI follows the read-only rule.
                        && (!a.config.provider.is_added() || a.config.trust == config.trust) => a,
                    Some(a) => {
                        // Another model for the same part: a fresh session on it.
                        let name = self.unique_label(p.id, &config, Some(a.id))?;
                        self.store().update_agent(a.id, &name, &config)?;
                        self.move_agent_page(&a, &name);
                        self.stop_runtime_later(a.id);
                        self.agent(a.id)?
                    }
                    None => self.create_agent(p.id, String::new(), config)?,
                })
            };
            // One part that can't start doesn't take back the ones that did.
            let agent = match set_up() {
                Ok(a) => a,
                Err(e) => {
                    names.push(format!("{} [NOT started: {e:#}]", part.part));
                    continue;
                }
            };
            let page = vault.agent_page(&lead.name, &agent, &part.task).unwrap_or_default();
            let mut text = part.task.clone();
            if !page.is_empty() && !self.read_only(&agent) {
                text.push_str(&format!(
                    "\n\nYour page: {VAULT_DIR}/{page}. Record results, facts with sources and problems there (write_vault_note, kind agent), \
                     set its status to done when your part is finished, and end your turn with a short report to the lead."
                ));
            }
            let mut line = format!("{} ({})", agent.name, part.part);
            if let Err(why) = self.deliver(lead, agent, text, true) {
                line.push_str(&format!(" [NOT started: {why}]"));
            }
            names.push(line);
        }
        self.refresh_vault(p.id);
        self.emit(crate::hub::HubEvent::Changed { project_id: Some(p.id) });
        Ok(names.join(", "))
    }

    /// The lead's split: straight to the agents, or to you first when
    /// "Show me the plan first" is on (or a part breaks a team rule).
    pub(crate) fn split(self: &Arc<Self>, lead: &Agent, parts: Vec<Part>, check: Option<Part>) -> Result<String> {
        let mut p = self.project(lead.project_id)?;
        let flag = parts.iter().find_map(|x| check_part(&p.settings.rules, &x.provider, part_trust(&p.settings.rules, &x.provider)));
        let list = parts
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let name = self.other_name(&x.provider, Some(&x.model)).unwrap_or_else(|| providers::model_label(&x.provider, Some(&x.model)));
                let model = [name, x.effort.clone().unwrap_or_default()]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" · ");
                let why = if x.why.is_empty() { String::new() } else { format!("\n   Why: {}", x.why) };
                format!("{}. {} → {model}{why}", i + 1, x.part)
            })
            .collect::<Vec<_>>()
            .join("\n");
        // The final check is named here, so approving the plan approves it too.
        let why = check.as_ref().map(|c| c.why.clone()).filter(|w| !w.is_empty() && p.settings.owners_checker().is_none());
        // With your own pick on the card, the lead's isn't shown, so it isn't kept either.
        let check = match p.settings.owners_checker() {
            Some(_) => None,
            None => check.map(|c| ModelPick { provider: c.provider, model: c.model, effort: c.effort, chat_only: None }).or_else(|| p.settings.lead_checker().cloned()),
        };
        if check.is_some() {
            p.settings.planned_checker = check.clone();
        }
        let who = self.checker(&p.settings, &configs(&self.list_agents(p.id)?));
        let who = providers::agent_label(&AgentConfig { provider: who.provider, model: Some(who.model), effort: who.effort, ..lead.config.clone() });
        let list = format!("{list}\nFinal check → {who}{}", why.map(|w| format!("\n   Why: {w}")).unwrap_or_default());
        if flag.is_none() && !StepIn::Assign.stops(&p.settings) {
            self.board(p.id, format!("{} split the work:\n{list}", lead.name));
            self.plan_checker(p.id, check)?;
            let started = self.start_parts(lead, parts)?;
            return Ok(format!("Started: {started}. {REPORTS_COME}"));
        }
        let why = flag.clone();
        self.ask(
            p.id,
            Some(lead.id),
            StepIn::Assign,
            format!("Split the work like this?\n{list}"),
            vec![opt(APPROVE, "Approve", "allow_once"), opt(REJECT, "Change it", "reject_once")],
            flag,
            Pending::Split { lead: lead.clone(), parts, check },
        );
        Ok(match why {
            Some(rule) => format!("Sent to the owner because it breaks a team rule ({rule}). Nothing has started yet. End your turn now: the answer comes to you as a new message, never during this turn."),
            None => "Sent to the owner for approval. Nothing has started yet. End your turn now: the answer comes to you as a new message, never during this turn.".into(),
        })
    }

    /// The plan goes ahead: its final check model counts from now on.
    fn plan_checker(&self, project_id: Id, check: Option<ModelPick>) -> Result<()> {
        let mut p = self.project(project_id)?;
        if check.is_some() && p.settings.planned_checker != check {
            p.settings.planned_checker = check;
            self.store().update_project(p.id, &p.name, &p.settings)?;
        }
        Ok(())
    }

    /// Save the What and its success checklist, as the lead summed them up.
    /// During a run a changed What is recorded as a decision and every agent
    /// hears about it at its next turn.
    fn save_what(&self, lead: &Agent, what: &str, items: &[String]) -> Result<String> {
        let p = self.project(lead.project_id)?;
        let mut s = p.settings.clone();
        let old = s.goal.trim().to_owned();
        let what = what.trim();
        if !what.is_empty() {
            s.goal = what.to_owned();
        }
        if !items.is_empty() {
            s.done_criteria = items.iter().map(|t| DoneItem { text: t.clone(), checked: false }).collect();
        }
        self.store().update_project(p.id, &p.name, &s)?;
        let changed = !old.is_empty() && !what.is_empty() && old != what;
        if changed && (p.settings.run_active || p.settings.run_finished) {
            let note = Vault::for_project(&p).write_note(
                "decision",
                "The What changed",
                &lead.name,
                &format!("## Before\n\n{}\n\n## Now\n\n{}", quoted(&old), quoted(what)),
                Some("decided"),
                &[],
            )?;
            self.owner_update(p.id, Some(lead.id), format!("The What changed (decision note: {note}). Work toward the new one; the lead will tell you what changes for your part.\nNow:\n{what}"));
        }
        self.refresh_vault(p.id);
        self.emit(crate::hub::HubEvent::Changed { project_id: Some(p.id) });
        Ok(if changed { "Saved, and every agent hears about the change at its next turn. Tell each affected agent what changes for its part.".into() } else { "Saved. The owner sees it in the What card.".into() })
    }

    /// Pause the run when any plan limit passes 90%. Checked at most every
    /// five minutes, in the background (it asks each provider's CLI).
    fn check_plan_limits(self: &Arc<Self>, project_id: Id) {
        {
            let mut last = self.limits_checked.lock().unwrap();
            if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(300)) {
                return;
            }
            *last = Some(std::time::Instant::now());
        }
        let hub = self.clone();
        tokio::spawn(async move {
            // Only the plans this project's agents run on can pause it.
            let providers = hub.plan_providers(Some(project_id));
            if providers.is_empty() {
                return;
            }
            let Ok(limits) = tokio::task::spawn_blocking(move || crate::usage::plan_limits(&providers)).await else { return };
            let over: Vec<String> = limits
                .iter()
                .flat_map(|p| p.windows.iter().filter(|w| w.used_percent >= 90.0).map(move |w| format!("{} {} at {:.0}%", p.label, w.name, w.used_percent)))
                .collect();
            if over.is_empty() {
                return;
            }
            let _ = hub.set_run_active(project_id, false);
            hub.board(project_id, format!("Run paused: {}. Press Start run when you're ready to carry on, or turn off Pause near a plan limit in ⚙ (Advanced).", over.join(", ")));
        });
    }
    /// Answer something waiting on you. `option_id: None` cancels.
    pub async fn respond_permission(self: &Arc<Self>, request_id: &str, option_id: Option<String>) -> Result<()> {
        self.respond_permission_with(request_id, option_id, None).await
    }

    /// Answer a card, with an optional note from the owner (on the split card:
    /// what to change).
    pub async fn respond_permission_with(self: &Arc<Self>, request_id: &str, option_id: Option<String>, note: Option<String>) -> Result<()> {
        let note = note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        if matches!(self.pending.lock().unwrap().get(request_id), Some((Pending::Question { .. }, _))) {
            bail!("answer a question in words");
        }
        let pending_entry = self.pending.lock().unwrap().remove(request_id).ok_or(());
        let Ok((pending, mut message)) = pending_entry else {
            // Already answered somewhere else, or expired: just close the card.
            return if self.close_stale(request_id) { Ok(()) } else { Err(anyhow!("that request was already answered")) };
        };
        self.save_pending();
        match self.carry_out(&pending, &message, option_id.as_deref(), note).await {
            Ok(done) => {
                if option_id.as_deref() == Some(ALLOW_PROJECT) {
                    self.answer_allowed(message.project_id);
                }
                if let MessageKind::Permission { resolved, .. } = &mut message.kind {
                    *resolved = Some(done);
                }
                self.record(&message);
                Ok(())
            }
            Err(e) => {
                // It didn't go through, so the card stays yours to answer.
                self.pending.lock().unwrap().insert(request_id.to_owned(), (pending, message));
                self.save_pending();
                Err(e)
            }
        }
    }

    /// Do what the owner chose on a card; returns what the card then says.
    async fn carry_out(self: &Arc<Self>, pending: &Pending, message: &ChatMessage, chosen: Option<&str>, note: Option<String>) -> Result<String> {
        let label = |default: &str| -> String {
            if let MessageKind::Permission { options, .. } = &message.kind {
                if let Some(o) = options.iter().find(|o| Some(o.option_id.as_str()) == chosen) {
                    return o.name.clone();
                }
            }
            default.to_owned()
        };
        Ok(match pending.clone() {
            Pending::Acp { agent_id, rpc_id, actions } => {
                let rt = self.runtimes.lock().await.get(&agent_id).cloned();
                let Some(rt) = rt else { return Ok("Expired: the agent has stopped".into()) };
                let Runtime::Acp { conn, .. } = &rt.runtime else { bail!("not an ACP agent") };
                let once = match &message.kind {
                    MessageKind::Permission { options, .. } => options.iter().find(|o| o.kind == "allow_once").map(|o| o.option_id.clone()),
                    _ => None,
                };
                if chosen == Some(ALLOW_PROJECT) {
                    self.allow_in_project(message.project_id, &actions)?;
                }
                let pick = if chosen == Some(ALLOW_PROJECT) { once.as_deref() } else { chosen };
                let yes = match &message.kind {
                    MessageKind::Permission { options, .. } => options.iter().any(|o| Some(o.option_id.as_str()) == pick && o.kind.starts_with("allow")),
                    _ => false,
                };
                let no = (!yes).then_some("The owner said no to this. Don't try it another way; carry on without it, and say in your reply what you left undone.");
                conn.respond(rpc_id, Ok(crate::acp::permission_answer(pick, no)))?;
                label("Cancelled")
            }
            Pending::Listen { agent_id, files, question, marks } => {
                self.not_archived(message.project_id)?;
                let Ok(agent) = self.agent(agent_id) else { return Ok("Expired: that agent is gone".into()) };
                let to = self.reports_to(&agent);
                if !matches!(chosen, Some(APPROVE | ALLOW_PROJECT)) {
                    let msg = format!("The owner said no to sending {} to be listened to. Carry on without it, and say in your report what you couldn't check.", files.join(" and "));
                    self.spawn_turn(agent, msg, to);
                    return Ok("Not allowed".into());
                }
                if chosen == Some(ALLOW_PROJECT) {
                    self.allow_in_project(message.project_id, &[Action::SendAudio])?;
                }
                self.listen_later(agent, files, question, marks);
                label("Allowed")
            }
            Pending::Split { lead, parts, check } => {
                self.not_archived(lead.project_id)?;
                if chosen == Some(APPROVE) {
                    self.board(lead.project_id, "You approved the lead's split.");
                    self.plan_checker(lead.project_id, check)?;
                    let started = self.start_parts(&lead, parts)?;
                    let extra = note.as_deref().map(|n| format!("\nThe owner added: {n}")).unwrap_or_default();
                    self.spawn_turn(lead.clone(), format!("The owner approved your split. Started: {started}. {REPORTS_COME}{extra}"), None);
                    "Approved".into()
                } else {
                    let msg = match &note {
                        Some(n) => format!("The owner wants that split changed: {n}\nPropose a new split with split_work (it comes back to them for approval)."),
                        None => "The owner rejected that split. Ask them in the What chat what to change, or propose a different split.".to_owned(),
                    };
                    self.spawn_turn(lead.clone(), msg, None);
                    "Rejected".into()
                }
            }
            Pending::Notice => "Seen".into(),
            Pending::Stuck { agent_id } => {
                if chosen == Some(STOP_TURN) {
                    // Only this turn: a report waiting behind it isn't lost.
                    if self.has_more(agent_id) {
                        self.end_this_turn(agent_id).await;
                    } else {
                        self.cancel_turn(agent_id).await?;
                    }
                    "Stopped".into()
                } else {
                    "Left running".into()
                }
            }
            Pending::ModelUpgrade => {
                if chosen == Some("update") {
                    self.upgrade_now(message.project_id);
                    "Updated".into()
                } else {
                    "Not now".into()
                }
            }
            Pending::AboutMe { line } => {
                if chosen == Some(APPROVE) {
                    self.add_to_about_me(&line)?;
                    "Added".into()
                } else {
                    "Not added".into()
                }
            }
            Pending::Connectors { agent_id } => {
                self.not_archived(message.project_id)?;
                let agent = self.agent(agent_id).ok();
                if chosen == Some(APPROVE) {
                    let p = self.project(message.project_id)?;
                    let mut s = p.settings.clone();
                    s.account_connectors = true;
                    self.update_project(p.id, p.name.clone(), s)?;
                    self.board(p.id, "You turned on your Claude account's connectors for this project. You can turn them off in ⚙ (Advanced, Agents).");
                    if let Some(a) = agent {
                        // The connectors load when a session starts, so this
                        // agent's session restarts (once its turn ends, if
                        // it's working) and then carries on.
                        let next = "The owner turned on their Claude account's connectors for this project, and your session \
                                    restarted to load them. Check your page in the vault for where you were, then carry on."
                            .to_owned();
                        if self.is_busy(a.id) {
                            self.restart_after_turn.lock().unwrap().insert(a.id, next);
                        } else {
                            self.stop_agent(a.id).await;
                            let to = self.reports_to(&a);
                            self.spawn_turn(a, next, to);
                        }
                    }
                    "Allowed".into()
                } else {
                    if let Some(a) = agent {
                        let to = self.reports_to(&a);
                        self.spawn_turn(a, "The owner said not now to the account connectors. Carry on without them.".into(), to);
                    }
                    "Not now".into()
                }
            }
            Pending::Question { .. } => bail!("answer a question in words"),
        })
    }

    /// Let agents in this project do these without asking, from now on.
    fn allow_in_project(&self, project_id: Id, actions: &[Action]) -> Result<()> {
        let p = self.project(project_id)?;
        let mut s = p.settings.clone();
        let new: Vec<Action> = actions.iter().copied().filter(|a| !s.approvals.allowed.contains(a)).collect();
        if new.is_empty() {
            return Ok(());
        }
        s.approvals.allowed.extend(&new);
        self.update_project(p.id, p.name.clone(), s)?;
        let words: Vec<&str> = new.iter().map(|a| a.words()).collect();
        self.board(p.id, format!("You allowed this for the project: {}. Change it in ⚙ under When agents ask you.", words.join("; ")));
        Ok(())
    }

    /// Say yes to the other cards that wait for something now allowed.
    fn answer_allowed(self: &Arc<Self>, project_id: Id) {
        let Ok(p) = self.project(project_id) else { return };
        let yes = |a: &[Action]| !a.is_empty() && a.iter().all(|a| p.settings.allows(*a));
        let waiting: Vec<(String, String)> = self
            .pending
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, (_, m))| m.project_id == project_id)
            .filter(|(_, (w, _))| match w {
                Pending::Acp { actions, .. } => yes(actions),
                Pending::Listen { .. } => yes(&[Action::SendAudio]),
                _ => false,
            })
            .filter_map(|(id, (_, m))| match &m.kind {
                MessageKind::Permission { options, .. } => options.iter().find(|o| o.kind == "allow_once").map(|o| (id.clone(), o.option_id.clone())),
                _ => None,
            })
            .collect();
        for (id, once) in waiting {
            let hub = self.clone();
            let answer: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> = Box::pin(async move {
                let _ = hub.respond_permission(&id, Some(once)).await;
            });
            tokio::spawn(answer);
        }
    }

    /// Close the "send a sound file" cards of a run that's over.
    fn close_listen_cards(&self, project_id: Id) {
        self.close_cards_where(project_id, "Expired: that run is over", |w| matches!(w, Pending::Listen { .. }));
    }

    fn close_cards_where(&self, project_id: Id, why: &str, which: impl Fn(&Pending) -> bool) {
        let closed: Vec<ChatMessage> = {
            let mut pending = self.pending.lock().unwrap();
            let ids: Vec<String> =
                pending.iter().filter(|(_, (w, m))| m.project_id == project_id && which(w)).map(|(id, _)| id.clone()).collect();
            ids.iter().filter_map(|id| pending.remove(id)).map(|(_, m)| m).collect()
        };
        if closed.is_empty() {
            return;
        }
        self.save_pending();
        for mut m in closed {
            if let MessageKind::Permission { resolved, .. } = &mut m.kind {
                *resolved = Some(why.into());
            }
            self.record(&m);
        }
    }

    /// Answer an agent's question in words; the answer goes to its chat.
    pub async fn answer_question(self: &Arc<Self>, request_id: &str, text: String) -> Result<()> {
        // Before the card is taken: in an archived project it stays open.
        let asked_in = self.pending.lock().unwrap().get(request_id).map(|(_, m)| m.project_id);
        if let Some(id) = asked_in {
            self.not_archived(id)?;
        }
        let (pending, mut message) = self
            .pending
            .lock()
            .unwrap()
            .remove(request_id)
            .ok_or_else(|| anyhow!("that question was already answered"))?;
        let Pending::Question { agent_id } = pending else {
            self.pending.lock().unwrap().insert(request_id.to_owned(), (pending, message));
            bail!("that is not a question");
        };
        self.save_pending();
        if let MessageKind::Permission { resolved, .. } = &mut message.kind {
            *resolved = Some("Answered".into());
        }
        self.record(&message);
        // The owner's answer is a decision: saved in the vault, and every
        // other agent on the project hears it at its next turn.
        if let Ok(asker) = self.agent(agent_id) {
            if let Ok(p) = self.project(asker.project_id) {
                let q: String = message.text.chars().take(70).collect();
                let note = Vault::for_project(&p)
                    .write_note(
                        "decision",
                        &format!("Owner's answer: {}", q.trim()),
                        "Owner",
                        &format!("## Question (from {})\n\n{}\n\n## The owner's answer\n\n{}", asker.name, quoted(&message.text), quoted(&text)),
                        Some("decided"),
                        &[("from", &crate::notes::agent_page_path(&asker.name))],
                    )
                    .unwrap_or_default();
                self.refresh_vault(p.id);
                self.owner_update(
                    p.id,
                    Some(agent_id),
                    format!("The owner answered {}'s question (decision note: {note}).\nQuestion: {}\nAnswer: {text}", asker.name, message.text),
                );
            }
        }
        self.send_user_message(agent_id, text).await
    }

    /// You message an agent from its column (or the lead in the What). The
    /// lead gets a copy of what you tell its agents, so its picture of the
    /// work stays right.
    pub async fn owner_direct_message(self: &Arc<Self>, agent_id: Id, text: String) -> Result<()> {
        let a = self.agent(agent_id)?;
        self.not_archived(a.project_id)?;
        if !roles::is_lead(&a) {
            if let (Ok(p), Ok(team)) = (self.project(a.project_id), self.list_agents(a.project_id)) {
                if let Ok(lead) = self.lead_of(&p, &team) {
                    self.owner_update_to(a.project_id, lead.id, format!("The owner messaged {} directly:\n{text}", a.name));
                }
            }
        } else {
            self.record(&ChatMessage::new(a.project_id, Some(a.id), MessageKind::User, text.clone()));
            self.spawn_chat(a, text);
            return Ok(());
        }
        self.send_user_message(agent_id, text).await
    }

    // ------------------------------------------------------------------- runs

    /// The lead's agent, made from the lead you picked, and kept in step with
    /// it. Projects from before the lead picker keep their old lead (the
    /// pick follows that agent's model).
    pub async fn sync_lead(self: &Arc<Self>, project_id: Id) -> Result<Agent> {
        let p = self.project(project_id)?;
        let mut s = p.settings.clone();
        let team = self.list_agents(project_id)?;
        let current = s.lead_agent_id.and_then(|id| team.iter().find(|a| a.id == id)).cloned();
        let want = |pick: &ModelPick, old: Option<&AgentConfig>| AgentConfig {
            provider: pick.provider.clone(),
            model: Some(pick.model.clone()),
            effort: pick.effort.clone(),
            chat_only: false,
            role: roles::preset(LEAD),
            trust: TrustLevel::High,
            can_message_team: true,
            part: None,
            why: None,
            standing_rules: old.map(|c| c.standing_rules.clone()).unwrap_or_default(),
        };
        let lead = match current {
            Some(a) if a.config.role.id != LEAD => {
                // An older project: its lead becomes the lead, on its own model.
                s.lead = ModelPick { provider: a.config.provider.clone(), model: a.config.model.clone().unwrap_or_default(), effort: a.config.effort.clone(), chat_only: None };
                let cfg = want(&s.lead, Some(&a.config));
                self.update_agent(a.id, String::new(), cfg).await?
            }
            Some(a) => {
                let cfg = want(&s.lead, Some(&a.config));
                if cfg.provider != a.config.provider || cfg.model != a.config.model || cfg.effort != a.config.effort {
                    self.update_agent(a.id, String::new(), cfg).await?
                } else {
                    a
                }
            }
            None => {
                let a = self.create_agent(project_id, String::new(), want(&s.lead, None))?;
                s.lead_agent_id = Some(a.id);
                a
            }
        };
        if s != p.settings {
            self.store().update_project(p.id, &p.name, &s)?;
            self.emit(crate::hub::HubEvent::Changed { project_id: Some(p.id) });
        }
        Ok(lead)
    }

    pub(crate) fn lead_of(&self, p: &Project, team: &[Agent]) -> Result<Agent> {
        p.settings
            .lead_agent_id
            .and_then(|id| team.iter().find(|a| a.id == id))
            .or_else(|| team.iter().find(|a| roles::is_lead(a)))
            .cloned()
            .ok_or_else(|| anyhow!("pick a lead first"))
    }

    /// Start a run: the lead gets the brief, splits the work and gives each
    /// part to its own agent. Pressing it again after a pause carries on.
    pub async fn start_run(self: &Arc<Self>, project_id: Id) -> Result<()> {
        self.not_archived(project_id)?;
        self.require_folder(project_id)?;
        // Between runs: move agents to the newest version of their model.
        if self.auto_upgrade_models() {
            self.upgrade_now(project_id);
        }
        let s = self.project(project_id)?.settings;
        crate::disconnect::require_on(&s.lead.provider).map_err(|e| anyhow!("The lead can't start: {e}"))?;
        if let Some(c) = s.owners_checker() {
            crate::disconnect::require_on(&c.provider).map_err(|e| anyhow!("The final check you picked in ⚙ (Advanced) can't run: {e}"))?;
        }
        let lead = self.sync_lead(project_id).await?;
        let p = self.project(project_id)?;
        let _ = std::fs::create_dir_all(std::path::Path::new(&p.folder).join(crate::results::OUTPUT_DIR));
        let talked = self.list_messages(project_id, 2000)?.iter().any(|m| m.agent_id == Some(lead.id) && m.kind == MessageKind::User);
        if p.settings.goal.trim().is_empty() && !talked {
            bail!("tell the lead what you want in the What first");
        }
        // From here to the lead's turn nothing waits, so a second press finds
        // the lead at work and does nothing.
        let _one = self.run_start.lock().unwrap_or_else(|e| e.into_inner());
        if self.project(project_id)?.settings.run_active && self.is_busy(lead.id) {
            return Ok(());
        }
        let plan_waits = self.pending.lock().unwrap().values().any(|(w, m)| m.project_id == project_id && matches!(w, Pending::Split { .. }));
        if plan_waits && self.project(project_id)?.settings.run_active {
            bail!("the lead's plan is waiting for your answer: approve it or ask for changes first");
        }
        // A plan from before this run: the lead makes a new one, and
        // approving both would give the work out twice.
        self.close_cards_where(project_id, "Expired: you started the run again", |w| matches!(w, Pending::Split { .. }));
        let team = self.list_agents(project_id)?;
        let resume = team.iter().any(|a| a.config.role.id == WORKER) && !p.settings.run_finished;
        self.set_run_active(project_id, true)?;
        {
            let mut turns = self.run_turns.lock().unwrap();
            for a in &team {
                turns.remove(&a.id);
            }
        }
        let mut msg = format!("[The owner pressed Start run]\n{}", self.brief_text(&p, &team));
        msg.push_str(if resume {
            "\nThe run is starting again. Agents from earlier keep their part (list_team, and their pages in the vault): check where \
             each part stands, then carry on, giving new or changed parts with split_work."
        } else {
            "\nNow: if the What and its success checklist aren't saved yet, save them with set_what. Then follow the Model research \
             line above, read Model scores (read_vault with path \"Model scores.md\"), split the work into separate parts that can run at the same time, and give \
             them out with ONE split_work call, picking for each part the model with the best current scores for that kind of work \
             and citing them in its why, and for final_check the best model to check the result. If the owner attached a benchmark screenshot or post, check it on its source page first and \
             record what you confirmed with add_model_score. If the work needs one of the owner's Claude account connectors (such as \
             Google Drive), which are off by default, ask with request_connectors. When every checklist item is met, call finish_run."
        });
        if p.settings.goal.trim().is_empty() {
            msg.push_str("\nIf your chat doesn't say what the owner wants either (say, they only asked about the app), ask them with ask_owner and split nothing until they answer.");
        }
        // Said in the chat: the first look at the models takes minutes, and
        // without a word the app would seem stuck.
        let started = if self.research_status().needed {
            "You started the run. First the lead checks which models are best for this. It takes a few minutes and happens about once a week."
        } else {
            "You started the run. The lead is splitting the work."
        };
        msg.push_str(&format!("\n{}\n{}", self.research_brief(), self.others_brief(&p)));
        self.board(project_id, if resume { "Run started again." } else { "Run started." });
        self.record(&ChatMessage::new(project_id, Some(lead.id), MessageKind::System, started));
        self.spawn_turn(lead, msg, None);
        Ok(())
    }

    pub(crate) fn set_run_active(&self, project_id: Id, on: bool) -> Result<()> {
        let mut p = self.project(project_id)?;
        p.settings.run_active = on;
        if on {
            crate::disconnect::require_on(&p.settings.lead.provider).map_err(|e| anyhow!("The lead can't start: {e}"))?;
            p.settings.run_finished = false;
        }
        self.store().update_project(p.id, &p.name, &p.settings)?;
        self.emit(crate::hub::HubEvent::Changed { project_id: Some(project_id) });
        Ok(())
    }

    /// You edited the What yourself (rather than telling the lead). Saved,
    /// and during or after a run the lead is told so it updates the parts.
    pub async fn change_goal(self: &Arc<Self>, project_id: Id, goal: String) -> Result<()> {
        self.not_archived(project_id)?;
        let goal = goal.trim().to_owned();
        if goal.is_empty() {
            bail!("the What can't be empty");
        }
        let p = self.project(project_id)?;
        let old = p.settings.goal.trim().to_owned();
        if old == goal {
            return Ok(());
        }
        let lead = self.sync_lead(project_id).await?;
        let mut s = p.settings.clone();
        s.goal = goal.clone();
        self.store().update_project(p.id, &p.name, &s)?;
        self.refresh_vault(project_id);
        self.emit(crate::hub::HubEvent::Changed { project_id: Some(project_id) });
        if !p.settings.run_active && !p.settings.run_finished {
            return Ok(());
        }
        // Saved all the same; Start run says what's wrong.
        if crate::disconnect::require_on(&p.settings.lead.provider).is_err() {
            return Ok(());
        }
        let note = Vault::for_project(&p).write_note(
            "decision",
            "The owner changed the What",
            "Owner",
            &format!("## Before\n\n{}\n\n## Now\n\n{}", quoted(&old), quoted(&goal)),
            Some("decided"),
            &[],
        )?;
        self.refresh_vault(project_id);
        self.owner_update(project_id, Some(lead.id), format!("The owner changed the What (decision note: {note}). The lead will tell you what changes for your part.\nNow:\n{goal}"));
        if !p.settings.run_active {
            self.set_run_active(project_id, true)?;
        }
        // ui/src/edits.ts knows this message by its first words.
        let msg = format!(
            "The owner changed the What (decision note: {note}).\n\nBefore:\n{old}\n\nNow:\n{goal}\n\nUpdate the success checklist with set_what, \
             tell each affected agent what changes for its part (message_agent), give any new parts with split_work, then carry on."
        );
        self.record(&ChatMessage::new(project_id, Some(lead.id), MessageKind::User, msg.clone()));
        self.spawn_turn(lead, msg, None);
        Ok(())
    }

    /// Stop a run: cancels running turns; no more deliveries.
    pub async fn stop_run(&self, project_id: Id) -> Result<()> {
        self.stop_run_saying(project_id, "Run stopped by you.".into()).await
    }

    /// A plan waiting for the owner's yes uses this AI.
    pub(crate) fn plan_uses(&self, project_id: Id, kind: &str) -> bool {
        let on = |p: &Provider| crate::models::kind_key(p) == Some(kind);
        self.pending.lock().unwrap().values().any(|(w, m)| {
            m.project_id == project_id && matches!(w, Pending::Split { parts, check, .. } if parts.iter().map(|x| &x.provider).chain(check.iter().map(|c| &c.provider)).any(on))
        })
    }

    pub(crate) async fn stop_run_saying(&self, project_id: Id, why: String) -> Result<()> {
        self.set_run_active(project_id, false)?;
        for a in self.list_agents(project_id)? {
            let _ = self.cancel_turn(a.id).await;
        }
        self.close_listen_cards(project_id);
        self.board(project_id, why);
        self.clear_scratch(project_id);
        if self.project(project_id)?.settings.clean_on_stop {
            let _ = self.clean_build_files(project_id);
        }
        Ok(())
    }

    /// The What, checklist, files, rules and team, as text for the lead and
    /// the final check.
    pub(crate) fn brief_text(&self, p: &Project, team: &[Agent]) -> String {
        let s = &p.settings;
        let what = if s.goal.trim().is_empty() { "(not saved yet: see your chat with the owner)" } else { s.goal.trim() };
        let mut out = format!("Project: {}\nWhat the owner wants:\n{what}\n", p.name);
        let files = crate::vault::Vault::for_project(p).attachments();
        if !files.is_empty() {
            out.push_str(&format!(
                "Files attached to the What (in {}/{}/; open them, images included): {}\n",
                crate::vault::VAULT_DIR,
                crate::vault::ATTACH_DIR,
                files.join(", ")
            ));
        }
        if !s.ruled_out.is_empty() {
            out.push_str(&format!("AIs the owner said not to use, {}. Keep to that until they say otherwise (then save it with owner_ai_choices).\n", s.ruled_out.join(", ")));
        }
        if !s.done_criteria.is_empty() {
            out.push_str("Success looks like:\n");
            for d in &s.done_criteria {
                out.push_str(&format!("- [{}] {}\n", if d.checked { "x" } else { " " }, d.text));
            }
        }
        out.push_str(&format!("Folder access:\n{}", self.folder_access_text(p.id)));
        out.push_str("Team rules:\n");
        for r in s.rules.lines(&s.allowed()) {
            out.push_str(&format!("- {r}\n"));
        }
        let workers: Vec<String> = team
            .iter()
            .filter(|a| a.config.role.id == WORKER)
            .map(|a| format!("- {}: {} ({})", a.name, a.config.part.clone().unwrap_or_default(), providers::label(&a.config.provider)))
            .collect();
        if !workers.is_empty() {
            out.push_str(&format!("Agents so far:\n{}\n", workers.join("\n")));
        }
        out.push_str(&format!(
            "Message limit: each agent may get {} messages from other agents this run (the owner's \"Stop an AI after\" setting).\nShared vault: {VAULT_DIR}/ in the project folder. Read {VAULT_DIR}/Index.md first (read_vault).\n",
            s.turn_limit
        ));
        out.push_str(&format!(
            "Model scores: {VAULT_DIR}/{} has today's benchmark scores and what each model is best at, for the models the owner can use. \
             Read it before you split the work or choose a model, and trust it over what you remember from training.\n",
            crate::scores::NOTE
        ));
        out
    }

    /// The lead says the work is done: a final check (see [`Hub::checker`])
    /// reads it against the What and flags issues for you. It never
    /// fixes anything or sends work back. `ruled_out`: the AIs you told the
    /// lead not to use.
    pub(crate) fn finish(self: &Arc<Self>, lead: &Agent, summary: String, ruled_out: Vec<String>) -> Result<String> {
        let mut p = self.project(lead.project_id)?;
        let team = self.list_agents(p.id)?;
        if team.iter().any(|a| self.checking(a.id)) {
            bail!("the final check is already running; you're done unless the owner asks for more");
        }
        let working = self.still_working(&team);
        if !working.is_empty() {
            bail!("still working: {}. End your turn and wait: each report comes to you, and you can finish after the last one.", working.join(", "));
        }
        if self.has_waiting(lead.id) {
            bail!("a report or message is waiting for you. End your turn: it comes next, and you can finish after reading it.");
        }
        if p.settings.ruled_out != ruled_out {
            p.settings.ruled_out = ruled_out;
            self.store().update_project(p.id, &p.name, &p.settings)?;
        }
        let pick = self.checker(&p.settings, &configs(&team));
        let because = match p.settings.final_checker.as_ref().or(p.settings.planned_checker.as_ref()) {
            Some(c) if c.provider != pick.provider => format!(" You told the lead not to use {}.", providers::label(&c.provider)),
            _ => String::new(),
        };
        let cfg = AgentConfig {
            provider: pick.provider.clone(),
            model: Some(pick.model.clone()),
            effort: pick.effort.clone(),
            chat_only: false,
            role: roles::preset(FINAL_CHECK),
            trust: TrustLevel::High,
            can_message_team: true,
            part: Some("Final check".into()),
            why: None,
            standing_rules: vec![],
        };
        let check = match team.iter().find(|a| a.config.role.id == FINAL_CHECK) {
            Some(a) if a.config.provider == cfg.provider && a.config.model == cfg.model && a.config.effort == cfg.effort => a.clone(),
            Some(a) => {
                let name = self.unique_label(p.id, &cfg, Some(a.id))?;
                self.store().update_agent(a.id, &name, &cfg)?;
                self.move_agent_page(a, &name);
                self.stop_runtime_later(a.id);
                self.agent(a.id)?
            }
            None => self.create_agent(p.id, String::new(), cfg)?,
        };
        self.board(p.id, format!("{} says the work is done. {} is doing the final check.{because}", lead.name, check.name));
        let prompt = format!(
            "{}\nThe lead's summary of what was done:\n{summary}\n\n\
             Do the final check. Read the agents' pages in the vault (Index.md links them) and look at the results themselves \
             (output/ and the files they name). Check them against the What and each success checklist item. If the \
             owner asked for a number of agents, count only the ones the lead gave a part to, not the lead or yourself. \
             The app's own pages in team-vault/ and its project report in output/ are never extra work. Then reply with \
             only a Markdown list of the issues you found, most important first, each as: **High/Medium/Low**: what's wrong, \
             where, and why it matters to the owner. Say which checklist items are met and which are not. If you find no \
             issues, say \"No issues found.\" Don't fix anything, change any file or ask anyone to redo work: you only flag.",
            self.brief_text(&p, &team)
        );
        self.record(&ChatMessage::new(p.id, Some(check.id), MessageKind::System, "The lead finished; final check started."));
        self.spawn_check(check, prompt);
        Ok("The final check is running. It flags issues for the owner and doesn't send work back, so you're done unless the owner asks for more.".into())
    }

    /// The final check's model: your own pick, else the one the lead chose in
    /// its plan (which you approved, if you see the plan first), else the
    /// lead's. An AI you ruled out is never taken while there's another.
    pub(crate) fn checker(&self, s: &ProjectSettings, team: &[AgentConfig]) -> ModelPick {
        s.owners_checker().or_else(|| s.lead_checker()).cloned().unwrap_or_else(|| self.lead_or_team(s, team))
    }

    /// A model for the final check or the report, read like a part's: only
    /// ones the owner can use, and not an added AI (they only chat or read).
    fn parse_check(&self, v: &Value, s: &ProjectSettings) -> Result<Part> {
        let mut part = v.clone();
        let Some(o) = part.as_object_mut() else { bail!("give a model, an effort and a why") };
        o.insert("part".into(), "Final check".into());
        o.insert("task".into(), "Final check".into());
        let part = self.parse_parts(&json!({ "parts": [part] }))?.remove(0);
        if crate::models::kind_key(&part.provider).is_none() || s.is_ruled_out(&part.provider) {
            bail!("{} can't do that. It takes a Claude, Codex, Antigravity or Grok model the owner hasn't ruled out", part.model);
        }
        Ok(part)
    }

    /// The report's model: the lead's, unless you told the lead otherwise.
    pub(crate) fn report_model(&self, s: &ProjectSettings, team: &[AgentConfig]) -> ModelPick {
        s.reporter.clone().filter(|m| !s.is_ruled_out(&m.provider)).unwrap_or_else(|| self.lead_or_team(s, team))
    }

    /// The lead's model, or with its AI ruled out, another one on the team.
    fn lead_or_team(&self, s: &ProjectSettings, team: &[AgentConfig]) -> ModelPick {
        if !s.is_ruled_out(&s.lead.provider) {
            return s.lead.clone();
        }
        const EFFORT: [&str; 7] = ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"];
        team.iter()
            // Added AIs only chat or only read: they can't do the check.
            .filter(|c| c.role.id == WORKER && crate::models::kind_key(&c.provider).is_some() && !s.is_ruled_out(&c.provider))
            // Several: the one that thinks hardest, the first of those.
            .min_by_key(|c| std::cmp::Reverse(EFFORT.iter().position(|e| Some(*e) == c.effort.as_deref())))
            .map(|c| ModelPick { provider: c.provider.clone(), model: c.model.clone().unwrap_or_default(), effort: c.effort.clone(), chat_only: None })
            .unwrap_or_else(|| s.lead.clone())
    }

    /// Agents still on work the lead gave them, by name and part.
    fn still_working(&self, team: &[Agent]) -> Vec<String> {
        team.iter()
            .filter(|a| a.config.role.id == WORKER && self.owes_report(a.id))
            .map(|a| format!("{} ({})", a.name, a.config.part.clone().unwrap_or_default()))
            .collect()
    }

    /// The final check replied: save what it flagged, finish the run and
    /// write the report.
    pub(crate) fn final_check_done(self: &Arc<Self>, check: &Agent, reply: Option<String>) {
        let Ok(p) = self.project(check.project_id) else { return };
        let text = reply.filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "The final check gave no answer.".into());
        let v = Vault::for_project(&p);
        let _ = v.ensure();
        let _ = std::fs::write(
            v.root().join(crate::vault::FINAL_CHECK),
            format!("---\ntype: final-check\nupdated: {}\nby: {}\n---\n\n# Final check\n\nBack to [[Index]]\n\n{}\n", chrono::Utc::now().format("%Y-%m-%d %H:%M UTC"), check.name, text.trim()),
        );
        // The lead gave out more work during the check: that comes first.
        let team = self.list_agents(p.id).unwrap_or_default();
        let working = self.still_working(&team);
        if !working.is_empty() && p.settings.run_active {
            self.refresh_vault(p.id);
            self.board(p.id, format!("The final check is in (Final check in Notes), but the run goes on: still working: {}.", working.join(", ")));
            if let Ok(lead) = self.lead_of(&p, &team) {
                let note = format!(
                    "(The final check is in, but these agents got new work since: {}. When their reports are in, call finish_run again so the new work is checked too.)",
                    working.join(", ")
                );
                let _ = self.deliver(check, lead, note, false);
            }
            return;
        }
        let mut s = p.settings.clone();
        s.run_active = false;
        s.run_finished = true;
        // The next plan names its own.
        s.planned_checker = None;
        if check_summary(&text) == NO_ISSUES {
            s.done_criteria.iter_mut().for_each(|d| d.checked = true);
        }
        let _ = self.store().update_project(p.id, &p.name, &s);
        self.close_listen_cards(p.id);
        self.clear_scratch(p.id);
        self.refresh_vault(p.id);
        self.board(p.id, format!("The run is finished. {}", check_summary(&text)));
        self.emit(crate::hub::HubEvent::Changed { project_id: Some(p.id) });
        {
            let mut writing = self.reporting.lock().unwrap();
            if writing.contains(&p.id) {
                return;
            }
            writing.push(p.id);
        }
        let hub = self.clone();
        let pid = p.id;
        tokio::spawn(async move {
            if let Err(e) = hub.write_report(pid).await {
                hub.board(pid, format!("Couldn't write the project report: {e:#}. Try Write now (or Rewrite) next to the report in Results."));
            }
            hub.reporting.lock().unwrap().retain(|i| *i != pid);
        });
    }
    // --------------------------------------------------------------- team bus

    /// Handle a tool call an agent made through the `hub-bus` MCP server.
    pub async fn bus_call(self: &Arc<Self>, agent_id: Id, tool: &str, args: Value) -> Result<String> {
        let me = self.agent(agent_id)?;
        if !self.team_enabled(&me) {
            bail!("this agent can't use the Exarca Agents tools");
        }
        if !crate::bus::allowed(&me.config.role.id, tool) {
            bail!("{tool} is for the lead only; report to the lead in your reply instead");
        }
        if matches!(tool, "split_work" | "message_agent" | "finish_run" | "set_what") && self.guide_turns.lock().unwrap().contains(&me.id) {
            // Saving a first What changes no run.
            let s = self.project(me.project_id)?.settings;
            if tool != "set_what" || s.run_active || s.run_finished {
                bail!(
                    "not done: the owner asked about the app, and answering must not start or change a run. Answer them. If they also want \
                     work done, ask them to {}",
                    if s.run_active { "send you that in a message of its own" } else { "press Start run" }
                );
            }
        }
        let team = self.list_agents(me.project_id)?;
        let arg = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
        let list_of = |k: &str| -> Vec<String> {
            match args.get(k) {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
                Some(Value::String(s)) => s.lines().map(|l| l.trim().trim_start_matches("- ").to_owned()).filter(|s| !s.is_empty()).collect(),
                _ => vec![],
            }
        };
        let find = |name: &str| -> Result<Agent> {
            team.iter()
                .find(|a| a.id != me.id && (a.name.eq_ignore_ascii_case(name) || a.id.to_string() == name || a.config.part.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(name))))
                .cloned()
                .ok_or_else(|| anyhow!("no agent named \"{name}\"; call list_team"))
        };
        match tool {
            "list_team" => {
                let lines: Vec<String> = team
                    .iter()
                    .filter(|a| a.id != me.id && a.config.role.id != FINAL_CHECK)
                    .map(|a| {
                        let busy = if self.is_busy(a.id) { "working" } else { "idle" };
                        format!("- {}: {} ({}, {busy})", a.name, a.config.part.clone().unwrap_or_else(|| a.config.role.name.clone()), providers::label(&a.config.provider))
                    })
                    .collect();
                if lines.is_empty() {
                    return Ok("No agents yet. Give out parts with split_work.".into());
                }
                let next = if self.has_waiting(me.id) {
                    "A report or message is waiting for you. End your turn now: it comes next."
                } else if !self.still_working(&team).is_empty() {
                    REPORTS_COME
                } else {
                    ""
                };
                Ok(format!("{}\n{next}", lines.join("\n")).trim_end().to_owned())
            }
            "app_guide" => self.app_guide(&me),
            "split_work" => {
                self.need_research()?;
                let parts = self.parse_parts(&args)?;
                let s = self.project(me.project_id)?.settings;
                if let Some(x) = parts.iter().find(|x| s.is_ruled_out(&x.provider)) {
                    bail!("nothing was split: the owner told you not to use {}. Pick another AI for \"{}\", or if they changed their mind, save that with owner_ai_choices first", providers::label(&x.provider), x.part);
                }
                let check = match args.get("final_check").filter(|v| !v.is_null()) {
                    Some(c) if ["model", "effort", "why"].iter().any(|k| c.get(k).and_then(Value::as_str).unwrap_or_default().trim().is_empty()) => {
                        bail!("nothing was split: final_check needs a model, an effort and a why")
                    }
                    Some(c) => Some(self.parse_check(c, &s).map_err(|e| anyhow!("nothing was split: final_check: {e}"))?),
                    None if s.owners_checker().is_none() && s.lead_checker().is_none() => bail!(
                        "nothing was split: add final_check, the best of the owner's models to check this work (model, effort and why), from any provider"
                    ),
                    None => None,
                };
                self.split(&me, parts, check)
            }
            "message_agent" => {
                let text = arg("text");
                if text.is_empty() {
                    bail!("text is empty");
                }
                let target = find(&arg("to"))?;
                if !self.project(me.project_id)?.settings.run_active {
                    bail!("the run isn't going; the owner starts it with Start run");
                }
                if self.project(me.project_id)?.settings.is_ruled_out(&target.config.provider) {
                    bail!("not sent: the owner told you not to use {}. Give \"{}\" to another AI with split_work, under the same title", providers::label(&target.config.provider), target.config.part.clone().unwrap_or_default());
                }
                let name = target.name.clone();
                Ok(match self.deliver(&me, target, text, true) {
                    Ok(()) => format!("Sent to {name}. {REPORTS_COME}"),
                    Err(why) => format!("NOT sent to {name}: {why}. No report will come."),
                })
            }
            "set_what" => {
                let (what, items) = (arg("what"), list_of("checklist"));
                if what.is_empty() && items.is_empty() {
                    bail!("give the What, the checklist, or both");
                }
                self.save_what(&me, &what, &items)
            }
            "owner_ai_choices" => {
                let mut p = self.project(me.project_id)?;
                let mut said = vec![];
                if let Some(out) = ruled_out(&args)? {
                    let names: Vec<&str> = out.iter().filter_map(|k| crate::connect::provider(k)).map(|p| providers::label(&p)).collect();
                    said.push(if names.is_empty() { "no AI is ruled out".into() } else { format!("not used: {}", names.join(", ")) });
                    p.settings.ruled_out = out;
                }
                for (key, job) in [("final_check", "the final check"), ("report", "the project report")] {
                    let model = arg(key);
                    if model.is_empty() {
                        continue;
                    }
                    let pick = if model.eq_ignore_ascii_case("default") {
                        None
                    } else {
                        let part = self.parse_check(&json!({ "model": model, "effort": arg("effort") }), &p.settings)?;
                        Some(ModelPick { provider: part.provider, model: part.model, effort: part.effort, chat_only: None })
                    };
                    said.push(match &pick {
                        Some(m) => format!("{job}: {}", providers::model_label(&m.provider, Some(&m.model))),
                        None => format!("{job}: the usual"),
                    });
                    *(if key == "report" { &mut p.settings.reporter } else { &mut p.settings.final_checker }) = pick;
                }
                if said.is_empty() {
                    bail!("give ruled_out, final_check or report");
                }
                self.store().update_project(p.id, &p.name, &p.settings)?;
                self.board(p.id, format!("As you told the lead, {}.", said.join("; ")));
                // A plan still waiting names models from before this.
                self.close_cards_where(p.id, "Expired: you changed which AIs to use", |w| matches!(w, Pending::Split { .. }));
                self.emit(crate::hub::HubEvent::Changed { project_id: Some(p.id) });
                Ok("Saved. A plan that was waiting for the owner has expired: send it again with split_work. If an agent runs on an AI that's ruled out now, give its part to another one with split_work, under the same title.".into())
            }
            "finish_run" => {
                if !self.project(me.project_id)?.settings.run_active {
                    bail!("there's no run going to finish");
                }
                let Some(ruled_out) = ruled_out(&args)? else {
                    bail!("not finished: add ruled_out, the AIs the owner told you not to use (claude, codex, antigravity, grok), or [] if they set no limit. The final check keeps to it");
                };
                // It can add to what's saved; only owner_ai_choices lifts it.
                let mut all = self.project(me.project_id)?.settings.ruled_out;
                all.extend(ruled_out.into_iter().filter(|r| !all.contains(r)).collect::<Vec<_>>());
                self.finish(&me, arg("summary"), all)
            }
            "listen_to_audio" => {
                let files: Vec<String> = args
                    .get("files")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default();
                let question = arg("question");
                // Refused files are refused now, not after the owner said yes.
                let marks = crate::listen::marks(&self.audio_files(&me, &files)?);
                if self.project(me.project_id)?.settings.allows(Action::SendAudio) {
                    return self.listen(&me, files, question).await;
                }
                let asked = self.pending.lock().unwrap().values().any(|(w, _)| matches!(w, Pending::Listen { agent_id, files: f, .. } if *agent_id == me.id && *f == files));
                if asked {
                    bail!("the owner hasn't answered yet about sending that; carry on with other work, you'll hear back");
                }
                self.ask(
                    me.project_id,
                    Some(me.id),
                    StepIn::Risky,
                    format!(
                        "Wants to send {} to {}, so its model can listen.\nWhat it will ask: {}",
                        files.join(" and "),
                        crate::listen::goes_to(&me.config.provider),
                        if question.is_empty() { "(nothing given)" } else { &question }
                    ),
                    with_project_choice(vec![opt(APPROVE, "Allow once", "allow_once"), opt(REJECT, "Don't allow", "reject_once")], &[Action::SendAudio]),
                    None,
                    Pending::Listen { agent_id: me.id, files, question, marks },
                );
                Ok("Asked the owner first, because this sends the sound off their computer. Carry on with other work or end your turn, and say \
                    in your report that this is waiting; if they agree, what the model heard comes to you as a message."
                    .into())
            }
            "suggest_about_me" => {
                let line = arg("line");
                if line.is_empty() {
                    bail!("line is empty");
                }
                let why = arg("why");
                let text = if why.is_empty() {
                    format!("Add to your About me note: \"{line}\"")
                } else {
                    format!("Add to your About me note: \"{line}\"\nWhy: {why}")
                };
                self.ask(
                    me.project_id,
                    Some(me.id),
                    StepIn::Suggestion,
                    text,
                    vec![opt(APPROVE, "Add it", "allow_once"), opt(REJECT, "Don't add", "reject_once")],
                    None,
                    Pending::AboutMe { line },
                );
                Ok("Suggested. The owner decides; carry on meanwhile.".into())
            }
            "request_connectors" => {
                let p = self.project(me.project_id)?;
                if p.settings.account_connectors {
                    return Ok("The owner's Claude account connectors are already on for this project. Claude agents get them when their session starts.".into());
                }
                if !matches!(me.config.provider, Provider::ClaudeCode) {
                    bail!("only Claude agents can use the owner's Claude account connectors; tell the lead the part needs a Claude agent");
                }
                let why = arg("why");
                if why.is_empty() {
                    bail!("say why the work needs them");
                }
                self.ask(
                    me.project_id,
                    Some(me.id),
                    StepIn::Suggestion,
                    format!("Use the connectors on your Claude account (such as Google Drive) in this project?\nWhy: {why}"),
                    vec![opt(APPROVE, "Allow", "allow_once"), opt(REJECT, "Not now", "reject_once")],
                    None,
                    Pending::Connectors { agent_id: me.id },
                );
                Ok("Asked the owner. Carry on with other work; you'll hear back.".into())
            }
            "ask_owner" => {
                let q = arg("question");
                if q.is_empty() {
                    bail!("question is empty");
                }
                self.ask(me.project_id, Some(me.id), StepIn::Question, q, vec![], None, Pending::Question { agent_id: me.id });
                Ok("Asked the owner. Their answer will arrive as a message; carry on meanwhile.".into())
            }
            "add_model_score" => self.add_checked_score(&me.name, &args),
            "save_model_research" => self.save_lead_research(me.id, &me.name, &args).await,
            "read_vault" => {
                let p = self.project(me.project_id)?;
                let v = Vault::for_project(&p);
                let path = arg("path");
                if path.is_empty() {
                    v.write_index(&p, &team)?;
                    let mut out = v.read(crate::vault::INDEX)?;
                    let all = v.list();
                    if !all.is_empty() {
                        out.push_str("\n\nAll notes (read one with read_vault and its path):\n");
                        for n in all {
                            out.push_str(&format!("- {}\n", n.path));
                        }
                    }
                    Ok(out)
                } else {
                    v.read(&path)
                }
            }
            "write_vault_note" => {
                let p = self.project(me.project_id)?;
                let (kind, text) = (arg("kind"), arg("text"));
                if text.is_empty() {
                    bail!("text is empty");
                }
                // An agent's own page is named after it, whatever title it gives.
                let kind = if kind.is_empty() || kind == "task" { "agent".to_owned() } else { kind };
                let title = if kind == "agent" { me.name.clone() } else { arg("title") };
                if title.is_empty() {
                    bail!("give a title");
                }
                let status = arg("status");
                // For the Notes page. A figure that isn't in the text is left
                // out, so a card never shows a number nobody wrote down.
                let summary = crate::notes::clip(&arg("summary"), 120);
                let mut key = arg("key");
                let mut said = String::new();
                if !key.is_empty() && !crate::notes::figure_in(&key, &text) {
                    said = format!(" The figure {key} was left out: use one that's written in the text.");
                    key.clear();
                }
                let paths = |k: &str| crate::vault::list_value(&crate::notes::given_paths(&list_of(k)));
                let (from, made) = (paths("from"), paths("made"));
                let fields = [("summary", summary.as_str()), ("key", key.as_str()), ("from", from.as_str()), ("made", made.as_str())];
                let rel = Vault::for_project(&p).write_note(&kind, &title, &me.name, &text, (!status.is_empty()).then_some(status.as_str()), &fields)?;
                self.refresh_vault(me.project_id);
                Ok(format!("Saved to {VAULT_DIR}/{rel}.{said}"))
            }
            other => bail!("unknown tool {other}"),
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::path::PathBuf;

    async fn hub_with_lead(approve_split: bool) -> Result<(Arc<Hub>, Agent)> {
        let hub = Hub::with_store(Store::in_memory()?, Some((PathBuf::from("hub-bus"), vec![]))).await?;
        let d = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&d)?;
        let p = hub.create_project("Demo".into(), d.display().to_string())?;
        let mut s = p.settings.clone();
        s.approve_split = approve_split;
        s.goal = "A landing page".into();
        hub.update_project(p.id, p.name.clone(), s)?;
        let lead = hub.sync_lead(p.id).await?;
        hub.save_research("Lead", &crate::research::sample(&["GPT-6.3 Astra"]))?;
        Ok((hub, lead))
    }

    fn split_args() -> Value {
        json!({ "parts": [
            { "part": "Research competitors", "task": "Compare three pages", "provider": "antigravity", "model": "gemini-4-hydrogen", "effort": "medium", "why": "Top research score" },
            { "part": "Build the page", "task": "Build it", "model": "gpt-6.3-astra", "why": "Best coding score" }
        ], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Top reasoning score" } })
    }

    #[tokio::test]
    async fn the_lead_comes_from_the_pick_and_follows_it() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        assert_eq!(lead.config.role.id, LEAD);
        assert_eq!(hub.project(lead.project_id)?.settings.lead_agent_id, Some(lead.id));
        let p = hub.project(lead.project_id)?;
        let mut s = p.settings.clone();
        s.lead = ModelPick { provider: Provider::Codex, model: "gpt-6.3-astra".into(), effort: Some("high".into()), chat_only: None };
        hub.update_project(p.id, p.name.clone(), s)?;
        let again = hub.sync_lead(p.id).await?;
        assert_eq!(again.id, lead.id);
        assert_eq!(again.config.provider, Provider::Codex);
        assert_eq!(hub.list_agents(p.id)?.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn the_split_makes_one_agent_per_part_with_its_own_page() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        let out = hub.bus_call(lead.id, "split_work", split_args()).await?;
        assert!(out.starts_with("Started"), "{out}");
        let team = hub.list_agents(lead.project_id)?;
        let workers: Vec<&Agent> = team.iter().filter(|a| a.config.role.id == WORKER).collect();
        assert_eq!(workers.len(), 2);
        let build = workers.iter().find(|a| a.config.part.as_deref() == Some("Build the page")).unwrap();
        assert_eq!(build.config.provider, Provider::Codex);
        assert!(hub.project(lead.project_id)?.settings.run_active, "a split starts the run");
        let page = hub.bus_call(build.id, "read_vault", json!({ "path": format!("Agents/{}.md", build.name) })).await?;
        assert!(page.contains("part: Build the page") && page.contains("Best coding score"));
        // The first plan has to say who does the final check.
        let mut none = split_args();
        none.as_object_mut().unwrap().remove("final_check");
        let (fresh, other) = hub_with_lead(false).await?;
        assert!(fresh.bus_call(other.id, "split_work", none).await.unwrap_err().to_string().contains("final_check"));
        // The same part again goes to the same agent.
        hub.bus_call(lead.id, "split_work", json!({ "parts": [{ "part": "Build the page", "task": "Add a footer", "model": "gpt-6.3-astra" }] })).await?;
        assert_eq!(hub.list_agents(lead.project_id)?.iter().filter(|a| a.config.role.id == WORKER).count(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn a_question_about_the_app_never_starts_a_run() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        let before = hub.project(lead.project_id)?.settings;
        let guide = hub.bus_call(lead.id, "app_guide", json!({})).await?;
        assert!(guide.contains(crate::help::GUIDE) && guide.contains("What: A landing page"));
        assert!(hub.bus_call(lead.id, "split_work", split_args()).await.unwrap_err().to_string().contains("Start run"));
        assert_eq!(hub.project(lead.project_id)?.settings, before);
        assert_eq!(hub.list_agents(lead.project_id)?.len(), 1);
        // In a run, the owner's question changes nothing either.
        hub.set_run_active(lead.project_id, true)?;
        for (tool, args) in [("split_work", split_args()), ("message_agent", json!({ "to": "x", "text": "y" })), ("finish_run", json!({})), ("set_what", json!({ "what": "Else" }))] {
            assert!(hub.bus_call(lead.id, tool, args).await.unwrap_err().to_string().contains("asked about the app"), "{tool}");
        }
        // The lead looking something up during its own work may carry on.
        hub.guide_turns.lock().unwrap().clear();
        hub.bus_call(lead.id, "app_guide", json!({})).await?;
        hub.bus_call(lead.id, "split_work", split_args()).await?;
        // Only the lead has it.
        let worker = hub.list_agents(lead.project_id)?.into_iter().find(|a| a.config.role.id == WORKER).unwrap();
        assert!(hub.bus_call(worker.id, "app_guide", json!({})).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn approve_the_split_first_holds_it_for_the_owner() -> Result<()> {
        let (hub, lead) = hub_with_lead(true).await?;
        let out = hub.bus_call(lead.id, "split_work", split_args()).await?;
        assert!(out.contains("for approval"));
        assert!(hub.list_messages(lead.project_id, 20)?.iter().any(|m| m.text.contains("Final check → ") && m.text.contains("Top reasoning score")), "the plan names the final check's model and why");
        assert!(hub.project(lead.project_id)?.settings.planned_checker.is_none(), "not chosen before you approve");
        assert_eq!(hub.list_agents(lead.project_id)?.len(), 1, "nothing starts before you approve");
        let id = hub.pending.lock().unwrap().keys().next().cloned().unwrap();
        hub.respond_permission(&id, Some(APPROVE.into())).await?;
        assert_eq!(hub.list_agents(lead.project_id)?.len(), 3);
        assert_eq!(hub.project(lead.project_id)?.settings.planned_checker.unwrap().model, "gpt-6.3-astra");
        Ok(())
    }

    #[tokio::test]
    async fn agents_report_only_to_the_lead() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        hub.bus_call(lead.id, "split_work", split_args()).await?;
        let worker = hub.list_agents(lead.project_id)?.into_iter().find(|a| a.config.role.id == WORKER).unwrap();
        for tool in ["message_agent", "split_work", "ask_owner", "finish_run", "set_what"] {
            assert!(hub.bus_call(worker.id, tool, json!({})).await.is_err(), "{tool} is lead-only");
        }
        assert!(hub.bus_call(worker.id, "write_vault_note", json!({ "text": "Found three" })).await?.contains("Agents/"));
        Ok(())
    }

    #[tokio::test]
    async fn the_lead_saves_the_what_and_the_turn_limit_is_per_agent() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        hub.bus_call(lead.id, "set_what", json!({ "what": "A landing page with signup", "checklist": ["Has a signup form", "Loads fast"] })).await?;
        let p = hub.project(lead.project_id)?;
        assert_eq!(p.settings.goal, "A landing page with signup");
        assert_eq!(p.settings.done_criteria.len(), 2);
        let mut s = p.settings.clone();
        s.turn_limit = 1;
        hub.update_project(p.id, p.name.clone(), s)?;
        hub.bus_call(lead.id, "split_work", split_args()).await?;
        let worker = hub.list_agents(p.id)?.into_iter().find(|a| a.config.role.id == WORKER).unwrap();
        hub.bus_call(lead.id, "message_agent", json!({ "to": worker.name, "text": "One more thing" })).await?;
        let board: Vec<String> = hub.list_messages(p.id, 200)?.into_iter().filter(|m| m.agent_id.is_none()).map(|m| m.text).collect();
        assert!(board.iter().any(|t| t.contains("messages from other AIs in a run (1)")), "{board:?}");
        Ok(())
    }

    #[tokio::test]
    async fn nothing_is_split_before_the_research_is_saved() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        hub.store().set_setting("model_research", "")?;
        let err = hub.bus_call(lead.id, "split_work", split_args()).await.unwrap_err().to_string();
        assert!(err.contains("nothing was split") && err.contains("save_model_research"), "{err}");
        assert_eq!(hub.list_agents(lead.project_id)?.len(), 1, "no agent was made");
        // Text without scores and links doesn't open it.
        let text = json!({ "text": "Astra is best at everything. ".repeat(20) });
        assert!(hub.bus_call(lead.id, "save_model_research", text).await.is_err());
        assert!(hub.bus_call(lead.id, "split_work", split_args()).await.is_err());
        hub.save_research("Lead", &crate::research::sample(&["GPT-6.3 Astra"]))?;
        hub.bus_call(lead.id, "split_work", split_args()).await?;
        assert_eq!(hub.list_agents(lead.project_id)?.len(), 3);
        Ok(())
    }

    #[tokio::test]
    async fn models_the_owner_cant_use_are_refused() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        hub.store().set_setting("model_catalog", &json!({ "codex": [{ "id": "gpt-6.3-astra", "label": "GPT-6.3 Astra" }] }).to_string())?;
        let err = hub.bus_call(lead.id, "split_work", json!({ "parts": [{ "part": "Build", "task": "x", "model": "gpt-9" }], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await.unwrap_err();
        assert!(err.to_string().contains("gpt-6.3-astra"));
        assert!(hub.bus_call(lead.id, "split_work", json!({ "parts": [{ "part": "Build", "task": "x", "model": "GPT-6.3 Astra" }], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await.is_ok());
        Ok(())
    }

    #[tokio::test]
    async fn the_final_check_only_flags_and_finishes_the_run() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        hub.bus_call(lead.id, "split_work", split_args()).await?;
        assert!(hub.bus_call(lead.id, "finish_run", json!({ "summary": "Page built", "ruled_out": [] })).await.is_err(), "two agents are still working");
        for _ in 0..100 {
            if hub.list_agents(lead.project_id)?.iter().all(|a| !hub.is_busy(a.id)) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        hub.bus_call(lead.id, "finish_run", json!({ "summary": "Page built", "ruled_out": [] })).await?;
        let check = hub.list_agents(lead.project_id)?.into_iter().find(|a| a.config.role.id == FINAL_CHECK).unwrap();
        assert_ne!(check.config.provider, lead.config.provider, "checked by another provider");
        hub.final_check_done(&check, Some("- **High**: no signup form".into()));
        let p = hub.project(lead.project_id)?;
        assert!(!p.settings.run_active && p.settings.run_finished);
        assert!(Vault::for_project(&p).read("Final check.md")?.contains("no signup form"));
        // The checklist is ticked once the check finds nothing wrong.
        let mut s = p.settings.clone();
        s.done_criteria = vec![DoneItem { text: "Has a signup form".into(), checked: false }];
        hub.store().update_project(p.id, &p.name, &s)?;
        let ticked = || hub.project(p.id).unwrap().settings.done_criteria[0].checked;
        hub.final_check_done(&check, Some("- **Low**: a typo".into()));
        assert!(!ticked());
        hub.final_check_done(&check, Some("No issues found.".into()));
        assert!(ticked());
        Ok(())
    }

    #[tokio::test]
    async fn the_final_check_keeps_to_the_ais_the_owner_allows() -> Result<()> {
        let (hub, lead) = hub_with_lead(false).await?;
        let id = lead.project_id;
        let pick = |provider: Provider, model: &str| ModelPick { provider, model: model.into(), effort: None, chat_only: None };
        let mut s = hub.project(id)?.settings;
        s.lead = pick(Provider::Codex, "gpt-6.3-astra");
        let worker = |provider: Provider, model: &str, effort: &str| AgentConfig { provider, model: Some(model.into()), effort: Some(effort.into()), role: roles::preset(WORKER), ..lead.config.clone() };
        let team = [
            worker(Provider::Codex, "gpt-6.2-sol", "xhigh"),
            worker(Provider::Antigravity, "gemini-helium", "low"),
            worker(Provider::Antigravity, "gemini-4-neon", "high"),
            worker(Provider::ClaudeCode, "sonnet", "high"),
        ];
        let check = |s: &ProjectSettings, n: usize| hub.checker(s, &team[..n]);
        assert_eq!(check(&s, 4), s.lead, "no plan: the lead's own model, never one that's only on the team");
        s.planned_checker = Some(pick(Provider::Antigravity, "gemini-4-neon"));
        assert_eq!(check(&s, 0).model, "gemini-4-neon", "the lead's choice");
        s.ruled_out = vec!["antigravity".into()];
        assert_eq!(check(&s, 4), s.lead);
        assert_eq!(hub.report_model(&s, &team), s.lead);
        // Your own pick counts over the lead's, until you rule it out.
        s.ruled_out.clear();
        s.final_checker = Some(pick(Provider::ClaudeCode, "opus"));
        s.reporter = s.final_checker.clone();
        assert_eq!(check(&s, 0).model, "opus");
        s.ruled_out = vec!["claudeCode".into()];
        assert_eq!(check(&s, 4).model, "gemini-4-neon");
        assert_eq!(hub.report_model(&s, &team), s.lead);
        s.ruled_out.push("codex".into());
        assert_eq!(hub.report_model(&s, &team).model, "gemini-4-neon", "a lead you ruled out doesn't write it either");

        // The lead has to say, and a settings window doesn't undo it.
        hub.set_run_active(id, true)?;
        let e = hub.bus_call(lead.id, "finish_run", json!({ "summary": "x" })).await.unwrap_err().to_string();
        assert!(e.contains("ruled_out"), "{e}");
        assert!(hub.bus_call(lead.id, "finish_run", json!({ "summary": "x", "ruled_out": ["Bing"] })).await.is_err());
        assert!(hub.bus_call(lead.id, "finish_run", json!({ "summary": "x", "ruled_out": "claude" })).await.is_err(), "not a list");
        let mut before = hub.project(id)?;
        before.settings.final_checker = Some(pick(Provider::Codex, "gpt-6.3-astra"));
        hub.update_project(id, before.name.clone(), before.settings.clone())?;
        hub.bus_call(lead.id, "finish_run", json!({ "summary": "x", "ruled_out": ["codex"] })).await?;
        let check = hub.list_agents(id)?.into_iter().find(|a| a.config.role.id == FINAL_CHECK).unwrap();
        assert_ne!(check.config.provider, Provider::Codex);
        assert!(hub.list_messages(id, 50)?.iter().any(|m| m.text.contains("You told the lead not to use")));
        hub.update_project(id, before.name, before.settings)?;
        assert_eq!(hub.project(id)?.settings.ruled_out, ["codex"]);
        Ok(())
    }

    #[tokio::test]
    async fn the_lead_saves_which_ais_the_owner_wants() -> Result<()> {
        let (hub, lead) = hub_with_lead(true).await?;
        let id = lead.project_id;
        let say = |v: Value| hub.bus_call(lead.id, "owner_ai_choices", v);
        assert!(say(json!({})).await.is_err());
        assert!(say(json!({ "ruled_out": "codex" })).await.is_err(), "not a list");
        say(json!({ "ruled_out": ["codex"], "report": "gemini-4-neon", "effort": "high" })).await?;
        let s = hub.project(id)?.settings;
        assert_eq!((s.ruled_out.clone(), hub.report_model(&s, &[]).model), (vec!["codex".to_owned()], "gemini-4-neon".to_owned()));
        assert!(say(json!({ "final_check": "gpt-6.3-astra" })).await.is_err(), "ruled out");
        let e = hub.bus_call(lead.id, "split_work", split_args()).await.unwrap_err().to_string();
        assert!(e.contains("nothing was split"), "{e}");
        say(json!({ "ruled_out": [] })).await?;
        hub.bus_call(lead.id, "split_work", split_args()).await?;
        assert_eq!(hub.pending.lock().unwrap().len(), 1);
        say(json!({ "ruled_out": ["codex"] })).await?;
        assert!(hub.pending.lock().unwrap().is_empty(), "the old plan can't be approved any more");
        // Lifted, and the report is the lead's again.
        say(json!({ "ruled_out": [], "report": "default" })).await?;
        assert_eq!(hub.report_model(&hub.project(id)?.settings, &[]).model, hub.project(id)?.settings.lead.model);
        hub.bus_call(lead.id, "split_work", split_args()).await?;
        let card = hub.pending.lock().unwrap().keys().next().cloned().unwrap();
        hub.respond_permission(&card, Some(APPROVE.into())).await?;
        say(json!({ "ruled_out": ["codex"] })).await?;
        let e = hub.bus_call(lead.id, "message_agent", json!({ "to": "Build the page", "text": "Go on" })).await.unwrap_err().to_string();
        assert!(e.contains("not sent"), "{e}");
        Ok(())
    }

    #[tokio::test]
    async fn cards_survive_a_restart() -> Result<()> {
        let db = std::env::temp_dir().join(format!("hub-{}.db", Uuid::new_v4()));
        let folder = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&folder)?;
        let id = {
            let hub = Hub::start(&db, Some((PathBuf::from("hub-bus"), vec![]))).await?;
            let p = hub.create_project("Demo".into(), folder.display().to_string())?;
            let mut st = p.settings.clone();
            st.approve_split = true;
            hub.update_project(p.id, p.name.clone(), st)?;
            let lead = hub.sync_lead(p.id).await?;
            hub.save_research("Lead", &crate::research::sample(&["GPT-6.3 Astra"]))?;
            hub.bus_call(lead.id, "split_work", split_args()).await?;
            hub.flag_stuck(&lead, "same thing");
            assert_eq!(hub.pending.lock().unwrap().len(), 2);
            p.id
        };
        // A new app on the same database: the split is still answerable, the
        // stuck card (tied to the old process) closed as expired.
        let hub = Hub::start(&db, Some((PathBuf::from("hub-bus"), vec![]))).await?;
        let pending: Vec<(String, bool)> = hub.pending.lock().unwrap().iter().map(|(k, (p, _))| (k.clone(), matches!(p, Pending::Split { .. }))).collect();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].1);
        hub.respond_permission(&pending[0].0, Some(APPROVE.into())).await?;
        hub.respond_permission(&pending[0].0, Some(APPROVE.into())).await.ok();
        let open = hub.list_messages(id, 100)?.into_iter().filter(|m| matches!(m.kind, MessageKind::Permission { resolved: None, .. })).count();
        assert_eq!(open, 0);
        Ok(())
    }

    #[test]
    fn the_final_check_counts_issues_not_bullets() {
        let t = "- **High**: no signup form\n- **Low**: a typo\n\nChecklist:\n- Loads fast: met\n- Has a form: not met";
        assert!(check_summary(t).contains("flagged 2 issues"));
        assert!(check_summary("1. **Medium**: slow").contains("flagged 1 issue "));
        assert!(check_summary("No issues found.\n\n- Loads fast: met").contains("no issues"));
        assert!(check_summary("**High**: broken. No issues found elsewhere.").contains("1 issue"));
    }

    #[test]
    fn providers_from_what_the_lead_writes() {
        assert_eq!(parse_provider("", "gemini-4-neon").unwrap(), Provider::Antigravity);
        assert_eq!(parse_provider("", "grok-4.7").unwrap(), Provider::Grok);
        assert_eq!(parse_provider("xAI", "x").unwrap(), Provider::Grok);
        assert_eq!(parse_provider("OpenAI", "x").unwrap(), Provider::Codex);
        assert_eq!(parse_provider("", "opus").unwrap(), Provider::ClaudeCode);
        assert!(parse_provider("", "llama").is_err());
        assert!(check_part(&TeamRules::default(), &Provider::OpenAiCompatible { base_url: "x".into(), api_key_env: None }, TrustLevel::High).is_some());
    }
}
