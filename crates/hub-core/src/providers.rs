use crate::model::{AgentConfig, Provider};

/// How to start an ACP agent process.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub command: String,
    pub args: Vec<String>,
    /// Environment variables to remove so the harness uses your plan login
    /// instead of billing a paid API key by accident.
    pub env_remove: Vec<String>,
    /// Environment variables to set.
    pub env: Vec<(String, String)>,
}

/// Returns the launch command for ACP providers, or `None` for providers the
/// hub runs itself (OpenAI-compatible endpoints).
///
/// Prerequisites on your machine (each signed in once, interactively):
/// - Claude Code: `claude` signed in with your Claude plan; the adapter is
///   fetched with npx.
/// - Codex: `codex login` with your ChatGPT account; adapter fetched with npx.
/// - Antigravity: `agy login` with your Google account.
/// - Grok Build: `grok login` with your Grok account.
pub fn launch_spec(provider: &Provider) -> Option<LaunchSpec> {
    match provider {
        Provider::ClaudeCode => Some(LaunchSpec {
            command: "npx".into(),
            args: vec!["-y".into(), crate::connectors::package("claudeCode")?],
            env_remove: vec!["ANTHROPIC_API_KEY".into()],
            // The Claude account's own connectors stay off unless a project
            // turns them on (see `without_account_connectors_off`).
            env: std::iter::once((ACCOUNT_CONNECTORS_ENV.to_owned(), "false".to_owned()))
                .chain(crate::connect::claude_path().map(|p| ("PATH".to_owned(), p)))
                .collect(),
        }),
        Provider::Codex => Some(LaunchSpec {
            command: "npx".into(),
            args: vec!["-y".into(), crate::connectors::package("codex")?],
            env_remove: vec!["OPENAI_API_KEY".into()],
            env: vec![],
        }),
        Provider::Antigravity => Some(LaunchSpec {
            command: "agy".into(),
            args: vec!["acp".into()],
            env_remove: vec![],
            env: vec![],
        }),
        Provider::Grok => Some(grok_spec(&["agent", "stdio"])),
        Provider::CustomAcp { command, args } => {
            let mut env: Vec<(String, String)> = crate::sandbox::GROK_NO_UPLOADS.map(|(k, v)| (k.into(), v.into())).into();
            // OpenCode changes and deletes files without asking unless told
            // to ask; asking lets the hub apply the project's rules.
            if crate::sandbox::own_names(provider).iter().any(|n| n == "opencode" || n == "opencode-ai") {
                env.push(("OPENCODE_PERMISSION".into(), OPENCODE_ASKS.into()));
            }
            Some(LaunchSpec { command: command.clone(), args: args.clone(), env_remove: vec![], env })
        }
        Provider::OpenAiCompatible { .. } => None,
    }
}

/// Grok with these arguments. No paid key, and nothing set for the owner's own
/// Grok (`GROK_…` can change its settings) gets in.
fn grok_spec(args: &[&str]) -> LaunchSpec {
    let set = std::env::vars_os().filter_map(|(k, _)| k.into_string().ok()).filter(|k| k.starts_with("GROK_"));
    LaunchSpec { command: "grok".into(), args: args.iter().map(|a| (*a).to_owned()).collect(), env_remove: set.chain(["XAI_API_KEY".to_owned()]).collect(), env: vec![] }
}

/// OpenCode's permission settings: reading is fine; ask before anything else
/// (changes, commands, web pages, the owner's own MCP tools, other folders).
pub const OPENCODE_ASKS: &str = r#"{"*":"ask","read":"allow","glob":"allow","grep":"allow","list":"allow","edit":"ask","bash":"ask","webfetch":"ask","websearch":"ask","external_directory":"ask"}"#;

/// For a read-only session: OpenCode refuses those itself, tells the model
/// so and carries on (a refused question would end its turn).
pub fn deny_changes(spec: &mut LaunchSpec) {
    for (k, v) in &mut spec.env {
        if k == "OPENCODE_PERMISSION" {
            *v = OPENCODE_ASKS.replace("\"ask\"", "\"deny\"");
        }
    }
}

/// Codex with as little as it can be started with, for a session that may only
/// talk: no shell, pictures or web, and it has to ask before changing a file.
pub fn codex_talk_env() -> [(String, String); 2] {
    let config = r#"{"features":{"shell_tool":false,"view_image":false},"web_search":"disabled"}"#;
    [("INITIAL_AGENT_MODE".into(), "read-only".into()), ("CODEX_CONFIG".into(), config.into())]
}

