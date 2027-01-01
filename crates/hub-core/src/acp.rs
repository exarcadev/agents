//! Minimal Agent Client Protocol (ACP) client.
//!
//! ACP is JSON-RPC 2.0 over the agent process's stdin/stdout, one message per
//! line. The hub is the "client" (like an editor); Claude Code (via
//! claude-agent-acp), Codex (via codex-acp) and Antigravity (`agy acp`) are
//! "agents". Spec: https://agentclientprotocol.com
//!
//! This module only handles the wire protocol. Everything the agent sends that
//! needs a decision (permission requests, file reads/writes) is forwarded as an
//! [`AcpEvent`] and answered through [`AcpConnection::respond`].

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, Mutex};

use crate::providers::LaunchSpec;

pub const PROTOCOL_VERSION: u64 = 1;

pub(crate) const CLOSED: &str = "agent process closed its output";

/// Something the agent sent that the hub must handle.
#[derive(Debug)]
pub enum AcpEvent {
    /// `session/update` notification: message chunks, thoughts, tool calls, plans.
    Update { session_id: String, update: Value },
    /// A request from the agent that needs an answer (`session/request_permission`,
    /// `fs/read_text_file`, `fs/write_text_file`, ...). Answer with `respond`.
    Request { rpc_id: Value, method: String, params: Value },
    /// A line the agent wrote to stderr.
    Stderr(String),
    /// The process ended.
    Exited(String),
    /// Everything before this has been handled (see [`AcpConnection::flush`]).
    Flush(oneshot::Sender<()>),
}

/// Requests waiting for an answer, and whether the agent's output has
/// closed (after which nothing will ever answer).
#[derive(Default)]
struct Waiting {
    by_id: HashMap<u64, oneshot::Sender<Result<Value>>>,
    closed: bool,
}

type Pending = Arc<Mutex<Waiting>>;

pub struct AcpConnection {
    writer: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: AtomicU64,
    child: Mutex<Option<Child>>,
    /// The agent's process id, for checking it really runs in the wall.
    pub pid: Option<u32>,
    events: mpsc::UnboundedSender<AcpEvent>,
    /// The agent's output has closed: it will never answer again.
    closed: Arc<AtomicBool>,
}

