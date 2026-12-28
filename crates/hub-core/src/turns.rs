//! Turns: each agent takes one at a time, in the order they were asked for.
//! The line is saved, so a restart picks up where it was, and Stop reaches
//! every turn that was asked for before it: running, waiting or starting.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use crate::hub::{AgentStatus, Hub, Runtime};
use crate::model::*;
use crate::providers;
use crate::roles;
use crate::team::Pending;

/// How a turn ended, when it didn't fail.
#[derive(Debug)]
pub(crate) enum TurnEnd {
    /// The agent finished; its final reply, if it said anything.
    Reply(Option<String>),
    /// You stopped it, or changed the agent's settings, before it finished.
    Stopped,
    /// The lead moved the part to another model; a new turn follows.
    Replaced,
}

/// A turn waiting or running, as saved under "busy_agents".
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Queued {
    turn: Id,
    agent: Id,
    /// Who gets the agent's report.
    #[serde(default)]
    from: Option<Id>,
    /// The final check: its answer finishes the run.
    #[serde(default)]
    check: bool,
    #[serde(default)]
    started: bool,
    /// Your own message in the agent's chat.
    #[serde(default)]
    chat: bool,
    /// An agent's report to the lead.
    #[serde(default)]
    report: bool,
    /// Handed to the lead in an earlier report's turn. If that turn answers,
    /// this one has nothing left to do; if it's cut off, this one runs after all.
    #[serde(default)]
    bundled: bool,
    #[serde(default)]
    text: String,
}

/// Reports that wait together reach the lead in one turn, whole, up to about
/// this much text; the rest come in the next.
const BUNDLE_BYTES: usize = 100_000;

fn bundle(reports: &[String]) -> String {
    match reports {
        [one] => one.clone(),
        _ => format!(
            "[{} reports came in while you were busy. Each is complete. Read every one before you decide what comes next.]\n\n{}",
            reports.len(),
            reports.join("\n\n")
        ),
    }
}

const KEY: &str = "busy_agents";

/// Takes a turn off the line when it is over, however it ended.
pub(crate) struct InLine(Arc<Hub>, Id);

impl Drop for InLine {
    fn drop(&mut self) {
        self.0.change_line(|l| l.retain(|q| q.turn != self.1));
    }
}

/// Whether Stop was pressed since `cancel` was handed out.
pub(crate) fn stopped(cancel: &watch::Receiver<u64>) -> bool {
    cancel.has_changed().unwrap_or(false)
}

impl Hub {
    fn line(&self) -> Vec<Queued> {
        let saved: Vec<Value> = self.store().get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        saved
            .into_iter()
            .filter_map(|v| match &v {
                // Older versions saved only the agent's id.
                Value::String(s) => {
                    let agent = Uuid::parse_str(s).ok()?;
                    let check = self.agent(agent).is_ok_and(|a| a.config.role.id == roles::FINAL_CHECK);
                    Some(Queued { turn: Uuid::new_v4(), agent, from: None, check, started: true, chat: false, report: false, bundled: false, text: String::new() })
                }
                _ => serde_json::from_value(v).ok(),
            })
            .collect()
    }

    fn change_line(&self, change: impl FnOnce(&mut Vec<Queued>)) {
        let _guard = self.busy_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut line = self.line();
        change(&mut line);
        let _ = self.store().set_setting(KEY, &json!(line).to_string());
    }

    /// The agent has a turn running or waiting.
    pub(crate) fn is_busy(&self, agent_id: Id) -> bool {
        self.line().iter().any(|q| q.agent == agent_id)
    }

    /// The names of a project's agents with a turn running or waiting.
    pub fn busy_agents(&self, project_id: Id) -> anyhow::Result<Vec<String>> {
        Ok(self.list_agents(project_id)?.into_iter().filter(|a| self.is_busy(a.id)).map(|a| a.name).collect())
    }

    /// The agent has work whose report goes to the lead (not just your chat with it).
    pub(crate) fn owes_report(&self, agent_id: Id) -> bool {
        self.line().iter().any(|q| q.agent == agent_id && q.from.is_some())
    }

