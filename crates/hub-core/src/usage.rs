//! Usage: what each agent has used (turns, tokens, context window, cost) and
//! what's left on your plans where the tools report it.
//!
//! Sources, all local and free:
//! - ACP `usage_update` notifications: context tokens used, context size, and
//!   the session's running cost when the agent reports one.
//! - The `usage` object some agents add to the `session/prompt` result, and
//!   the `usage` object of OpenAI-compatible replies: tokens per turn.
//! - Plan limits, from each official tool and your existing sign-in:
//!   - Claude Code: the `get_usage` control request of its SDK protocol
//!     (`claude --input-format stream-json`), which answers with the 5-hour
//!     and weekly limits without running a model turn.
//!   - Codex: its own session logs (`~/.codex/sessions/**.jsonl`), which
//!     record the ChatGPT plan's 5-hour and weekly limits after every turn.
//!   - Antigravity: `agy usage --json` (Antigravity 1.5.22 or newer), with
//!     separate Gemini and Claude/GPT buckets.
//!   - Grok Build: what its own `/usage` screen shows, the plan's weekly or
//!     monthly limit. `grok usage --json` tells it in Grok's unified build
//!     (2.0); the standard one (1.0.122) answers `_x.ai/billing` in its agent
//!     mode instead. No model turn runs.

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::hub::{Hub, HubEvent};
use crate::model::*;

/// One agent's usage. Totals are since the agent was added; `today` resets
/// each day.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Usage {
    pub agent_id: Option<Id>,
    pub project_id: Option<Id>,
    pub turns: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    /// Tokens from agents that report only a total, not input and output.
    pub unsplit_tokens: u64,
    /// Tokens in the current session's context window, and its size.
    pub context_used: Option<u64>,
    pub context_size: Option<u64>,
    /// Cost the agent reported, summed across sessions.
    pub cost: f64,
    pub currency: Option<String>,
    /// The current session's reported running cost (to add only the change).
    pub session_cost: f64,
    pub day: String,
    pub turns_today: u64,
    pub tokens_today: u64,
    pub updated_at: Option<DateTime<Utc>>,
}

/// A plan limit window, like Codex's 5-hour and weekly limits.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    pub name: String,
    pub used_percent: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

/// What a provider's plan has left, when the provider's tool reports it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanLimits {
    pub provider: String,
    pub label: String,
    pub windows: Vec<LimitWindow>,
    pub plan_type: Option<String>,
    /// When the numbers were last reported.
    pub as_of: Option<DateTime<Utc>>,
    pub note: Option<String>,
    pub check_url: Option<String>,
}

static USAGE_LOCK: Mutex<()> = Mutex::new(());

fn num(v: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_u64))
}

impl Usage {
    fn roll_day(&mut self) {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        if self.day != today {
            self.day = today;
            self.turns_today = 0;
            self.tokens_today = 0;
        }
    }

    /// Apply an ACP `usage_update`.
    pub fn apply_update(&mut self, u: &Value) {
        if let Some(used) = num(u, &["used"]) {
            self.context_used = Some(used);
        }
        if let Some(size) = num(u, &["size"]) {
            self.context_size = Some(size);
        }
        if let Some(cost) = u.get("cost") {
            if let Some(amount) = cost.get("amount").and_then(Value::as_f64) {
                // Session cost is cumulative; add only what's new.
                let delta = if amount >= self.session_cost { amount - self.session_cost } else { amount };
                self.cost += delta;
                self.session_cost = amount;
                self.currency = cost.get("currency").and_then(Value::as_str).map(str::to_owned).or(self.currency.take());
            }
        }
        self.updated_at = Some(Utc::now());
    }

    /// Count a finished turn, with token usage if the agent reported it
    /// (ACP prompt result or OpenAI-style `usage`).
    pub fn apply_turn(&mut self, usage: Option<&Value>) {
        self.roll_day();
        self.turns += 1;
        self.turns_today += 1;
        if let Some(u) = usage {
            let input = num(u, &["inputTokens", "input_tokens", "prompt_tokens"]).unwrap_or(0);
            let output = num(u, &["outputTokens", "output_tokens", "completion_tokens"]).unwrap_or(0);
            let cached = num(u, &["cachedReadTokens", "cached_read_tokens", "cachedInputTokens", "cached_input_tokens"]).unwrap_or(0);
            self.input_tokens += input;
            self.output_tokens += output;
            self.cached_tokens += cached;
            if input + output > 0 {
                self.tokens_today += input + output;
            } else if let Some(total) = num(u, &["totalTokens", "total_tokens"]) {
                // Some agents report only a total.
                self.unsplit_tokens += total;
                self.tokens_today += total;
            }
            // OpenAI-style replies: the prompt is the whole conversation, so
            // prompt + reply is how full the context is. The window size isn't
            // reported, so it stays unknown.
            if let Some(prompt) = num(u, &["prompt_tokens"]) {
                let used = num(u, &["total_tokens"]).unwrap_or(prompt + output);
                self.context_used = Some(used);
            }
            // A per-turn cost, as OpenRouter reports it (in USD credits).
            if let Some(cost) = u.get("cost").and_then(Value::as_f64).filter(|c| *c > 0.0) {
                self.cost += cost;
                self.currency.get_or_insert_with(|| "USD".into());
            }
        }
        self.updated_at = Some(Utc::now());
    }
}