/// Claude Code's switch for the connectors on the signed-in Claude account.
pub const ACCOUNT_CONNECTORS_ENV: &str = "ENABLE_CLAUDEAI_MCP_SERVERS";

/// Claude Code's built-in tools that reach the signed-in claude.ai account:
/// publishing pages (Artifact and friends), syncing with claude.ai/design
/// (DesignSync) and cloud scheduled tasks (RemoteTrigger). Like the account's
/// connectors they reach outside the Mac, so they stay off unless a project
/// turns account connectors on.
pub const CLAUDE_ACCOUNT_TOOLS: [&str; 6] = ["Artifact", "ArtifactComments", "ArtifactData", "ArtifactCheck", "DesignSync", "RemoteTrigger"];

/// The Claude tools to switch off for a project (none when it allows the
/// account's connectors).
pub fn account_tools_off(account_connectors: bool) -> Vec<String> {
    if account_connectors {
        vec![]
    } else {
        CLAUDE_ACCOUNT_TOOLS.iter().map(|t| t.to_string()).collect()
    }
}

/// Let a Claude agent load the account's connectors again (a project that
/// turned them on).
pub fn allow_account_connectors(spec: &mut LaunchSpec) {
    spec.env.retain(|(k, _)| k != ACCOUNT_CONNECTORS_ENV);
}

/// Extra `session/new` params for a chat-only session, or `None` when the
/// agent can't run that way. Claude Code's ACP adapter takes a replacement
/// system prompt and SDK options: no built-in tools and no setting sources
/// (so no CLAUDE.md, hooks, plugins or MCP servers from settings). Codex and
/// Antigravity only let a client append to their own prompt, so they have no
/// equivalent.
/// A readable model name: "opus" -> "Opus 5.6", "gpt-6.3-astra" -> "GPT-6.3 Astra",
/// "gemini-4-neon" -> "Gemini 4 Neon", "claude-opus-5-5" -> "Claude Opus 5.5".
/// Labels for model aliases ("opus" is "Opus 5.6" today), taken from what
/// the CLI lists, so a new version shows its own number.
static ALIAS_LABELS: std::sync::RwLock<Option<std::collections::HashMap<String, String>>> = std::sync::RwLock::new(None);

pub fn set_alias_labels(map: std::collections::HashMap<String, String>) {
    *ALIAS_LABELS.write().unwrap() = Some(map);
}

pub fn model_label(provider: &Provider, model: Option<&str>) -> String {
    let m = model.map(str::trim).unwrap_or("");
    if matches!(provider, Provider::ClaudeCode) {
        if let Some(l) = ALIAS_LABELS.read().unwrap().as_ref().and_then(|a| a.get(m)) {
            return l.clone();
        }
    }
    let m = m.trim_end_matches("[1m]");
    // Claude Code's own ids don't need the "Claude" prefix: "Fable 5.2".
    let m = if matches!(provider, Provider::ClaudeCode) { m.strip_prefix("claude-").unwrap_or(m) } else { m };
    let fixed = match m {
        "" | "default" => return format!("{} default", label(provider).split(" (").next().unwrap_or("Agent")),
        "opus" => Some("Opus 5.6"),
        "sonnet" => Some("Sonnet 5.6"),
        "haiku" => Some("Haiku 5.5"),
        "fable" => Some("Fable 5.2"),
        _ => None,
    };
    if let Some(f) = fixed {
        return f.into();
    }
    let parts: Vec<&str> = m.split(['-', '_']).filter(|p| !p.is_empty()).collect();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < parts.len() {
        let p = parts[i];
        if p.chars().all(|c| c.is_ascii_digit()) {
            // Join runs of plain numbers into a version: 5-5 -> 5.5.
            let mut v = p.to_owned();
            while i + 1 < parts.len() && parts[i + 1].chars().all(|c| c.is_ascii_digit()) {
                i += 1;
                v.push('.');
                v.push_str(parts[i]);
            }
            match out.last_mut() {
                Some(last) if last == "GPT" => {
                    last.push('-');
                    last.push_str(&v);
                }
                _ => out.push(v),
            }
        } else if p.eq_ignore_ascii_case("gpt") {
            out.push("GPT".into());
        } else if p.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            // "6.3" style versions.
            match out.last_mut() {
                Some(last) if last == "GPT" => {
                    last.push('-');
                    last.push_str(p);
                }
                _ => out.push(p.into()),
            }
        } else {
            let mut c = p.chars();
            out.push(c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default());
        }
        i += 1;
    }
    out.join(" ")
}