    /// The final check itself is running or waiting (not just a chat with it).
    pub(crate) fn checking(&self, agent_id: Id) -> bool {
        self.line().iter().any(|q| q.agent == agent_id && q.check)
    }

    /// The agent has messages it hasn't seen yet.
    pub(crate) fn has_waiting(&self, agent_id: Id) -> bool {
        self.line().iter().any(|q| q.agent == agent_id && !q.started)
    }

    /// Count something done for an agent outside a turn as its work, until the
    /// result is dropped. `text` is its next message if the app restarts first.
    pub(crate) fn hold_place(self: &Arc<Self>, agent: &Agent, from: Option<&Agent>, text: String) -> InLine {
        let turn = Uuid::new_v4();
        let entry = Queued { turn, agent: agent.id, from: from.map(|f| f.id), check: false, started: false, chat: false, report: false, bundled: false, text };
        self.change_line(|l| l.push(entry));
        InLine(self.clone(), turn)
    }

    /// End only the turn that's running: what waits behind it comes next.
    /// (Stop, `cancel_turn`, drops that too.)
    pub(crate) async fn end_this_turn(&self, agent_id: Id) {
        let running = || self.line().iter().find(|q| q.agent == agent_id && q.started).map(|q| q.turn);
        let turn = running();
        let rt = self.runtimes.lock().await.get(&agent_id).cloned();
        if let Some(Runtime::Acp { conn, session_id }) = rt.as_ref().map(|r| &r.runtime) {
            if turn.is_some() && running() == turn {
                let _ = conn.cancel(session_id);
            }
        }
    }

    /// The lead has nothing to do but wait for its agents or for you. That
    /// only reaches it in its next turn, so sleeping in this one is no use.
    pub(crate) fn only_waiting(&self, agent: &Agent) -> bool {
        let split_asked = || self.pending.lock().unwrap().values().any(|(p, _)| matches!(p, Pending::Split { lead, .. } if lead.id == agent.id));
        let agents_work = || self.list_agents(agent.project_id).is_ok_and(|t| t.iter().any(|a| a.id != agent.id && self.owes_report(a.id)));
        roles::is_lead(agent) && (self.has_waiting(agent.id) || split_asked() || agents_work())
    }

    /// Changes when you press Stop for this agent.
    pub(crate) fn cancel_signal(&self, agent_id: Id) -> watch::Receiver<u64> {
        self.cancels.lock().unwrap().entry(agent_id).or_insert_with(|| watch::channel(0).0).subscribe()
    }

    /// Run one turn for `agent` in the background, after the ones it already
    /// has. `from` gets its report (or word that there won't be one).
    pub(crate) fn spawn_turn(self: &Arc<Self>, agent: Agent, text: String, from: Option<Agent>) {
        self.queue_turn(agent, text, from, false);
    }

    /// As [`Hub::spawn_turn`], for a report to the lead.
    pub(crate) fn spawn_report(self: &Arc<Self>, lead: Agent, text: String) {
        self.queue(lead, text, None, false, true);
    }

    /// The report's turn begins: take the ones waiting right behind it along,
    /// so the lead reads them in one turn. Never waits for any to come.
    fn take_reports(&self, turn: Id) -> Vec<String> {
        let mut texts = vec![];
        self.change_line(|l| {
            let Some(at) = l.iter().position(|q| q.turn == turn) else { return };
            let (agent, mut size) = (l[at].agent, l[at].text.len());
            texts.push(l[at].text.clone());
            if l[at].report {
                // Only up to the next message of another kind: the order stays.
                for q in l[at + 1..].iter_mut().filter(|q| q.agent == agent) {
                    size += q.text.len();
                    if !q.report || size > BUNDLE_BYTES {
                        break;
                    }
                    q.started = true;
                    q.bundled = true;
                    texts.push(q.text.clone());
                }
            }
            l[at].started = true;
        });
        texts
    }