impl Hub {
    fn update_usage(&self, agent: &Agent, f: impl FnOnce(&mut Usage)) {
        let usage = {
            let _guard = USAGE_LOCK.lock().unwrap();
            let store = self.store();
            let mut u = store.get_usage(agent.id).ok().flatten().unwrap_or_default();
            u.agent_id = Some(agent.id);
            u.project_id = Some(agent.project_id);
            f(&mut u);
            if let Err(e) = store.save_usage(&u) {
                tracing::warn!("couldn't save usage: {e}");
            }
            u
        };
        self.emit(HubEvent::Usage { usage });
    }

    pub(crate) fn usage_update(&self, agent: &Agent, update: &Value) {
        self.update_usage(agent, |u| u.apply_update(update));
    }

    pub(crate) fn usage_turn(&self, agent: &Agent, usage: Option<&Value>) {
        self.update_usage(agent, |u| u.apply_turn(usage));
    }

    /// A new session starts its running cost from zero.
    pub(crate) fn usage_session_start(&self, agent: &Agent) {
        self.update_usage(agent, |u| {
            u.session_cost = 0.0;
            u.context_used = None;
        });
    }

    pub fn list_usage(&self, project_id: Id) -> Result<Vec<Usage>> {
        self.store().list_usage(project_id)
    }

    /// The plan providers used by agents in active projects, or in one
    /// project when `project_id` is given.
    pub fn plan_providers(&self, project_id: Option<Id>) -> Vec<&'static str> {
        let projects: Vec<Id> = match project_id {
            Some(id) => vec![id],
            None => self.list_projects().unwrap_or_default().into_iter().filter(|p| !p.settings.archived).map(|p| p.id).collect(),
        };
        let mut out = vec![];
        for id in projects {
            for a in self.list_agents(id).unwrap_or_default() {
                if let Some(p) = plan_provider(&a.config.provider) {
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
        PLAN_PROVIDERS.into_iter().filter(|p| out.contains(p) && !crate::disconnect::is_off(p)).collect()
    }
}

/// How long Claude, Antigravity and Grok readings are reused (each one starts
/// a CLI, and Grok's starts a background service with it). A failed one is
/// tried again after a minute at most.
fn probe_cache(p: &PlanLimits) -> std::time::Duration {
    std::time::Duration::from_secs(if p.provider == "grok" && p.as_of.is_some() { 120 } else { 60 })
}
static PROBES: Mutex<Vec<(std::time::Instant, PlanLimits)>> = Mutex::new(Vec::new());

/// The plan providers that have limits to show: the official, plan-based
/// agents. Other ACP agents and OpenAI-compatible endpoints have none.
pub const PLAN_PROVIDERS: [&str; 4] = ["claudeCode", "codex", "antigravity", "grok"];

/// The plan provider behind an agent, if it runs on a plan.
pub fn plan_provider(p: &Provider) -> Option<&'static str> {
    match p {
        Provider::ClaudeCode => Some("claudeCode"),
        Provider::Codex => Some("codex"),
        Provider::Antigravity => Some("antigravity"),
        Provider::Grok => Some("grok"),
        Provider::CustomAcp { .. } | Provider::OpenAiCompatible { .. } => None,
    }
}

/// The page where a plan's usage can be checked.
pub fn usage_page(provider: &str) -> Option<&'static str> {
    match provider {
        "claudeCode" => Some("https://claude.ai/settings/usage"),
        // Where Grok Build itself sends people for their usage.
        "grok" => Some("https://grok.com/?_s=usage"),
        _ => None,
    }
}

/// Drop the cached CLI readings, so the next `plan_limits` reads afresh
/// (the Usage panel's refresh button).
pub fn forget_probes() {
    PROBES.lock().unwrap().clear();
}

/// Plan providers whose CLI is installed on this computer, in use or not,
/// so the Usage panel can show every plan you have.
pub fn installed_plan_providers() -> Vec<&'static str> {
    PLAN_PROVIDERS
        .into_iter()
        .filter(|p| !crate::disconnect::is_off(p))
        .filter(|p| crate::providers::plan_cli(p).is_some_and(|cmd| crate::providers::find_on_path(cmd).is_some()))
        .collect()
}