/// The explicit model a plan agent starts on, so nothing shows as "default".
pub fn default_model(provider: &Provider) -> Option<&'static str> {
    match provider {
        Provider::ClaudeCode => Some("opus"),
        Provider::Codex => Some("gpt-6.3-astra"),
        Provider::Antigravity => Some("gemini-4-neon"),
        Provider::Grok => Some("grok-4.7"),
        _ => None,
    }
}

/// An agent's name: its model and effort, e.g. "Opus 5.5 · max".
pub fn agent_label(config: &AgentConfig) -> String {
    let mut s = model_label(&config.provider, config.model.as_deref());
    if let Some(e) = config.effort.as_deref().filter(|e| !e.is_empty()) {
        s.push_str(" · ");
        s.push_str(e);
    }
    s
}

pub fn chat_only_params(provider: &Provider, system_prompt: &str) -> Option<serde_json::Value> {
    match provider {
        Provider::ClaudeCode => Some(serde_json::json!({
            "systemPrompt": { "mode": "override", "content": [ { "type": "text", "text": system_prompt } ] },
            "_meta": { "claudeCode": { "options": { "tools": [], "settingSources": [] } } }
        })),
        _ => None,
    }
}

/// Like [`chat_only_params`], but with Claude Code's read-only tools (Read,
/// Grep, Glob), so a Council seat can check the work before it votes.
pub fn read_only_params(provider: &Provider, system_prompt: &str) -> Option<serde_json::Value> {
    let mut v = chat_only_params(provider, system_prompt)?;
    v["_meta"]["claudeCode"]["options"]["tools"] = serde_json::json!(["Read", "Grep", "Glob"]);
    Some(v)
}

/// Human label for the UI.
pub fn label(provider: &Provider) -> &'static str {
    match provider {
        Provider::ClaudeCode => "Claude Code",
        Provider::Codex => "Codex",
        Provider::Antigravity => "Antigravity",
        Provider::Grok => "Grok Build",
        Provider::CustomAcp { .. } => "Custom ACP agent",
        Provider::OpenAiCompatible { .. } => "OpenAI-compatible",
    }
}

/// A full Claude id ("claude-opus-5-5") whose family's short name ("opus")
/// now stands for another version.
pub(crate) fn other_version(model: &str) -> bool {
    let family = model.strip_prefix("claude-").and_then(|r| r.split('-').next());
    let name = |m: &str| model_label(&Provider::ClaudeCode, Some(m));
    family.is_some_and(|f| name(model) != name(f))
}

/// What the hub found on this computer for one of the official agents.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detected {
    /// Matches `Provider`'s `kind`: claudeCode, codex, antigravity, grok.
    pub kind: &'static str,
    pub label: &'static str,
    pub plan: &'static str,
    pub installed: bool,
    pub version: Option<String>,
    /// `Some(true)` signed in, `Some(false)` not signed in, `None` can't tell.
    pub signed_in: Option<bool>,
    /// Something else that's missing, like Node.js for the connector.
    pub missing: Option<String>,
    /// The owner disconnected it here. Nothing else was asked about it.
    pub disconnected: bool,
}

impl Detected {
    pub fn ready(&self) -> bool {
        !self.disconnected && self.installed && self.signed_in != Some(false) && self.missing.is_none()
    }
}

/// The kinds that were ready at the last look.
static READY: std::sync::RwLock<Option<Vec<&'static str>>> = std::sync::RwLock::new(None);

/// The kinds that are ready, from the last look (or a first one now).
pub async fn ready_kinds() -> Vec<&'static str> {
    if READY.read().unwrap().is_none() {
        detect().await;
    }
    READY.read().unwrap().clone().unwrap_or_default()
}

/// Find a program on PATH.
pub fn find_on_path(cmd: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(cmd)).find(|p| p.is_file())
}

/// Whether a command's program is there: a path, or a name found on PATH.
pub(crate) fn is_installed(command: &str) -> bool {
    if command.contains('/') { std::path::Path::new(command).is_file() } else { find_on_path(command).is_some() }
}

