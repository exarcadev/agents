// Mirrors hub-core's model.rs (serde camelCase).

export type Provider =
  | { kind: "claudeCode" }
  | { kind: "codex" }
  | { kind: "antigravity" }
  | { kind: "grok" }
  | { kind: "customAcp"; command: string; args: string[] }
  | { kind: "openAiCompatible"; baseUrl: string; apiKeyEnv?: string | null };

/** An AI the owner added next to the plans. The key is never sent here. */
export interface OtherAi {
  id: string;
  name: string;
  provider: Provider;
  model: string;
  goodFor: string;
  hasKey: boolean;
}

export type TrustLevel = "low" | "high";

export interface Role {
  id: string;
  name: string;
  prompt: string;
}

export interface AgentConfig {
  provider: Provider;
  model?: string | null;
  effort?: string | null;
  chatOnly?: boolean;
  role: Role;
  trust: TrustLevel;
  canMessageTeam: boolean;
  /** The part of the work the lead gave this agent; none for the lead. */
  part?: string | null;
  /** Why the lead picked this model for the part. */
  why?: string | null;
  standingRules: string[];
}

export type StepIn = "assign" | "question" | "stuck" | "risky" | "blocked" | "suggestion";

export interface DoneItem {
  text: string;
  checked: boolean;
}

export interface TeamRules {
  freeAgentsReadOnly: boolean;
  stopNearLimit?: boolean;
  custom: string[];
  protected?: string[];
  hidden?: string[];
}

/** One turn of Ask Help, on the "Something not working?" page. */
export interface HelpTurn {
  who: "you" | "help";
  text: string;
  /** Which AI answered. */
  by?: string | null;
}

/** A model you pick for one job: the lead, the final check or the report. */
export interface ModelPick {
  provider: Provider;
  model: string;
  effort?: string | null;
  chatOnly?: boolean | null;
}

export type Action = "sendAudio" | "delete" | "sendOut";

export interface Approvals {
  /** Agents go ahead without asking, inside the wall. */
  full: boolean;
  /** With full access off: what's allowed for the whole project. */
  allowed: Action[];
}

export interface ProjectSettings {
  goal: string;
  doneCriteria: DoneItem[];
  rules: TeamRules;
  /** The one model you choose: it talks with you in the What and picks everyone else. */
  lead: ModelPick;
  leadAgentId: string | null;
  /** Show the lead's split before anything starts. */
  approveSplit?: boolean;
  /** The most turns each agent may take in one run. */
  turnLimit: number;
  /** The final check's model; unset: the one the lead chose in its plan. */
  finalChecker?: ModelPick | null;
  /** The AIs you told the lead not to use, which the check and the report keep to. */
  ruledOut?: Provider["kind"][];
  /** The report's model, if you told the lead another one; unset: the lead's. */
  reporter?: ModelPick | null;
  sandbox?: boolean;
  readOnly?: string[];
  canChange?: string[];
  cleanOnStop?: boolean;
  accountConnectors?: boolean;
  /** What agents may do without asking; everything asks when unset. */
  approvals?: Approvals;
  runActive?: boolean;
  runFinished?: boolean;
  archived?: boolean;
}

export interface Project {
  id: string;
  name: string;
  folder: string;
  settings: ProjectSettings;
  createdAt: string;
}

export interface Agent {
  id: string;
  projectId: string;
  name: string;
  config: AgentConfig;
  createdAt: string;
}

export interface PermissionOption {
  optionId: string;
  name: string;
  kind: string;
}

export type MessageKind =
  | { type: "user" }
  | { type: "agent" }
  | { type: "thought" }
  | { type: "fromAgent"; fromAgentId: string; fromName: string }
  | { type: "board" }
  | { type: "toolCall"; toolCallId: string; status: string; parent?: string; helper?: boolean }
  | {
      type: "permission";
      requestId: string;
      category: StepIn;
      options: PermissionOption[];
      resolved: string | null;
      flag: string | null;
    }
  | { type: "system" };

export interface ChatMessage {
  id: string;
  projectId: string;
  agentId: string | null;
  kind: MessageKind;
  text: string;
  createdAt: string;
}

export type AgentStatus = "stopped" | "starting" | "idle" | "working" | "error";

export type HubEvent =
  | { type: "message"; message: ChatMessage }
  | { type: "agentStatus"; agentId: string; status: AgentStatus }
  | { type: "changed"; projectId: string | null }
  | { type: "usage"; usage: Usage };

export interface Usage {
  agentId: string | null;
  projectId: string | null;
  turns: number;
  inputTokens: number;
  outputTokens: number;
  cachedTokens: number;
  /** Tokens from agents that report only a total. */
  unsplitTokens: number;
  contextUsed: number | null;
  contextSize: number | null;
  cost: number;
  currency: string | null;
  sessionCost: number;
  day: string;
  turnsToday: number;
  tokensToday: number;
  updatedAt: string | null;
}

export interface LimitWindow {
  name: string;
  usedPercent: number;
  resetsAt: number | null;
}

export interface PlanLimits {
  provider: string;
  label: string;
  windows: LimitWindow[];
  planType: string | null;
  asOf: string | null;
  note: string | null;
  checkUrl: string | null;
}

/** A card on the Notes page (hub-core's notes.rs). */
export interface NoteCard {
  /** Its path in the vault or the project folder, or "goal". */
  id: string;
  /** other: not in the story, only search finds it. */
  column: "asked" | "found" | "decided" | "made" | "other";
  title: string;
  summary: string;
  by: string | null;
  you: boolean;
  status: "ready" | "working" | "blocked" | null;
  key: string | null;
  from: string[];
  at: number | null;
  picture: boolean;
  file: boolean;
}