/// A CLI reading, reused for a while (see [`probe_cache`]).
fn probe(provider: &str, read: fn() -> PlanLimits) -> PlanLimits {
    if let Some((_, p)) = PROBES.lock().unwrap().iter().find(|(at, p)| p.provider == provider && at.elapsed() < probe_cache(p)) {
        return p.clone();
    }
    let p = read();
    // Disconnected meanwhile: the number may be another account's next time.
    if crate::disconnect::is_off(provider) {
        return p;
    }
    let mut all = PROBES.lock().unwrap();
    all.retain(|(_, old)| old.provider != provider);
    all.push((std::time::Instant::now(), p.clone()));
    p
}

fn unavailable(provider: &str, label: &str, note: &str, url: Option<&str>) -> PlanLimits {
    PlanLimits {
        provider: provider.into(),
        label: label.into(),
        windows: vec![],
        plan_type: None,
        as_of: None,
        note: Some(note.into()),
        check_url: url.map(str::to_owned),
    }
}

/// Run a CLI, feed it `input` lines, and return stdout lines until `done`
/// says stop or the timeout passes. The child, and what it started, is
/// killed afterwards.
fn run_cli(cmd: &Path, args: &[&str], input: &[String], timeout: std::time::Duration, done: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let mut c = crate::sandbox::walled_tool(cmd, args, &std::env::temp_dir());
    c.env_remove("ANTHROPIC_API_KEY");
    run_command(c, input, timeout, done)
}