    /// That turn was cut off: the reports it took along come after it, in
    /// their old places in line.
    fn give_back_reports(&self, agent_id: Id) {
        self.change_line(|l| {
            for q in l.iter_mut().filter(|q| q.agent == agent_id && q.bundled) {
                q.started = false;
                q.bundled = false;
            }
        });
    }

    /// The lead read the reports it was handed together and only waits now:
    /// ending that turn must not bring them again.
    pub(crate) fn reports_read(&self, agent_id: Id) {
        self.change_line(|l| l.retain(|q| !(q.agent == agent_id && q.bundled)));
    }

    /// Something comes after the agent's running turn, or would if it's cut off.
    pub(crate) fn has_more(&self, agent_id: Id) -> bool {
        self.line().iter().any(|q| q.agent == agent_id && (!q.started || q.bundled))
    }

    /// As [`Hub::spawn_turn`], for the final check: its answer finishes the run.
    pub(crate) fn spawn_check(self: &Arc<Self>, agent: Agent, text: String) {
        self.queue_turn(agent, text, None, true);
    }

    /// As [`Hub::spawn_turn`], for a message you wrote in the agent's chat.
    pub(crate) fn spawn_chat(self: &Arc<Self>, agent: Agent, text: String) {
        let turn = self.queue_turn(agent, text, None, false);
        self.change_line(|l| l.iter_mut().filter(|q| q.turn == turn).for_each(|q| q.chat = true));
    }

    /// The agent is answering a message you wrote in its chat.
    pub(crate) fn in_chat(&self, agent_id: Id) -> bool {
        self.line().iter().any(|q| q.agent == agent_id && q.started && q.chat)
    }

    pub(crate) fn queue_turn(self: &Arc<Self>, agent: Agent, text: String, from: Option<Agent>, check: bool) -> Id {
        self.queue(agent, text, from, check, false)
    }

    fn queue(self: &Arc<Self>, agent: Agent, mut text: String, from: Option<Agent>, check: bool, report: bool) -> Id {
        let hub = self.clone();
        let turn = Uuid::new_v4();
        // All of this happens now, not in the task: it fixes the turn's place
        // in line, and any Stop from here on reaches it.
        let mut cancel = self.cancel_signal(agent.id);
        let (done, next) = oneshot::channel::<()>();
        let before = self.tails.lock().unwrap().insert(agent.id, next);
        let entry = Queued { turn, agent: agent.id, from: from.as_ref().map(|f| f.id), check, started: false, chat: false, report, bundled: false, text: text.clone() };
        self.change_line(|l| l.push(entry));
        tokio::spawn(async move {
            // Dropped when this turn is over, which lets the next one start.
            let _done = done;
            // Off the line only once its report is on its way, so the run
            // can't finish in between.
            let _in_line = InLine(hub.clone(), turn);
            if let Some(before) = before {
                let _ = before.await;
            }
            // Read in an earlier report's turn (off the line: see reports_read).
            if hub.line().iter().find(|q| q.turn == turn).map_or(report, |q| q.bundled) {
                return;
            }
            let result = if stopped(&cancel) {
                Ok(TurnEnd::Stopped)
            } else {
                let reports = hub.take_reports(turn);
                if reports.len() > 1 {
                    text = bundle(&reports);
                }
                hub.guide_turns.lock().unwrap().remove(&agent.id);
                hub.run_turn(&agent, &text, &mut cancel).await
            };
            // Retry has the whole text of a turn that couldn't start behind the wall.
            if !matches!(&result, Ok(TurnEnd::Reply(_))) && !matches!(&result, Err(e) if format!("{e:#}").contains(crate::sandbox::NOT_WALLED)) {
                hub.give_back_reports(agent.id);
            }
            // Nothing it asked during the turn can still be answered.
            hub.close_cards(agent.id, "Expired: that turn is over").await;
            let restart = hub.restart_after_turn.lock().unwrap().remove(&agent.id);
            if let Some(next) = restart {
                hub.stop_agent(agent.id).await;
                if !matches!(result, Ok(TurnEnd::Stopped)) {
                    // The report comes from the turn that carries on.
                    hub.queue_turn(agent, next, from, check);
                    return;
                }
            }
            hub.turn_over(agent, text, from, check, result);
        });
        turn
    }