/// An MCP server the agent should connect to (stdio form).
#[derive(Debug, Clone)]
pub struct McpServerSpec {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// The answer to a permission request: the option picked, or "cancelled" when
/// there's none to pick. `no` says why it's a no. Grok ends its turn without
/// a word after a plain one, and carries on with a reason; the other agents
/// ignore it.
pub fn permission_answer(option: Option<&str>, no: Option<&str>) -> Value {
    let mut v = match option {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    };
    if let Some(why) = no {
        v["_meta"] = json!({ "followup_message": why });
    }
    v
}

impl AcpConnection {
    /// Start the agent process in `cwd`. Events arrive on `events`.
    pub fn spawn(spec: &LaunchSpec, cwd: &str, events: mpsc::UnboundedSender<AcpEvent>) -> Result<Arc<Self>> {
        let mut cmd = Command::new(&spec.command);
        cmd.args(&spec.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Own process group, so kill() also stops what the launcher starts:
        // `npx` runs the adapter as a child, and killing only npx left the
        // adapter running with our pipes open, so nothing ever saw it exit.
        #[cfg(unix)]
        cmd.process_group(0);
        for k in &spec.env_remove {
            cmd.env_remove(k);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting `{}` (is it installed and on PATH?)", spec.command))?;

        let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("no stderr"))?;

        let (writer, mut write_rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = write_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.write_all(b"\n").await.is_err() {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });

        let pending: Pending = Arc::new(Mutex::new(Waiting::default()));
        let closed = Arc::new(AtomicBool::new(false));
        let all_events = events.clone();

        // stdout: responses, notifications and agent->client requests.
        {
            let pending = pending.clone();
            let events = events.clone();
            let closed = closed.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                        let _ = events.send(AcpEvent::Stderr(format!("non-JSON output: {line}")));
                        continue;
                    };
                    let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
                    let id = msg.get("id").cloned();
                    match (method, id) {
                        // Response to one of our requests.
                        (None, Some(id)) => {
                            let Some(n) = id.as_u64() else { continue };
                            if let Some(tx) = pending.lock().await.by_id.remove(&n) {
                                let result = match msg.get("error") {
                                    Some(err) => Err(anyhow!("agent error: {err}")),
                                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                                };
                                let _ = tx.send(result);
                            }
                        }
                        // Request from the agent.
                        (Some(method), Some(rpc_id)) => {
                            let params = msg.get("params").cloned().unwrap_or(Value::Null);
                            let _ = events.send(AcpEvent::Request { rpc_id, method, params });
                        }
                        // Notification from the agent.
                        (Some(method), None) => {
                            if method == "session/update" {
                                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                                let session_id = params
                                    .get("sessionId")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned();
                                let update = params.get("update").cloned().unwrap_or(Value::Null);
                                let _ = events.send(AcpEvent::Update { session_id, update });
                            }
                        }
                        (None, None) => {}
                    }
                }
                // Fail anything still waiting, and anything asked from now on.
                let mut waiting = pending.lock().await;
                waiting.closed = true;
                closed.store(true, Ordering::SeqCst);
                for (_, tx) in waiting.by_id.drain() {
                    let _ = tx.send(Err(anyhow!(CLOSED)));
                }
                drop(waiting);
                let _ = events.send(AcpEvent::Exited("agent process ended".into()));
            });
        }

        // stderr: surfaced as hub log lines.
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = events.send(AcpEvent::Stderr(line));
            }
        });

        let pid = child.id();
        Ok(Arc::new(Self {
            pid,
            writer,
            pending,
            next_id: AtomicU64::new(1),
            child: Mutex::new(Some(child)),
            events: all_events,
            closed,
        }))
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Waits until everything the agent sent so far has been handled. Answers
    /// to requests come back on their own path, so the end of a turn can
    /// arrive before the last pieces of its text have been read.
    pub async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        if self.events.send(AcpEvent::Flush(tx)).is_ok() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(10), rx).await;
        }
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            // Checked under the same lock the reader closes with, so a
            // request can't slip in after the agent died and wait forever.
            let mut waiting = self.pending.lock().await;
            if waiting.closed {
                bail!(CLOSED);
            }
            waiting.by_id.insert(id, tx);
        }
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.writer
            .send(msg.to_string())
            .map_err(|_| anyhow!("agent process is not running"))?;
        rx.await.map_err(|_| anyhow!("agent went away"))?
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let msg = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        self.writer
            .send(msg.to_string())
            .map_err(|_| anyhow!("agent process is not running"))
    }

    /// Answer a request the agent made.
    pub fn respond(&self, rpc_id: Value, result: Result<Value, String>) -> Result<()> {
        let msg = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": rpc_id, "result": result }),
            Err(message) => json!({ "jsonrpc": "2.0", "id": rpc_id, "error": { "code": -32000, "message": message } }),
        };
        self.writer
            .send(msg.to_string())
            .map_err(|_| anyhow!("agent process is not running"))
    }

    // ---- high-level calls ----

    pub async fn initialize(&self, allow_fs_write: bool) -> Result<Value> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {
                    "fs": { "readTextFile": true, "writeTextFile": allow_fs_write },
                    "terminal": false
                },
                "clientInfo": { "name": "exarca-agents", "version": env!("CARGO_PKG_VERSION") }
            }),
        )
        .await
    }

    pub async fn new_session(&self, cwd: &str, mcp_servers: &[McpServerSpec]) -> Result<String> {
        Ok(self.new_session_full(cwd, mcp_servers).await?.0)
    }

    /// Like [`new_session`], but also returns the whole `session/new` result,
    /// which lists the agent's models and config options (effort and so on).
    pub async fn new_session_full(&self, cwd: &str, mcp_servers: &[McpServerSpec]) -> Result<(String, Value)> {
        self.new_session_with(cwd, mcp_servers, None).await
    }

    /// `session/new` with extra top-level params merged in (`systemPrompt`,
    /// `_meta`), for agent-specific session options such as chat-only mode.
    pub async fn new_session_with(&self, cwd: &str, mcp_servers: &[McpServerSpec], extra: Option<Value>) -> Result<(String, Value)> {
        let servers: Vec<Value> = mcp_servers
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "command": s.command,
                    "args": s.args,
                    "env": s.env.iter().map(|(k, v)| json!({ "name": k, "value": v })).collect::<Vec<_>>()
                })
            })
            .collect();
        let mut params = json!({ "cwd": cwd, "mcpServers": servers });
        if let (Some(Value::Object(extra)), Some(obj)) = (extra, params.as_object_mut()) {
            obj.extend(extra);
        }
        let res = self.request("session/new", params).await?;
        match res.get("sessionId").and_then(Value::as_str) {
            Some(id) => Ok((id.to_owned(), res.clone())),
            None => bail!("session/new returned no sessionId: {res}"),
        }
    }

    /// Set the session's model, for agents that support it. Errors are ignored
    /// by callers because not every agent implements model switching.
    pub async fn set_model(&self, session_id: &str, model_id: &str) -> Result<Value> {
        self.request(
            "session/set_model",
            json!({ "sessionId": session_id, "modelId": model_id }),
        )
        .await
    }

    /// Set the session's mode (for Claude Code, its permission mode).
    pub async fn set_mode(&self, session_id: &str, mode_id: &str) -> Result<Value> {
        self.request("session/set_mode", json!({ "sessionId": session_id, "modeId": mode_id })).await
    }

    /// Set one of the session's config options (model, effort, ...).
    pub async fn set_config_option(&self, session_id: &str, config_id: &str, value: &str) -> Result<Value> {
        self.request(
            "session/set_config_option",
            json!({ "sessionId": session_id, "configId": config_id, "value": value }),
        )
        .await
    }

    /// Apply a model and thinking effort the way this agent supports them.
    ///
    /// Claude Code, Codex and Antigravity all list `configOptions` in their
    /// `session/new` result: one in category `model` and one in category
    /// `thought_level`. Older agents only offer `session/set_model`. Older
    /// saved ids are mapped to what the agent lists ("claude-opus-5-5" to
    /// "opus", "gemini-4-neon-high" to model "gemini-4-neon" + effort "high").
    /// Returns a note for each setting that could not be applied.
    pub async fn apply_model_and_effort(
        &self,
        session_id: &str,
        session_new: &Value,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Vec<String> {
        let mut notes = vec![];
        let mut options = session_new.get("configOptions").and_then(Value::as_array).cloned().unwrap_or_default();
        let find = |options: &[Value], cat: &str| {
            options.iter().find(|o| o.get("category").and_then(Value::as_str) == Some(cat)).cloned()
        };
        let values = |o: &Value| -> Vec<String> {
            o.get("options")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.get("value").and_then(Value::as_str).map(str::to_owned)).collect())
                .unwrap_or_default()
        };
        let model_opt = find(&options, "model");
        // Before the model is picked, the agent may list no effort levels at
        // all (Codex starts on a model without one), so a saved name like
        // "gpt-6.3-astra[xhigh]" is split on the usual level names too.
        let mut split_on = find(&options, "thought_level").as_ref().map(values).unwrap_or_default();
        split_on.extend(EFFORT_LEVELS.iter().map(|e| e.to_string()));

        let mut effort = effort.filter(|e| !e.is_empty() && *e != "default").map(str::to_owned);
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            // A model whose own name ends in an effort word ("qwen3-max").
            let whole = model_opt.as_ref().is_none_or(|o| values(o).iter().any(|v| v == m));
            let (base, implied) = if whole { (m.to_owned(), None) } else { split_effort(m, &split_on) };
            if effort.is_none() {
                effort = implied;
            }
            match &model_opt {
                Some(opt) => {
                    let list = values(opt);
                    let pick = resolve_model(&base, &list).or_else(|| resolve_model(m, &list));
                    let id = opt.get("id").and_then(Value::as_str).unwrap_or("model");
                    match pick {
                        Some(v) => match self.set_config_option(session_id, id, &v).await {
                            // The options can change with the model (the
                            // effort setting may only exist for the new one):
                            // the answer lists them as they are now.
                            Ok(res) => {
                                if let Some(now) = res.get("configOptions").and_then(Value::as_array) {
                                    options = now.clone();
                                }
                            }
                            Err(e) => notes.push(format!("Could not set model {m} ({e})")),
                        },
                        None => {
                            // Some agents list hundreds; show the likeliest few.
                            let last = m.rsplit('/').next().unwrap_or(m).to_lowercase();
                            let word = last.split(['-', ':', '.']).next().unwrap_or_default().to_owned();
                            let near: Vec<String> = list.iter().filter(|v| !word.is_empty() && v.to_lowercase().contains(&word)).cloned().collect();
                            let from = if list.len() > 12 && !near.is_empty() { &near } else { &list };
                            let more = if from.len() > 12 || from.len() < list.len() { format!(" (and {} more)", list.len() - from.len().min(12)) } else { String::new() };
                            let shown = from.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
                            notes.push(format!("Model {m} is not offered here; using the default. Offered: {shown}{more}"))
                        }
                    }
                }
                None => {
                    if let Err(e) = self.set_model(session_id, m).await {
                        notes.push(format!("Could not set model {m}, using the agent's default ({e})"));
                    }
                }
            }
        }
        let effort_opt = find(&options, "thought_level");
        let effort_values = effort_opt.as_ref().map(values).unwrap_or_default();
        if let Some(e) = effort {
            match &effort_opt {
                Some(opt) if effort_values.contains(&e) => {
                    let id = opt.get("id").and_then(Value::as_str).unwrap_or("effort");
                    if let Err(err) = self.set_config_option(session_id, id, &e).await {
                        notes.push(format!("Could not set effort {e} ({err})"));
                    }
                }
                Some(_) => notes.push(format!("Effort {e} is not offered for this model; using its default")),
                None => notes.push(format!("This agent has no effort setting; ignoring {e}")),
            }
        }
        notes
    }

    /// Send a prompt; resolves with the stop reason when the turn ends.
    /// Send a prompt; returns the whole result (`stopReason`, and `usage` when
    /// the agent reports it).
    pub async fn prompt_full(&self, session_id: &str, text: &str) -> Result<Value> {
        self.request(
            "session/prompt",
            json!({ "sessionId": session_id, "prompt": [ { "type": "text", "text": text } ] }),
        )
        .await
    }

    pub async fn prompt(&self, session_id: &str, text: &str) -> Result<String> {
        let res = self.prompt_full(session_id, text).await?;
        Ok(res
            .get("stopReason")
            .and_then(Value::as_str)
            .unwrap_or("end_turn")
            .to_owned())
    }

    pub fn cancel(&self, session_id: &str) -> Result<()> {
        self.notify("session/cancel", json!({ "sessionId": session_id }))
    }

    pub async fn kill(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                // Straight to the system, not through the `kill` program: some
                // versions of it read "-1234" as "-1", which is every process.
                if let Some(group) = i32::try_from(pid).ok().filter(|p| *p > 1) {
                    unsafe { libc::killpg(group, libc::SIGKILL) };
                }
            }
            let _ = child.kill().await;
        }
    }
}


