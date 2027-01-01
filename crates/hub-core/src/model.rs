use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub type Id = Uuid;

/// A project is the top level: it owns a working folder and a team of agents.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: Id,
    pub name: String,
    /// Folder the project's agents work in.
    pub folder: String,
    #[serde(default)]
    pub settings: ProjectSettings,
    pub created_at: DateTime<Utc>,
}

/// The moments that can pull you in.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepIn {
    /// The lead's split of the work (only with "Show me the plan first" on).
    Assign,
    /// The lead asks you something.
    Question,
    /// An agent repeating itself.
    Stuck,
    Risky,
    /// A protected folder was touched: a notice, nothing to decide.
    Blocked,
    /// An agent suggests adding something to your About me note.
    Suggestion,
}

impl StepIn {
    /// Whether this moment stops for you in a project with these settings.
    /// Only the split can go through on its own; everything else is yours.
    pub fn stops(self, s: &ProjectSettings) -> bool {
        match self {
            StepIn::Assign => s.approve_split,
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoneItem {
    pub text: String,
    #[serde(default)]
    pub checked: bool,
}

/// What an agent may need your OK for, and you can allow for a whole project.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    /// Sending a sound file to Google or OpenAI, whose models listen to it.
    SendAudio,
    /// Deleting files (the wall keeps this to folders the project may change).
    Delete,
    /// Sending something off the computer: git push, publishing, uploads.
    SendOut,
}

impl Action {
    pub const ALL: [Action; 3] = [Action::SendAudio, Action::Delete, Action::SendOut];

    pub fn words(self) -> &'static str {
        match self {
            Action::SendAudio => "sending sound files to Google or OpenAI",
            Action::Delete => "deleting files",
            Action::SendOut => "sending things off this Mac (git push, publishing, uploads)",
        }
    }
}

/// How often agents ask you.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Approvals {
    /// Full access: agents go ahead without asking. The wall, protected
    /// folders and the read-only rule stay as they are.
    #[serde(default)]
    pub full: bool,
    /// With full access off: what you allowed for this whole project.
    #[serde(default)]
    pub allowed: Vec<Action>,
}

/// Team rules the lead's split is checked against and every agent is given.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TeamRules {
    /// AIs the owner added (OpenAI-compatible, custom ACP) are read-only,
    /// whatever trust they were given. The hub and the wall enforce it.
    #[serde(default = "yes")]
    pub free_agents_read_only: bool,
    /// Pause the run when a plan limit passes 90%.
    #[serde(default = "yes")]
    pub stop_near_limit: bool,
    /// Your own rules in plain words; given to the lead and every agent.
    #[serde(default)]
    pub custom: Vec<String>,
    /// Extra protected folders for this project (on top of the app-wide list).
    #[serde(default)]
    pub protected: Vec<String>,
    /// This project's "no access" folders: not even read.
    #[serde(default)]
    pub hidden: Vec<String>,
}

impl TeamRules {
    /// Every rule that is on, in plain words, for the brief and the vault.
    /// `allowed`: what the owner lets agents do without asking.
    pub fn lines(&self, allowed: &[Action]) -> Vec<String> {
        let mut out = vec![];
        let mut ask = vec![];
        if !allowed.contains(&Action::Delete) {
            ask.push("deleting files, running destructive commands");
        }
        if !allowed.contains(&Action::SendOut) {
            ask.push("pushing or publishing, sending anything outside this Mac");
        }
        if !ask.is_empty() {
            out.push(format!("Stop and ask the owner before: {}.", ask.join(", ")));
        }
        if !allowed.is_empty() {
            let words: Vec<&str> = allowed.iter().map(|a| a.words()).collect();
            out.push(format!("The owner allowed this without asking them first, when the work needs it: {}.", words.join("; ")));
        }
        if self.free_agents_read_only {
            out.push("AIs the owner added (free, local or other) are read-only and never get the owner's About me note.".to_owned());
        }
        if self.stop_near_limit {
            out.push("The run pauses when any plan limit passes 90%.".to_owned());
        }
        // Not a choice: notes full of chit-chat help nobody.
        out.push("Write to the vault only what the lead or the next agent needs: decisions and why; results (what was made, where it is); facts found, with source; problems and gotchas. Never write chit-chat, step-by-step progress, or anything already in another note.".to_owned());
        out.extend(self.custom.iter().cloned());
        out
    }
}

impl Default for TeamRules {
    fn default() -> Self {
        Self {
            free_agents_read_only: true,
            stop_near_limit: true,
            custom: vec![],
            protected: vec![],
            hidden: vec![],
        }
    }
}

/// A model you pick for one job (the lead, the final check or the
/// report): which official tool runs it, the model and its effort.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelPick {
    pub provider: Provider,
    pub model: String,
    /// Thinking effort ("low", "high", ...); `None` uses the model's default.
    #[serde(default)]
    pub effort: Option<String>,
    /// Run as a plain chat (Claude Code only): no tools, no project context.
    /// Off unless set: a model that can't read the work can only guess, so
    /// by default it gets read-only tools.
    #[serde(default)]
    pub chat_only: Option<bool>,
}