fn run_command(mut command: std::process::Command, input: &[String], timeout: std::time::Duration, done: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    use std::io::{BufRead, Write};
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // Kept open until the answer is in (stream-json stops when its input
    // ends); one-shot commands get theirs closed right away.
    let mut stdin = child.stdin.take().filter(|_| !input.is_empty());
    if let Some(stdin) = &mut stdin {
        for line in input {
            let _ = writeln!(stdin, "{line}");
        }
    }
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = std::time::Instant::now() + timeout;
    let mut lines = vec![];
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(left) {
            Ok(line) => {
                let stop = done(&line);
                lines.push(line);
                if stop {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    #[cfg(unix)]
    if let Some(group) = i32::try_from(child.id()).ok().filter(|p| *p > 1) {
        // Not waited for yet, so the number is still this child's.
        unsafe { libc::killpg(group, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
    Some(lines)
}

fn iso_secs(v: Option<&Value>) -> Option<i64> {
    let s = v?.as_str()?;
    let t = DateTime::parse_from_rfc3339(s).ok()?.timestamp();
    (t > 0).then_some(t)
}

/// Parse Claude Code's `get_usage` answer. Utilization is already 0-100.
pub fn claude_limits_from(response: &Value) -> PlanLimits {
    const LABEL: &str = "Claude Code · Claude plan";
    const URL: &str = "https://claude.ai/settings/usage";
    if response.get("rate_limits_available").and_then(Value::as_bool) != Some(true) {
        return unavailable("claudeCode", LABEL, "Claude Code is signed in with an API key or not signed in, so there are no plan limits to show.", Some(URL));
    }
    let Some(rl) = response.get("rate_limits").filter(|r| r.is_object()) else {
        return unavailable("claudeCode", LABEL, "Couldn't read Claude limits this time.", Some(URL));
    };
    let mut windows = vec![];
    for (key, name) in [("five_hour", "5-hour"), ("seven_day", "Weekly")] {
        if let Some(w) = rl.get(key) {
            if let Some(u) = w.get("utilization").and_then(Value::as_f64) {
                windows.push(LimitWindow { name: name.into(), used_percent: u.clamp(0.0, 100.0), resets_at: iso_secs(w.get("resets_at")) });
            }
        }
    }
    for m in rl.get("model_scoped").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(n), Some(u)) = (m.get("display_name").and_then(Value::as_str), m.get("utilization").and_then(Value::as_f64)) {
            windows.push(LimitWindow { name: format!("Weekly ({n})"), used_percent: u.clamp(0.0, 100.0), resets_at: iso_secs(m.get("resets_at")) });
        }
    }
    PlanLimits {
        provider: "claudeCode".into(),
        label: LABEL.into(),
        windows,
        plan_type: response.get("subscription_type").and_then(Value::as_str).map(str::to_owned),
        as_of: Some(Utc::now()),
        note: None,
        check_url: Some(URL.into()),
    }
}

/// Ask Claude Code for its plan limits through its SDK control protocol.
/// No model turn runs, so it costs nothing.
fn claude_limits() -> PlanLimits {
    const LABEL: &str = "Claude Code · Claude plan";
    let Some(claude) = crate::providers::find_on_path("claude") else {
        return unavailable("claudeCode", LABEL, "Install Claude Code to see Claude plan limits.", None);
    };
    let input = [
        serde_json::json!({ "type": "control_request", "request_id": "hub-init", "request": { "subtype": "initialize" } }).to_string(),
        serde_json::json!({ "type": "control_request", "request_id": "hub-usage", "request": { "subtype": "get_usage" } }).to_string(),
    ];
    let lines = run_cli(
        &claude,
        &["--output-format", "stream-json", "--verbose", "--input-format", "stream-json"],
        &input,
        std::time::Duration::from_secs(25),
        |l| l.contains("\"hub-usage\""),
    );
    let response = lines.into_iter().flatten().find_map(|l| {
        let v: Value = serde_json::from_str(&l).ok()?;
        (v.pointer("/response/request_id").and_then(Value::as_str) == Some("hub-usage")).then(|| v.pointer("/response/response").cloned())?
    });
    match response {
        Some(r) => claude_limits_from(&r),
        None => unavailable("claudeCode", LABEL, "Couldn't read Claude limits this time. Update Claude Code if this keeps happening.", Some("https://claude.ai/settings/usage")),
    }
}

/// Parse `agy usage --json`. Gemini and Claude/GPT are metered apart.
pub fn agy_limits_from(stdout: &str) -> Option<PlanLimits> {
    let v: Value = serde_json::from_str(stdout.trim()).ok()?;
    if v.get("status").and_then(Value::as_str) != Some("SUCCESS") {
        return None;
    }
    let mut windows = vec![];
    for g in v.pointer("/command/data/groups").and_then(Value::as_array).into_iter().flatten() {
        let group = g.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let group = group.strip_suffix(" models").or_else(|| group.strip_suffix(" Models")).unwrap_or(group);
        for b in g.get("buckets").and_then(Value::as_array).into_iter().flatten() {
            let Some(left) = b.get("remaining_fraction").and_then(Value::as_f64) else { continue };
            let window = match b.get("window").and_then(Value::as_str) {
                Some("5h") => "5-hour".to_owned(),
                Some("weekly") => "Weekly".to_owned(),
                Some(w) => w.to_owned(),
                None => b.get("name").and_then(Value::as_str).unwrap_or("quota").to_owned(),
            };
            let family = if group.is_empty() {
                let id = b.get("id").and_then(Value::as_str).unwrap_or("");
                if id.starts_with("gemini-") { "Gemini" } else if id.starts_with("3p-") { "Claude and GPT" } else { "Antigravity" }
            } else {
                group
            };
            windows.push(LimitWindow {
                name: format!("{family} {window}"),
                used_percent: ((1.0 - left) * 100.0).clamp(0.0, 100.0),
                resets_at: iso_secs(b.get("reset_time")),
            });
        }
    }
    (!windows.is_empty()).then(|| PlanLimits {
        provider: "antigravity".into(),
        label: "Antigravity · Google AI plan".into(),
        windows,
        plan_type: None,
        as_of: Some(Utc::now()),
        note: None,
        check_url: None,
    })
}

fn agy_limits() -> PlanLimits {
    const LABEL: &str = "Antigravity · Google AI plan";
    let Some(agy) = crate::providers::find_on_path("agy") else {
        return unavailable("antigravity", LABEL, "Install Antigravity to see its limits.", None);
    };
    let lines = run_cli(&agy, &["usage", "--json"], &[], std::time::Duration::from_secs(30), |_| false).unwrap_or_default();
    agy_limits_from(&lines.join("\n")).unwrap_or_else(|| {
        unavailable("antigravity", LABEL, "Couldn't read Antigravity limits. They need Antigravity 1.5.22 or newer and a Google sign-in (agy login).", None)
    })
}

/// Whether Antigravity is signed in, by asking it for its quota: that call
/// only succeeds with a working Google sign-in. `None` when it can't tell
/// (not installed, timed out). Its logs are no help: every run logs "not
/// logged into Antigravity" while it starts, even when signed in.
pub fn agy_signed_in() -> Option<bool> {
    let agy = crate::providers::find_on_path("agy")?;
    let lines = run_cli(&agy, &["usage", "--json"], &[], std::time::Duration::from_secs(30), |_| false)?;
    let out = lines.join("\n");
    if agy_limits_from(&out).is_some() {
        return Some(true);
    }
    let lower = out.to_lowercase();
    (lower.contains("not logged in") || lower.contains("agy login") || lower.contains("sign in")).then_some(false)
}

const GROK_LABEL: &str = "Grok Build · Grok plan";

/// Parse `grok usage --json`. Only what Grok itself says is shown: a share
/// it doesn't know stays unknown.
pub fn grok_limits_from(stdout: &str) -> Option<PlanLimits> {
    let v: Value = serde_json::from_str(stdout.trim()).ok()?;
    let say = |note| Some(unavailable("grok", GROK_LABEL, note, usage_page("grok")));
    match v.get("status").and_then(Value::as_str)? {
        "ok" => {}
        "managedByTeam" => return say("Your team manages this plan's limits, so Grok doesn't show them here."),
        "apiKey" => return say("Grok Build is signed in with an API key, so there are no plan limits to show."),
        _ => return say("Grok has no plan limits to show for this sign-in."),
    }
    let plan = v.get("plan").and_then(Value::as_str).map(str::to_owned);
    let Some(used) = v.get("usedPercent").and_then(Value::as_f64) else {
        let none = say("Grok didn't say how much of your plan is used.")?;
        return Some(PlanLimits { plan_type: plan, ..none });
    };
    let name = match v.get("period").and_then(Value::as_str) {
        Some("weekly") => "Weekly",
        Some("monthly") => "Monthly",
        _ => "Plan",
    };
    Some(PlanLimits {
        provider: "grok".into(),
        label: GROK_LABEL.into(),
        windows: vec![LimitWindow { name: name.into(), used_percent: used.clamp(0.0, 100.0), resets_at: iso_secs(v.get("resetsAt")) }],
        plan_type: plan,
        as_of: Some(Utc::now()),
        note: None,
        check_url: usage_page("grok").map(str::to_owned),
    })
}

/// Grok's answer to `_x.ai/billing`, the second request it was sent.
fn billing_answer(line: &str) -> Option<Value> {
    serde_json::from_str::<Value>(line).ok().filter(|v| v.get("id") == Some(&Value::from(2)) && v.get("method").is_none())
}

/// Parse that answer. As above, a share it leaves out stays unknown.
pub fn grok_billing_from(answer: &Value) -> Option<PlanLimits> {
    let r = answer.get("result")?;
    let config = r.get("config").filter(|c| c.is_object())?;
    let period = config.get("currentPeriod");
    let kind = period.and_then(|p| p.get("type")).and_then(Value::as_str).unwrap_or_default();
    grok_limits_from(
        &serde_json::json!({
            "status": "ok",
            "plan": r.get("subscription_tier").and_then(Value::as_str).filter(|t| !t.is_empty()).map(|t| t.replace('_', " ")),
            "period": if kind.ends_with("WEEKLY") { Some("weekly") } else if kind.ends_with("MONTHLY") { Some("monthly") } else { None },
            "usedPercent": config.get("creditUsagePercent"),
            "resetsAt": period.and_then(|p| p.get("end")),
        })
        .to_string(),
    )
}

/// The last line of one JSON object, printed on a single line or on several.
/// (Grok's background service may hold the output open after it.)
fn ends_json(line: &str) -> bool {
    line.starts_with('}') || line.starts_with('{') && line.trim_end().ends_with('}')
}

fn grok_limits() -> PlanLimits {
    if crate::providers::find_on_path("grok").is_none() {
        return unavailable("grok", GROK_LABEL, "Install Grok Build to see its limits.", None);
    }
    let ask = |args: &[&str], input: &[String], done: fn(&str) -> bool| {
        crate::providers::grok_tool(args).and_then(|c| run_command(c, input, std::time::Duration::from_secs(30), done)).unwrap_or_default()
    };
    let limits = grok_limits_from(&ask(&["usage", "--json"], &[], ends_json).join("\n")).or_else(|| {
        let input = [
            serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1, "clientCapabilities": {} } }).to_string(),
            serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "_x.ai/billing", "params": {} }).to_string(),
        ];
        ask(&["agent", "stdio"], &input, |l| billing_answer(l).is_some()).iter().find_map(|l| billing_answer(l)).and_then(|v| grok_billing_from(&v))
    });
    limits.unwrap_or_else(|| {
        unavailable("grok", GROK_LABEL, "Couldn't read Grok's limits this time. They need Grok Build 1.0.122 or newer and a sign-in.", usage_page("grok"))
    })
}