    /// Pass on what came of a turn: the report to the lead, the final check's
    /// answer to the run, an error to you. Someone waiting on the turn always
    /// hears, so a run can't stall on an agent that said nothing.
    fn turn_over(self: &Arc<Self>, agent: Agent, text: String, from: Option<Agent>, check: bool, result: anyhow::Result<TurnEnd>) {
        let mut tell: Option<String> = None;
        match result {
            Ok(TurnEnd::Reply(reply)) => {
                let reply = reply.filter(|r| !r.trim().is_empty());
                if check {
                    self.final_check_done(&agent, reply);
                    return;
                }
                if let (Some(report), true) = (&reply, from.is_some()) {
                    self.file_report(agent.id, report);
                }
                tell = Some(reply.unwrap_or_else(|| {
                    "(Its turn ended without a report. Look at its page in the vault and its files to see what it did, then ask it for \
                     what's missing.)"
                        .into()
                }));
            }
            Ok(TurnEnd::Stopped) => {
                // Stop run: nobody is waiting any more.
                if self.project(agent.project_id).is_ok_and(|p| p.settings.run_active) {
                    if check {
                        self.final_check_done(&agent, Some("The final check couldn't run to the end: it was stopped. Nobody has checked this work.".into()));
                        return;
                    }
                    tell = Some("(The owner stopped this turn before it finished. Don't start it again unless they ask; carry on with the rest.)".into());
                }
            }
            Ok(TurnEnd::Replaced) => {}
            Err(e) => {
                self.set_status(agent.id, AgentStatus::Error);
                let msg = format!("{e:#}");
                if msg.contains(crate::sandbox::NOT_WALLED) {
                    // Kept so Retry can run the same turn again.
                    self.failed_turns.lock().unwrap().insert(agent.id, (text, from.map(|f| f.id), check));
                    self.system(&agent, crate::sandbox::NOT_WALLED.to_owned());
                    return;
                }
                let plain = providers::plain_error(&agent.config.provider, &msg);
                self.system(&agent, format!("Error: {plain}"));
                if check {
                    self.final_check_done(
                        &agent,
                        Some(format!("The final check couldn't run, so nobody has checked this work. {plain}\n\nYou can pick another model for it in ⚙ (Advanced, Final check) and run it again.")),
                    );
                    return;
                }
                tell = Some(format!(
                    "(It stopped with an error, so its part isn't finished: {plain}\nIf that looks temporary, message it to carry on. If its \
                     model can't run right now, give the part to another model with split_work.)"
                ));
            }
        }
        if let (Some(from), Some(text)) = (from, tell) {
            // A report goes back to the lead once; the lead's next turn is
            // not routed further.
            if let Ok(me) = self.agent(agent.id) {
                let _ = self.deliver(&me, from, text, false);
            }
        }
    }

    /// A read-only agent can't fill in its own page in the vault: the app
    /// files its report there.
    fn file_report(&self, agent_id: Id, report: &str) {
        let Ok(a) = self.agent(agent_id) else { return };
        if a.config.role.id != roles::WORKER || !self.read_only(&a) {
            return;
        }
        if let Ok(p) = self.project(a.project_id) {
            let _ = crate::vault::Vault::for_project(&p).write_note("agent", &a.name, &a.name, report, Some("done"), &[]);
            self.refresh_vault(p.id);
        }
    }

    /// Who an agent reports to while a run is going: the lead.
    pub(crate) fn reports_to(&self, agent: &Agent) -> Option<Agent> {
        if agent.config.role.id != roles::WORKER {
            return None;
        }
        let p = self.project(agent.project_id).ok().filter(|p| p.settings.run_active)?;
        self.lead_of(&p, &self.list_agents(p.id).ok()?).ok()
    }