impl ModelPick {
    pub fn chat_only(&self) -> bool {
        self.chat_only.unwrap_or(false)
    }
}

/// The default lead: the newest Opus at high effort.
pub fn default_lead() -> ModelPick {
    ModelPick { provider: Provider::ClaudeCode, model: "opus".into(), effort: Some("high".into()), chat_only: None }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSettings {
    /// What the team is working toward, as the lead summed it up from your
    /// chat (or as you wrote it).
    #[serde(default)]
    pub goal: String,
    /// What "done" means, as a checklist.
    #[serde(default)]
    pub done_criteria: Vec<DoneItem>,
    #[serde(default)]
    pub rules: TeamRules,
    /// The one model you choose: it talks with you in the What, splits the
    /// work and picks every other agent.
    #[serde(default = "default_lead")]
    pub lead: ModelPick,
    /// The lead's agent (its column holds the What and your chat with it).
    #[serde(default)]
    pub lead_agent_id: Option<Id>,
    /// Show you the lead's split (parts, models, why) before anyone starts.
    /// On by default: you approve every setup the lead chooses.
    #[serde(default = "yes")]
    pub approve_split: bool,
    /// A run is going: the What is locked (change it with "Change the what").
    #[serde(default)]
    pub run_active: bool,
    /// The last run finished: the What stays locked as the record of what
    /// the results were built toward. "Change the what" starts a new round.
    #[serde(default)]
    pub run_finished: bool,
    /// Archived: read-only, listed under Archived; results stay viewable.
    #[serde(default)]
    pub archived: bool,
    /// Safety stop: the most turns an agent may take on messages from other agents in one run.
    #[serde(default = "default_turn_limit", alias = "turnBudget")]
    pub turn_limit: u32,
    /// The model behind the final check, if you picked one in the settings
    /// or told the lead which.
    /// Unset: the one in the lead's plan (see `Hub::checker`).
    #[serde(default)]
    pub final_checker: Option<ModelPick>,
    /// The model the lead chose for the final check, from the plan you approved.
    #[serde(default)]
    pub planned_checker: Option<ModelPick>,
    /// The AIs you told the lead not to use ("claudeCode"), as it saved them.
    /// New work, the final check and the report keep to it.
    #[serde(default)]
    pub ruled_out: Vec<String>,
    /// The model that writes the project report, if you told the lead to have
    /// another one do it. Unset: the lead's model.
    #[serde(default)]
    pub reporter: Option<ModelPick>,
    /// Agents run in a macOS sandbox that only opens this project's folder
    /// (plus what their own CLI needs). On by default.
    #[serde(default = "yes")]
    pub sandbox: bool,
    /// Extra folders agents may read and run from, but not change (a sample
    /// library, an app's support files). Only with the sandbox on.
    #[serde(default)]
    pub read_only: Vec<String>,
    /// Folders outside the project agents may also change (and delete in).
    /// Only with the sandbox on, which enforces it.
    #[serde(default)]
    pub can_change: Vec<String>,
    /// Delete build output (target/, node_modules/) when a run is stopped.
    #[serde(default = "yes")]
    pub clean_on_stop: bool,
    /// Claude agents may use the connectors on the owner's Claude account
    /// (Drive, Docs and the like). Off by default: they add tools and
    /// instructions that cost tokens and can pull an agent off its task.
    #[serde(default)]
    pub account_connectors: bool,
    /// What agents may do without asking you. Everything asks by default.
    #[serde(default)]
    pub approvals: Approvals,
}

fn yes() -> bool {
    true
}

fn default_turn_limit() -> u32 {
    30
}

impl ProjectSettings {
    /// Whether agents may do this without asking. Deleting and sending only
    /// go unasked inside the wall, which is what limits them; without it an
    /// agent could delete anything on the Mac, so those keep asking.
    pub fn allows(&self, a: Action) -> bool {
        (self.approvals.full || self.approvals.allowed.contains(&a)) && (self.sandbox || a == Action::SendAudio)
    }

    pub fn allowed(&self) -> Vec<Action> {
        Action::ALL.into_iter().filter(|a| self.allows(*a)).collect()
    }

    /// The final check you picked yourself, unless you ruled its AI out since.
    pub fn owners_checker(&self) -> Option<&ModelPick> {
        self.final_checker.as_ref().filter(|c| !self.is_ruled_out(&c.provider))
    }

    /// The lead's choice for it, unless you ruled out or disconnected its AI since.
    pub fn lead_checker(&self) -> Option<&ModelPick> {
        self.planned_checker.as_ref().filter(|c| !self.is_ruled_out(&c.provider) && crate::disconnect::require_on(&c.provider).is_ok())
    }

    pub fn is_ruled_out(&self, p: &Provider) -> bool {
        crate::models::kind_key(p).is_some_and(|k| self.ruled_out.iter().any(|r| r == k))
    }
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            goal: String::new(),
            done_criteria: vec![],
            rules: TeamRules::default(),
            lead: default_lead(),
            lead_agent_id: None,
            approve_split: true,
            final_checker: None,
            planned_checker: None,
            ruled_out: vec![],
            reporter: None,
            sandbox: true,
            read_only: vec![],
            can_change: vec![],
            clean_on_stop: true,
            account_connectors: false,
            approvals: Approvals::default(),
            run_active: false,
            run_finished: false,
            archived: false,
            turn_limit: default_turn_limit(),
        }
    }
}