/// Effort level names agents use, for reading them off a saved model name.
const EFFORT_LEVELS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max"];

/// "gemini-4-neon-high" or "gpt-6.3-astra[high]" -> ("gemini-4-neon", Some("high")),
/// when the suffix is one of the agent's effort levels.
pub(crate) fn split_effort(model: &str, efforts: &[String]) -> (String, Option<String>) {
    if let Some(inner) = model.strip_suffix(']') {
        if let Some((base, e)) = inner.rsplit_once('[') {
            if efforts.iter().any(|x| x == e) {
                return (base.to_owned(), Some(e.to_owned()));
            }
        }
    }
    if let Some((base, e)) = model.rsplit_once('-') {
        if efforts.iter().any(|x| x == e) {
            return (base.to_owned(), Some(e.to_owned()));
        }
    }
    (model.to_owned(), None)
}

/// Match a saved model id to one the agent lists, allowing Claude Code's
/// short names ("opus") and its "[1m]" context suffix.
pub(crate) fn resolve_model(model: &str, offered: &[String]) -> Option<String> {
    if offered.iter().any(|v| v == model) {
        return Some(model.to_owned());
    }
    let bare = |s: &str| s.split('[').next().unwrap_or(s).to_owned();
    if let Some(v) = offered.iter().find(|v| bare(v) == bare(model)) {
        return Some(v.clone());
    }
    // claude-opus-5-5 -> opus, claude-sonnet-5-5 -> sonnet, claude-haiku-5-5 -> haiku
    let family = model.strip_prefix("claude-").and_then(|r| r.split('-').next());
    family.and_then(|f| offered.iter().find(|v| v.as_str() == f).cloned())
}