export interface NotePage {
  /** null: a file the page can't show. */
  text: string | null;
  markdown: boolean;
  /** Where each [[link]] goes, as it's written in the text. */
  links: Record<string, string>;
}

export interface Detected {
  kind: "claudeCode" | "codex" | "antigravity" | "grok";
  label: string;
  plan: string;
  installed: boolean;
  version: string | null;
  signedIn: boolean | null;
  missing: string | null;
  /** You disconnected it here; nothing else was asked about it. */
  disconnected?: boolean;
}

/** A newer connector than the one in use (see connectors.rs). */
export interface ConnectorUpdate {
  kind: Detected["kind"];
  from: string;
  to: string;
}

/** How far connecting one AI has come (see connect.rs). */
export interface ConnectProgress {
  stage: "tool" | "node" | "connector" | "signIn" | "done";
  running: boolean;
  error: string | null;
}

/** The hub's message when it stopped an agent because macOS didn't confirm the wall. */
export const NOT_WALLED = "Stopped for safety: macOS didn't confirm this agent is walled in";

/** True when this agent's latest system message is a wall stop and it hasn't run since. */
export function wallStopped(status: string, messages: { kind: { type: string }; text: string }[]): boolean {
  if (status !== "error") return false;
  const last = [...messages].reverse().find((m) => m.kind.type === "system");
  return !!last && last.text.startsWith(NOT_WALLED);
}

export const STEP_IN_LABELS: Record<StepIn, string> = {
  assign: "The split",
  question: "Question",
  stuck: "Stuck",
  risky: "Risky",
  blocked: "Protected folder",
  suggestion: "About me",
};

export const PROVIDER_LABELS: Record<Provider["kind"], string> = {
  claudeCode: "Claude Code (Claude plan)",
  codex: "Codex (ChatGPT plan)",
  antigravity: "Antigravity (Google AI plan)",
  grok: "Grok Build (Grok plan)",
  customAcp: "Other ACP agent",
  openAiCompatible: "OpenAI-compatible endpoint (free/local models)",
};

export interface ModelChoice {
  id: string;
  label: string;
}

// What each agent itself lists in its session config (checked 2026-12-14 on
// Claude Code 2.1.346, codex-acp, agy 1.5.30). Ids are the agent's own values.
export const MODEL_SUGGESTIONS: Partial<Record<Provider["kind"], ModelChoice[]>> = {
  claudeCode: [
    { id: "claude-fable-5-2[1m]", label: "Fable 5.2 · most capable, for the hardest and longest tasks" },
    { id: "opus", label: "Opus 5.6 · best for everyday complex work" },
    { id: "sonnet", label: "Sonnet 5.6 · efficient for routine tasks" },
    { id: "haiku", label: "Haiku 5.5 · fastest, quick answers" },
  ],
  codex: [
    { id: "gpt-6.3-astra", label: "gpt-6.3-astra · most capable" },
    { id: "gpt-6.2-sol", label: "gpt-6.2-sol · fast go-to for coding and everyday work" },
    { id: "gpt-6.2-astra", label: "gpt-6.2-astra · previous gen, complex work" },
    { id: "gpt-6.1-terra", label: "gpt-6.1-terra · visual understanding and computer use" },
    { id: "gpt-6.1-sol", label: "gpt-6.1-sol · previous gen, everyday work" },
    { id: "gpt-6-astra", label: "gpt-6-astra · older, complex work" },
    { id: "gpt-6-sol", label: "gpt-6-sol · legacy" },
    { id: "gpt-6-luna", label: "gpt-6-luna · fast and cheap, easier tasks" },
    { id: "gpt-5.6-luna", label: "gpt-5.6-luna · legacy fast" },
  ],
  antigravity: [
    { id: "gemini-4-neon", label: "Gemini 4 Neon" },
    { id: "gemini-helium", label: "Gemini Helium · fast, replaces Hydrogen" },
    { id: "gemini-4-hydrogen", label: "Gemini 4 Hydrogen" },
    { id: "gemini-4-carbon", label: "Gemini 4 Carbon (no XHigh)" },
    { id: "gemini-pro-orchestrator", label: "Orchestrator (Carbon plans, Hydrogen executes)" },
    { id: "gemini-pro-orchestrator-neon", label: "Orchestrator (Neon plans)" },
    { id: "gemini-pro-orchestrator-argon", label: "Orchestrator (Argon plans)" },
    { id: "claude-opus-5-5", label: "Claude Opus 5.5 (Claude and GPT quota)" },
    { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5 (Claude and GPT quota)" },
  ],
  // From Grok Build 2.0.31's help pages (2026-12-31); it lists what your plan has.
  grok: [
    { id: "grok-4.7", label: "Grok 4.7" },
    { id: "grok-4.6", label: "Grok 4.6" },
    { id: "grok-4.5", label: "Grok 4.5" },
  ],
};

// Effort levels each agent offers. Some models offer fewer; the app tells you
// in the agent's chat when a level isn't available and uses the default.
export const EFFORT_LEVELS: Partial<Record<Provider["kind"], string[]>> = {
  claudeCode: ["low", "medium", "high", "xhigh", "max"],
  codex: ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"],
  antigravity: ["low", "medium", "high", "xhigh"],
  grok: ["low", "medium", "high", "xhigh"],
};

export interface ResearchStatus {
  researchedAt: string | null;
  by: string | null;
  /** How many independent sites its scores came from. */
  sites: number;
  reuseDays: number;
  newModels: string[];
  needed: boolean;
  reason: string | null;
}