/// Plan limits for the given plan providers (see `PLAN_PROVIDERS`), as far
/// as each one reports them. Only the tools asked for are started, so nobody
/// sees cards for AIs they don't have.
pub fn plan_limits(providers: &[&str]) -> Vec<PlanLimits> {
    let want = |p: &str| providers.contains(&p);
    let claude = want("claudeCode").then(|| std::thread::spawn(|| probe("claudeCode", claude_limits)));
    let agy = want("antigravity").then(|| std::thread::spawn(|| probe("antigravity", agy_limits)));
    let grok = want("grok").then(|| std::thread::spawn(|| probe("grok", grok_limits)));
    let mut out = vec![];
    if let Some(c) = claude {
        out.push(c.join().unwrap_or_else(|_| unavailable("claudeCode", "Claude Code · Claude plan", "Couldn't read Claude limits.", None)));
    }
    if want("codex") {
        out.push(codex_plan_limits());
    }
    if let Some(a) = agy {
        out.push(a.join().unwrap_or_else(|_| unavailable("antigravity", "Antigravity · Google AI plan", "Couldn't read Antigravity limits.", None)));
    }
    if let Some(g) = grok {
        out.push(g.join().unwrap_or_else(|_| unavailable("grok", GROK_LABEL, "Couldn't read Grok's limits.", None)));
    }
    out
}