    /// Close an agent's cards that only a live turn could use: an action it
    /// was waiting to run, a "seems stuck". The agent is told "cancelled".
    pub(crate) async fn close_cards(&self, agent_id: Id, why: &str) {
        let closed: Vec<(Pending, ChatMessage)> = {
            let mut pending = self.pending.lock().unwrap();
            let ids: Vec<String> = pending
                .iter()
                .filter(|(_, (p, _))| matches!(p, Pending::Acp { agent_id: a, .. } | Pending::Stuck { agent_id: a } if *a == agent_id))
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| pending.remove(id)).collect()
        };
        if closed.is_empty() {
            return;
        }
        self.save_pending();
        let rt = self.runtimes.lock().await.get(&agent_id).cloned();
        for (p, mut m) in closed {
            if let (Pending::Acp { rpc_id, .. }, Some(Runtime::Acp { conn, .. })) = (p, rt.as_ref().map(|r| &r.runtime)) {
                let _ = conn.respond(rpc_id, Ok(json!({ "outcome": { "outcome": "cancelled" } })));
            }
            if let MessageKind::Permission { resolved, .. } = &mut m.kind {
                *resolved = Some(why.into());
            }
            self.record(&m);
        }
    }

    /// Forget every card of a project (or one of its agents) that is going away.
    pub(crate) fn drop_cards(&self, gone: impl Fn(&ChatMessage) -> bool) {
        self.pending.lock().unwrap().retain(|_, (_, m)| !gone(m));
        self.save_pending();
    }

    /// After a restart: turns that were cut off or still waiting in a running
    /// project carry on by themselves, so nobody has to nudge them.
    pub(crate) fn resume_interrupted(self: &Arc<Self>) {
        let line = self.line();
        let _ = self.store().set_setting(KEY, "[]");
        let (turns, chats): (Vec<(Agent, Queued)>, Vec<_>) = line
            .into_iter()
            .filter_map(|q| self.agent(q.agent).ok().map(|a| (a, q)))
            .partition(|(a, _)| self.project(a.project_id).is_ok_and(|p| p.settings.run_active));
        // A chat outside a run doesn't start again by itself: say so, or it
        // looks as if the agent never answered.
        let mut told = std::collections::HashSet::new();
        for (a, q) in chats {
            // Work the lead gave out goes on when you start the run again.
            if q.from.is_none() && !q.check && told.insert(a.id) {
                self.system(&a, "The app closed before this agent finished answering. Write to it again if you still need the answer.");
            }
        }
        if turns.is_empty() {
            return;
        }
        let hub = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            for (a, mut q) in turns {
                q.started &= !q.bundled;
                // Stopped in the meantime.
                if !hub.project(a.project_id).is_ok_and(|p| p.settings.run_active) {
                    continue;
                }
                let from = q.from.and_then(|f| hub.agent(f).ok()).or_else(|| hub.reports_to(&a));
                let (check, chat) = (q.check, q.chat && !q.started);
                if q.started {
                    hub.system(&a, "The app restarted while this agent was working; it is carrying on.");
                }
                // The final check starts over: a new session knows nothing of
                // the old one. A turn that hadn't started runs as it was.
                let text = if !q.text.is_empty() && (check || !q.started) {
                    q.text
                } else if q.report && !q.text.is_empty() {
                    format!(
                        "The Exarca Agents app restarted while you were working on what's below, and your last step was cut off. Check the \
                         vault and list_team for what is already done, then carry on.\n\n{}",
                        q.text
                    )
                } else {
                    "The Exarca Agents app restarted while you were working, and your last step was cut off. Carry on from where you left \
                     off: check your page and the vault for what is already done, then carry on."
                        .into()
                };
                if chat {
                    hub.spawn_chat(a, text);
                } else if q.report {
                    hub.spawn_report(a, text);
                } else {
                    hub.queue_turn(a, text, from, check);
                }
            }
        });
    }
}