#[cfg(test)]
mod model_effort_tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn splits_effort_suffixes() {
        let e = s(&["low", "medium", "high", "xhigh"]);
        assert_eq!(split_effort("gemini-4-neon-high", &e), ("gemini-4-neon".into(), Some("high".into())));
        assert_eq!(split_effort("gpt-6.3-astra[xhigh]", &e), ("gpt-6.3-astra".into(), Some("xhigh".into())));
        assert_eq!(split_effort("gemini-pro-orchestrator-neon", &e), ("gemini-pro-orchestrator-neon".into(), None));
    }

    #[test]
    fn resolves_claude_names() {
        let o = s(&["default", "opus", "claude-fable-5-2[1m]", "sonnet", "haiku"]);
        assert_eq!(resolve_model("claude-opus-5-5", &o).as_deref(), Some("opus"));
        assert_eq!(resolve_model("claude-fable-5-2", &o).as_deref(), Some("claude-fable-5-2[1m]"));
        assert_eq!(resolve_model("sonnet", &o).as_deref(), Some("sonnet"));
        assert_eq!(resolve_model("gpt-6", &o), None);
    }
}

#[cfg(all(test, unix))]
mod process_tests {
    use super::*;
    use std::time::Duration;

    fn spec(script: &str) -> LaunchSpec {
        LaunchSpec { command: "sh".into(), args: vec!["-c".into(), script.into()], env_remove: vec![], env: vec![] }
    }