fn codex_plan_limits() -> PlanLimits {
    let codex_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".codex")));
    codex_home
        .and_then(|h| codex_limits(&h.join("sessions")))
        .filter(|p| p.as_of.is_none_or(|t| t.timestamp() > crate::disconnect::codex_since()))
        .unwrap_or(PlanLimits {
            provider: "codex".into(),
            label: "Codex · ChatGPT plan".into(),
            windows: vec![],
            plan_type: None,
            as_of: None,
            note: Some("Limits show up after your first Codex turn.".into()),
            check_url: None,
        })
}

fn newest_child(dir: &Path, want_dir: bool) -> Vec<PathBuf> {
    let mut items: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|it| it.flatten().map(|e| e.path()).filter(|p| p.is_dir() == want_dir).collect())
        .unwrap_or_default();
    items.sort();
    items.reverse();
    items
}

/// The newest rate-limit snapshot in Codex's session logs
/// (`sessions/YYYY/MM/DD/rollout-*.jsonl`).
pub fn codex_limits(sessions: &Path) -> Option<PlanLimits> {
    let mut files = vec![];
    'outer: for y in newest_child(sessions, true) {
        for m in newest_child(&y, true) {
            for d in newest_child(&m, true) {
                let mut f: Vec<PathBuf> = newest_child(&d, false)
                    .into_iter()
                    .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                    .collect();
                f.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
                files.extend(f);
                if files.len() >= 5 {
                    break 'outer;
                }
            }
        }
    }
    for file in files.into_iter().take(5) {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        for line in text.lines().rev() {
            if !line.contains("rate_limits") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let Some(rl) = v.pointer("/payload/rate_limits").filter(|r| r.is_object()) else { continue };
            let mut windows = vec![];
            for key in ["primary", "secondary"] {
                let Some(w) = rl.get(key).filter(|w| w.is_object()) else { continue };
                let Some(used) = w.get("used_percent").and_then(Value::as_f64) else { continue };
                let mins = w.get("window_minutes").and_then(Value::as_u64);
                let name = match mins {
                    Some(300) => "5-hour".to_owned(),
                    Some(10080) => "Weekly".to_owned(),
                    Some(m) if m % 60 == 0 => format!("{}-hour", m / 60),
                    Some(m) => format!("{m}-minute"),
                    None => key.to_owned(),
                };
                windows.push(LimitWindow { name, used_percent: used.clamp(0.0, 100.0), resets_at: w.get("resets_at").and_then(Value::as_i64) });
            }
            if windows.is_empty() {
                continue;
            }
            let as_of = v.get("timestamp").and_then(Value::as_str).and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc));
            // Codex only writes this snapshot during a turn. A window whose
            // reset time has passed since then has started over, so show 0%
            // instead of yesterday's number.
            let now = Utc::now().timestamp();
            let mut reset_since = false;
            for w in &mut windows {
                if w.resets_at.is_some_and(|t| t <= now) {
                    w.used_percent = 0.0;
                    w.resets_at = None;
                    reset_since = true;
                }
            }
            let note = reset_since.then(|| "A limit has reset since your last Codex turn, so it shows 0% until Codex runs again.".to_owned());
            return Some(PlanLimits {
                provider: "codex".into(),
                label: "Codex · ChatGPT plan".into(),
                windows,
                plan_type: rl.get("plan_type").and_then(Value::as_str).map(str::to_owned),
                as_of,
                note,
                check_url: None,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usage_adds_cost_deltas_and_tokens() {
        let mut u = Usage::default();
        u.apply_update(&json!({ "sessionUpdate": "usage_update", "used": 53000, "size": 200000, "cost": { "amount": 0.04, "currency": "USD" } }));
        u.apply_update(&json!({ "used": 60000, "size": 200000, "cost": { "amount": 0.10, "currency": "USD" } }));
        assert!((u.cost - 0.10).abs() < 1e-9);
        assert_eq!((u.context_used, u.context_size), (Some(60000), Some(200000)));
        // A new session reports cost from zero again.
        u.session_cost = 0.0;
        u.apply_update(&json!({ "used": 1000, "size": 200000, "cost": { "amount": 0.02, "currency": "USD" } }));
        assert!((u.cost - 0.12).abs() < 1e-9);
        u.apply_turn(Some(&json!({ "inputTokens": 1200, "outputTokens": 300 })));
        u.apply_turn(Some(&json!({ "prompt_tokens": 10, "completion_tokens": 5 })));
        u.apply_turn(None);
        assert_eq!((u.turns, u.input_tokens, u.output_tokens, u.tokens_today), (3, 1210, 305, 1515));
    }

    #[test]
    fn usage_from_other_agents() {
        // An agent that reports only a total.
        let mut u = Usage::default();
        u.apply_turn(Some(&json!({ "totalTokens": 900 })));
        assert_eq!((u.input_tokens, u.output_tokens, u.unsplit_tokens, u.tokens_today), (0, 0, 900, 900));
        assert_eq!(u.context_used, None);
        // OpenRouter-style reply: per-turn cost and context estimate.
        let mut o = Usage::default();
        o.apply_turn(Some(&json!({ "prompt_tokens": 1000, "completion_tokens": 200, "total_tokens": 1200, "cost": 0.003 })));
        o.apply_turn(Some(&json!({ "prompt_tokens": 1500, "completion_tokens": 100, "total_tokens": 1600, "cost": 0.002 })));
        assert_eq!((o.context_used, o.context_size), (Some(1600), None));
        assert!((o.cost - 0.005).abs() < 1e-9);
        assert_eq!(o.currency.as_deref(), Some("USD"));
        // Ollama: no cost, so none is shown.
        let mut l = Usage::default();
        l.apply_turn(Some(&json!({ "prompt_tokens": 50, "completion_tokens": 10, "total_tokens": 60 })));
        assert_eq!((l.cost, l.currency.clone(), l.context_used), (0.0, None, Some(60)));
    }

    #[test]
    fn plan_cards_only_for_plan_agents() {
        assert_eq!(plan_provider(&Provider::Codex), Some("codex"));
        assert_eq!(plan_provider(&Provider::Grok), Some("grok"));
        assert_eq!(plan_provider(&Provider::OpenAiCompatible { base_url: "http://localhost:11434/v1".into(), api_key_env: None }), None);
        assert_eq!(plan_provider(&Provider::CustomAcp { command: "x".into(), args: vec![] }), None);
        assert!(plan_limits(&[]).is_empty(), "no plan agents, no cards, no CLIs started");
    }

    #[test]
    fn parses_claude_get_usage() {
        let r = json!({ "subscription_type": "max", "rate_limits_available": true, "rate_limits": {
            "five_hour": { "utilization": 41.0, "resets_at": "2026-12-14T20:00:00Z" },
            "seven_day": { "utilization": 18.5, "resets_at": "2026-12-19T00:00:00Z" },
            "model_scoped": [{ "display_name": "Fable", "utilization": 7.0, "resets_at": null }] } });
        let l = claude_limits_from(&r);
        assert_eq!(l.plan_type.as_deref(), Some("max"));
        assert_eq!(l.windows.len(), 3);
        assert_eq!((l.windows[0].name.as_str(), l.windows[0].used_percent), ("5-hour", 41.0));
        assert_eq!(l.windows[0].resets_at, Some(1797278400));
        assert_eq!(l.windows[2].name, "Weekly (Fable)");
        let none = claude_limits_from(&json!({ "rate_limits_available": false, "rate_limits": null }));
        assert!(none.windows.is_empty() && none.note.is_some());
    }

    #[test]
    fn parses_agy_usage() {
        let out = json!({ "status": "SUCCESS", "command": { "name": "usage", "data": { "groups": [
            { "name": "Gemini models", "buckets": [
                { "id": "gemini-5h", "window": "5h", "remaining_fraction": 0.75, "reset_time": "2026-12-14T20:00:00Z" },
                { "id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.9, "reset_time": "1970-01-01T00:00:00Z" } ] },
            { "name": "Claude and GPT models", "buckets": [ { "id": "3p-5h", "window": "5h", "remaining_fraction": 0.5 } ] } ] } } }).to_string();
        let l = agy_limits_from(&out).unwrap();
        assert_eq!(l.windows[0], LimitWindow { name: "Gemini 5-hour".into(), used_percent: 25.0, resets_at: Some(1797278400) });
        assert_eq!(l.windows[1].resets_at, None, "an untouched bucket reports the epoch");
        assert!((l.windows[1].used_percent - 10.0).abs() < 1e-9);
        assert_eq!(l.windows[2].name, "Claude and GPT 5-hour");
        assert!(agy_limits_from(r#"{"status":"ERROR"}"#).is_none());
    }

    #[test]
    fn parses_grok_usage() {
        // As in Grok Build's own guide.
        let out = json!({ "status": "ok", "plan": "Pro", "period": "weekly", "usedPercent": 42.5, "resetsAt": "2026-12-19T00:00:00Z",
            "payAsYouGo": { "mode": "disabled" }, "partialFailure": null });
        let l = grok_limits_from(&out.to_string()).unwrap();
        assert_eq!(l.windows, [LimitWindow { name: "Weekly".into(), used_percent: 42.5, resets_at: Some(1797638400) }]);
        assert_eq!((l.plan_type.as_deref(), l.note), (Some("Pro"), None));
        // What Grok doesn't know is never shown as a number.
        let l = grok_limits_from(&json!({ "status": "ok", "plan": "Free", "period": null, "usedPercent": null, "resetsAt": null }).to_string()).unwrap();
        assert!(l.windows.is_empty() && l.note.is_some() && l.check_url.is_some() && l.plan_type.as_deref() == Some("Free"));
        for status in ["managedByTeam", "apiKey", "modelEndpoint", "selfMetered", "noBillingData"] {
            let l = grok_limits_from(&json!({ "status": status }).to_string()).unwrap();
            assert!(l.windows.is_empty() && l.note.is_some(), "{status}");
        }
        // Printed on one line, or indented over several.
        assert!(ends_json(&out.to_string()));
        assert_eq!(serde_json::to_string_pretty(&out).unwrap().lines().position(ends_json), Some(serde_json::to_string_pretty(&out).unwrap().lines().count() - 1));
        // The standard build's agent mode says the same in other words.
        let billing = json!({ "jsonrpc": "2.0", "id": 2, "result": { "subscription_tier": "super_grok", "config": { "creditUsagePercent": 12.5,
            "currentPeriod": { "type": "USAGE_PERIOD_TYPE_WEEKLY", "start": "2026-12-12T00:00:00.000+00:00", "end": "2026-12-19T00:00:00.000+00:00" } } } });
        let l = grok_billing_from(&billing_answer(&billing.to_string()).unwrap()).unwrap();
        assert_eq!(l.windows, [LimitWindow { name: "Weekly".into(), used_percent: 12.5, resets_at: Some(1797638400) }]);
        assert_eq!(l.plan_type.as_deref(), Some("super grok"));
        let l = grok_billing_from(&json!({ "id": 2, "result": { "config": {} } })).unwrap();
        assert!(l.windows.is_empty() && l.note.is_some());
        assert!(grok_billing_from(&json!({ "id": 2, "error": { "code": -32000, "message": "Authentication required" } })).is_none());
        assert!(billing_answer(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#).is_none());
        assert!(grok_limits_from("").is_none() && grok_limits_from("Error: Not signed in.").is_none());
    }

    /// The real tool with your own sign-in, started as the app does.
    #[test]
    #[ignore = "needs Grok Build, signed in"]
    fn real_grok_tells_its_limits() {
        let l = grok_limits();
        println!("windows: {:?}, plan: {:?}, note: {:?}", l.windows, l.plan_type, l.note);
        assert!(l.as_of.is_some(), "no limits read");
    }

    #[test]
    fn reads_codex_limits_from_session_logs() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let day = root.join("2026/12/14");
        std::fs::create_dir_all(&day).unwrap();
        let line = json!({ "timestamp": "2026-12-14T17:00:00Z", "type": "event_msg", "payload": { "type": "token_count", "info": null,
            "rate_limits": { "primary": { "used_percent": 32.0, "window_minutes": 300, "resets_at": 4102444800i64 },
                             "secondary": { "used_percent": 12.5, "window_minutes": 10080, "resets_at": 1797700000 }, "plan_type": "plus" } } });
        std::fs::write(day.join("rollout-a.jsonl"), format!("{{\"type\":\"session_meta\"}}\n{line}\n{{\"type\":\"other\"}}\n")).unwrap();
        let l = codex_limits(&root).unwrap();
        assert_eq!(l.windows[0], LimitWindow { name: "5-hour".into(), used_percent: 32.0, resets_at: Some(4102444800) });
        assert_eq!(l.windows[1].name, "Weekly");
        // The weekly window's reset time (1797700000) is still ahead, the 5-hour
        // one above is far ahead; a window whose reset passed shows 0%.
        let old = json!({ "timestamp": "2026-12-14T18:00:00Z", "payload": { "rate_limits": {
            "primary": { "used_percent": 40.0, "window_minutes": 300, "resets_at": 1000 } } } });
        std::fs::write(day.join("rollout-b.jsonl"), format!("{old}\n")).unwrap();
        let l2 = codex_limits(&root).unwrap();
        assert_eq!(l2.windows[0].used_percent, 0.0);
        assert!(l2.note.is_some());
        assert_eq!(l.plan_type.as_deref(), Some("plus"));
        assert!(codex_limits(&root.join("missing")).is_none());
    }
}