pub(crate) async fn version_of(cmd: &str) -> Option<String> {
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::process::Command::new(cmd).arg("--version").output(),
    )
    .await
    .ok()?
    .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty())
}

fn home_file(rel: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(rel))
}

/// Ask the CLI itself whether it is signed in: `claude auth status` prints
/// JSON with "loggedIn"; `codex login status` says "Logged in…".
async fn cli_signed_in(cmd: &str, args: &[&str]) -> Option<bool> {
    let path = find_on_path(cmd)?;
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        tokio::process::Command::from(crate::sandbox::walled_tool(&path, args, &std::env::temp_dir())).stdin(std::process::Stdio::null()).output(),
    )
    .await
    .ok()?
    .ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim()) {
        return v.get("loggedIn").and_then(serde_json::Value::as_bool);
    }
    let t = text.to_lowercase();
    if t.contains("not logged in") || t.contains("logged out") {
        Some(false)
    } else if t.contains("logged in") {
        Some(true)
    } else {
        None
    }
}

pub(crate) const STOPPED: &str = "It stopped unexpectedly.";

/// A raw agent error in plain words, with what to do about it.
pub fn plain_error(provider: &Provider, err: &str) -> String {
    let e = err.to_lowercase();
    if e.contains(crate::acp::CLOSED) {
        return format!("{STOPPED} Send it a message to start it again.");
    }
    let who = label(provider).split(" (").next().unwrap_or("The agent");
    if provider.is_added() {
        return if e.contains(" 401") || e.contains(" 403") || e.contains("unauthorized") || e.contains("authentication required") {
            match provider {
                Provider::OpenAiCompatible { .. } => "It didn't accept the key. Check the key for this AI under Connections.".into(),
                _ => "It needs you to sign in first. Sign in with its own program in Terminal, then try again.".into(),
            }
        } else if e.contains(" 429") || e.contains("rate limit") || e.contains("quota") {
            "It has hit its usage limit for now. Try again later or pick another model.".into()
        } else if e.contains("error sending request") || e.contains("connection refused") {
            "Nothing is answering at its address. Check that it's running, then try again.".into()
        } else if e.contains("is it installed and on path") {
            "Its command wasn't found. Check that it's installed and typed right.".into()
        } else {
            err.to_owned()
        };
    }
    if e.contains("authentication required") || e.contains("not logged in") || e.contains("unauthorized") || e.contains("401") || e.contains("login required") {
        return format!("{who} needs you to sign in again. Use Sign in next to {who} under Connections, then try again.");
    }
    if e.contains("rate limit") || e.contains("usage limit") || e.contains("429") || e.contains("quota") {
        return format!("{who} has hit its usage limit for now. Try again later or pick another model.");
    }
    err.to_owned()
}

#[allow(dead_code)]
fn claude_signed_in() -> Option<bool> {
    let creds = home_file(".claude/.credentials.json").map(|p| p.is_file()).unwrap_or(false);
    let oauth = home_file(".claude.json")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.contains("\"oauthAccount\""))
        .unwrap_or(false);
    // On a Mac the token lives in the Keychain, so a missing file proves nothing.
    if creds || oauth { Some(true) } else { None }
}

fn codex_signed_in() -> Option<bool> {
    Some(home_file(".codex/auth.json").map(|p| p.is_file()).unwrap_or(false))
}

/// Each plan agent's command-line tool, by `Provider` kind.
pub const PLAN_CLIS: [(&str, &str); 4] = [("claudeCode", "claude"), ("codex", "codex"), ("antigravity", "agy"), ("grok", "grok")];

/// The command-line tool a plan agent runs, if `kind` is one.
pub fn plan_cli(kind: &str) -> Option<&'static str> {
    PLAN_CLIS.iter().find(|(k, _)| *k == kind).map(|(_, c)| *c)
}

/// Whether one of the official tools is signed in; `None` when it can't tell.
pub async fn signed_in(kind: &str) -> Option<bool> {
    match kind {
        "claudeCode" => cli_signed_in("claude", &["auth", "status"]).await.or_else(claude_signed_in),
        "codex" => cli_signed_in("codex", &["login", "status"]).await.or_else(codex_signed_in),
        "antigravity" => tokio::task::spawn_blocking(crate::usage::agy_signed_in).await.ok().flatten(),
        "grok" => grok_signed_in().await,
        _ => None,
    }
}