/// Which harness or endpoint runs an agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Provider {
    /// Claude Code through the `claude-agent-acp` adapter, signed in with
    /// your Claude plan. Programmatic use draws on the plan's Agent SDK credit.
    ClaudeCode,
    /// OpenAI Codex CLI through the `codex-acp` adapter, signed in with ChatGPT.
    Codex,
    /// Google Antigravity CLI, run natively as `agy acp`.
    Antigravity,
    /// Grok Build, SpaceXSI's own agent, run natively as `grok agent stdio`.
    Grok,
    /// Any other agent that speaks ACP, e.g. an open-source agent.
    CustomAcp {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
    /// Any OpenAI-compatible chat endpoint: OpenRouter free models, Ollama,
    /// LM Studio, or a paid API. The hub runs its own simple chat loop.
    OpenAiCompatible {
        base_url: String,
        /// Name of the environment variable that holds the key, if any.
        /// Keys are never stored in the database.
        #[serde(default)]
        api_key_env: Option<String>,
    },
}

impl Provider {
    /// An AI the owner added, rather than one of the signed-in plans.
    pub fn is_added(&self) -> bool {
        matches!(self, Provider::CustomAcp { .. } | Provider::OpenAiCompatible { .. })
    }
}

/// How much an agent is allowed to do. Free or unknown agents start low.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TrustLevel {
    /// Read-only: may read the project; every change and command is refused.
    Low,
    /// Works in the project folder. What it asks you first is the project's
    /// choice. ("standard" is an older, stricter choice that made almost no
    /// difference inside the wall.)
    #[serde(alias = "standard")]
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Role {
    pub id: String,
    pub name: String,
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfig {
    pub provider: Provider,
    /// Model id as the provider names it; `None` uses the provider default.
    #[serde(default)]
    pub model: Option<String>,
    /// Thinking effort ("low", "high", ...); `None` uses the model's default.
    #[serde(default)]
    pub effort: Option<String>,
    /// Chat only (Claude Code): no tools, no CLAUDE.md or settings, no MCP
    /// servers, and the role as the whole system prompt. About 1k tokens a
    /// turn instead of 40k or more, but it can't read or change files.
    #[serde(default)]
    pub chat_only: bool,
    pub role: Role,
    pub trust: TrustLevel,
    /// Whether this agent gets the app's own tools (messages, reports, notes).
    pub can_message_team: bool,
    /// The part of the work the lead gave this agent ("Research the
    /// market"). `None` for the lead itself.
    #[serde(default)]
    pub part: Option<String>,
    /// Why the lead picked this model for the part, citing the scores.
    #[serde(default)]
    pub why: Option<String>,
    /// Steering you saved instead of repeating it ("Keep copy under 50 words").
    #[serde(default)]
    pub standing_rules: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: Id,
    pub project_id: Id,
    pub name: String,
    pub config: AgentConfig,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MessageKind {
    /// You wrote to the agent.
    User,
    /// The agent's reply text.
    Agent,
    /// The agent's visible reasoning, when the harness shares it.
    Thought,
    /// Another agent wrote to this agent through the team bus.
    FromAgent { from_agent_id: Id, from_name: String },
    /// A post to the project's shared board.
    Board,
    /// A tool call the agent made (title and status).
    ToolCall {
        tool_call_id: String,
        status: String,
        /// The agent's own helper (sub-agent) that made this call, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        /// This call starts one of the agent's own helpers (sub-agents).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        helper: bool,
    },
    /// The agent asked for permission; answered from the approvals inbox.
    /// Something that needs you: a step-in moment from [`StepIn`].
    Permission {
        request_id: String,
        #[serde(default = "risky")]
        category: StepIn,
        options: Vec<PermissionOption>,
        resolved: Option<String>,
        /// Why a proposal was flagged (a broken team rule), if it was.
        #[serde(default)]
        flag: Option<String>,
    },
    /// Status from the hub itself (started, stopped, errors).
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: Id,
    pub project_id: Id,
    /// The agent whose chat this belongs to; `None` for the project board.
    pub agent_id: Option<Id>,
    pub kind: MessageKind,
    pub text: String,
    pub created_at: DateTime<Utc>,
}

impl ChatMessage {
    pub fn new(project_id: Id, agent_id: Option<Id>, kind: MessageKind, text: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            project_id,
            agent_id,
            kind,
            text: text.into(),
            created_at: Utc::now(),
        }
    }
}

fn risky() -> StepIn {
    StepIn::Risky
}