    #[tokio::test]
    async fn asking_an_agent_that_already_died_fails_instead_of_waiting() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let conn = AcpConnection::spawn(&spec("exit 0"), ".", tx).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        for _ in 0..3 {
            let r = tokio::time::timeout(Duration::from_secs(5), conn.initialize(false)).await.expect("hung on a dead agent");
            assert!(r.is_err());
        }
    }

    /// A stand-in agent that, like Codex, starts on a model with no effort
    /// setting and offers one only once the picked model is chosen. It logs
    /// each set_config_option it gets.
    #[tokio::test]
    async fn effort_is_set_when_only_the_picked_model_has_it() {
        let log = std::env::temp_dir().join(format!("acp-log-{}", uuid::Uuid::new_v4()));
        let with_effort = r#"{"configOptions":[{"id":"model","category":"model","options":[{"value":"gpt-5.5"},{"value":"gpt-6-luna"}]},{"id":"reasoning_effort","category":"thought_level","options":[{"value":"low"},{"value":"medium"},{"value":"high"}]}]}"#;
        let script = format!(
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *set_config_option*) printf '%s\n' "$line" >> '{log}'
      case "$line" in
        *gpt-6-luna*) printf '{{"jsonrpc":"2.0","id":%s,"result":%s}}\n' "$id" '{with_effort}' ;;
        *) printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
      esac ;;
    *) printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
  esac
done"#,
            log = log.display()
        );
        let (tx, _rx) = mpsc::unbounded_channel();
        let conn = AcpConnection::spawn(&spec(&script), ".", tx).unwrap();
        let session_new = json!({ "configOptions": [
            { "id": "model", "category": "model", "options": [{ "value": "gpt-5.5" }, { "value": "gpt-6-luna" }] }
        ] });
        let notes = conn.apply_model_and_effort("s1", &session_new, Some("gpt-6-luna"), Some("low")).await;
        assert!(notes.is_empty(), "{notes:?}");
        // A saved name that carries the effort, from a session that lists none yet.
        let notes = conn.apply_model_and_effort("s1", &session_new, Some("gpt-6-luna[high]"), None).await;
        assert!(notes.is_empty(), "{notes:?}");
        conn.kill().await;
        let sent = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_file(&log);
        assert!(sent.contains(r#""configId":"reasoning_effort""#) && sent.contains(r#""value":"low""#), "{sent}");
        assert!(sent.contains(r#""value":"high""#), "{sent}");
    }
}