/// Grok with a quick question from the app itself. It starts the way its
/// agents do, with the same copy of the sign-in.
pub(crate) fn grok_tool(args: &[&str]) -> Option<std::process::Command> {
    let cwd = std::env::temp_dir();
    let (spec, provider) = (grok_spec(args), Provider::Grok);
    let spec = if crate::sandbox::available() {
        crate::sandbox::wrap_for(&spec, &cwd.display().to_string(), &Default::default(), &[], &[], &crate::sandbox::Access::for_agent(&provider, true))
    } else {
        crate::sandbox::unwalled(spec, &provider)
    }
    .ok()?;
    let mut c = std::process::Command::new(&spec.command);
    c.args(&spec.args).current_dir(&cwd);
    for k in &spec.env_remove {
        c.env_remove(k);
    }
    // After that: one of them is the app's own GROK_HOME.
    c.envs(spec.env);
    Some(c)
}

/// `grok models` says when nobody is signed in.
async fn grok_signed_in() -> Option<bool> {
    let mut c = tokio::process::Command::from(grok_tool(&["models"])?);
    c.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(std::time::Duration::from_secs(30), c.output()).await.ok()?.ok()?;
    grok_says(&format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

fn grok_says(text: &str) -> Option<bool> {
    let t = text.to_lowercase();
    if t.contains("not authenticated") || t.contains("not signed in") || t.contains("not logged in") {
        Some(false)
    } else {
        t.contains("grok-").then_some(true)
    }
}

/// Look for Claude Code, Codex, Antigravity and Grok Build: use the
/// official tools you already have, signed in with your plans. No API keys.
pub async fn detect() -> Vec<Detected> {
    let look = |kind: &'static str, label, plan| async move {
        let cmd = plan_cli(kind).unwrap_or(kind);
        let installed = find_on_path(cmd).is_some();
        let disconnected = crate::disconnect::is_off(kind);
        let (version, signed_in) = if installed && !disconnected { tokio::join!(version_of(cmd), signed_in(kind)) } else { (None, None) };
        let missing = (!crate::connect::node_ready(kind).await).then(|| "Node.js".to_owned());
        Detected { kind, label, plan, installed, version, signed_in, missing, disconnected }
    };
    let (a, b, c, d) = tokio::join!(
        look("claudeCode", "Claude Code", "Claude plan"),
        look("codex", "Codex", "ChatGPT plan"),
        look("antigravity", "Antigravity", "Google AI plan"),
        look("grok", "Grok Build", "Grok plan"),
    );
    let out = vec![a, b, c, d];
    *READY.write().unwrap() = Some(out.iter().filter(|d| d.ready()).map(|d| d.kind).collect());
    out
}

#[cfg(test)]
mod label_tests {
    use super::*;
    #[test]
    fn publishing_tools_stay_off_with_the_connectors() {
        let off = account_tools_off(false);
        assert!(["Artifact", "DesignSync", "RemoteTrigger"].iter().all(|t| off.iter().any(|o| o == t)));
        assert!(account_tools_off(true).is_empty());
    }

    #[test]
    fn grok_tells_when_nobody_is_signed_in() {
        assert_eq!(grok_says("You are not authenticated.\n"), Some(false));
        assert_eq!(grok_says("Available models:\n* grok-4.7 (default)\n"), Some(true));
        assert_eq!(grok_says("couldn't connect"), None);
    }

    #[test]
    fn readable_model_labels() {
        let c = Provider::ClaudeCode;
        assert_eq!(model_label(&c, Some("opus")), "Opus 5.6");
        assert_eq!(model_label(&c, Some("claude-fable-5-2[1m]")), "Fable 5.2");
        assert!(other_version("claude-opus-5-5"));
        assert!(!other_version("claude-opus-5-6") && !other_version("claude-fable-5-2") && !other_version("opus"));
        assert_eq!(model_label(&Provider::Codex, Some("gpt-6.3-astra")), "GPT-6.3 Astra");
        assert_eq!(model_label(&Provider::Antigravity, Some("gemini-4-neon")), "Gemini 4 Neon");
        assert_eq!(model_label(&Provider::Antigravity, Some("claude-opus-5-5")), "Claude Opus 5.5");
        assert_eq!(model_label(&Provider::Codex, Some("gpt-5.6-luna")), "GPT-5.6 Luna");
        assert_eq!(model_label(&Provider::Grok, Some("grok-4.7")), "Grok 4.7");
        assert_eq!(model_label(&Provider::Grok, None), "Grok Build default");
    }
}
