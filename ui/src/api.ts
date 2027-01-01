import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
export type ScoresStatus = {
  fetchedAt: string | null;
  hasAaKey: boolean;
  problems: string[];
  scoredModels: number;
  usableModels: number;
};
import type { OtherAi, Agent, AgentConfig, AgentStatus, ModelPick, ChatMessage, ConnectProgress, ConnectorUpdate, Detected, HelpTurn, HubEvent, NoteCard, NotePage, PlanLimits, Project, ProjectSettings, ResearchStatus, Role, Usage } from "./types";

export const api = {
  isFullScreen: () => invoke<boolean>("is_full_screen"),
  setWindowLook: (opacity: number, blur: boolean, back: string, light: boolean) => invoke<boolean>("set_window_look", { opacity, blur, back, light }),
  reducesTransparency: () => invoke<boolean>("reduces_transparency"),
  /** Pictures as base64. */
  pickBackground: () => invoke<string | null>("pick_background"),
  saveBackground: (picture: string, blurred: string) => invoke<void>("save_background", { picture, blurred }),
  background: () => invoke<[string, string] | null>("background"),
  setAppIcon: (name: string) => invoke<void>("set_app_icon", { name }),
  listProjects: () => invoke<Project[]>("list_projects"),
  createProject: (name: string, folder: string) => invoke<Project>("create_project", { name, folder }),
  updateProject: (projectId: string, name: string, settings: ProjectSettings) =>
    invoke<Project>("update_project", { projectId, name, settings }),
  startRun: (projectId: string) => invoke<void>("start_run", { projectId }),
  stopRun: (projectId: string) => invoke<void>("stop_run", { projectId }),
  deleteProject: (projectId: string) => invoke<void>("delete_project", { projectId }),
  listAgents: (projectId: string) => invoke<Agent[]>("list_agents", { projectId }),
  createAgent: (projectId: string, name: string, config: AgentConfig) =>
    invoke<Agent>("create_agent", { projectId, name, config }),
  updateAgent: (agentId: string, name: string, config: AgentConfig) =>
    invoke<Agent>("update_agent", { agentId, name, config }),
  deleteAgent: (agentId: string) => invoke<void>("delete_agent", { agentId }),
  agentStatuses: () => invoke<Record<string, AgentStatus>>("agent_statuses"),
  stopAgent: (agentId: string) => invoke<void>("stop_agent", { agentId }),
  cancelTurn: (agentId: string) => invoke<void>("cancel_turn", { agentId }),
  listMessages: (projectId: string) => invoke<ChatMessage[]>("list_messages", { projectId }),
  sendMessage: (agentId: string, text: string) => invoke<void>("send_message", { agentId, text }),
  respondPermission: (requestId: string, optionId: string | null, note?: string) =>
    invoke<void>("respond_permission", { requestId, optionId, note: note ?? null }),
  rolePresets: () => invoke<Role[]>("role_presets"),
  addStandingRule: (agentId: string, rule: string) => invoke<Agent>("add_standing_rule", { agentId, rule }),
  answerQuestion: (requestId: string, text: string) => invoke<void>("answer_question", { requestId, text }),
  showProjectFolder: (projectId: string) => invoke<void>("show_project_folder", { projectId }),
  protectedPaths: () => invoke<[string[], string[]]>("protected_paths"),
  setProtectedPaths: (noChange: string[], noAccess: string[]) => invoke<void>("set_protected_paths", { noChange, noAccess }),
  attachments: (projectId: string) => invoke<string[]>("attachments", { projectId }),
  attachFiles: (projectId: string, paths: string[]) => invoke<string[]>("attach_files", { projectId, paths }),
  detachFile: (projectId: string, name: string) => invoke<void>("detach_file", { projectId, name }),
  changeGoal: (projectId: string, goal: string) => invoke<void>("change_goal", { projectId, goal }),
  foundAgents: () => invoke<{ name: string; command: string; args: string[] }[]>("found_agents"),
  otherAis: () => invoke<OtherAi[]>("other_ais"),
  /** key: null keeps the saved one, "" removes it. */
  saveOtherAi: (ai: OtherAi, key: string | null) => invoke<OtherAi[]>("save_other_ai", { ai, key }),
  removeOtherAi: (id: string) => invoke<OtherAi[]>("remove_other_ai", { id }),
  testOtherAi: (ai: OtherAi, key: string | null) => invoke<string>("test_other_ai", { ai, key }),
  endpointModels: (baseUrl: string, key: string | null, id: string | null) => invoke<string[]>("endpoint_models", { baseUrl, key, id }),
  writeReport: (projectId: string) => invoke<string>("write_report", { projectId }),
  modelCatalog: () => invoke<[Record<string, { id: string; label: string }[]>, boolean]>("model_catalog"),
  refreshModels: () => invoke<Record<string, { id: string; label: string }[]>>("refresh_models"),
  setAutoUpgradeModels: (on: boolean) => invoke<void>("set_auto_upgrade_models", { on }),
  researchStatus: () => invoke<ResearchStatus>("research_status"),
  scoresStatus: () => invoke<ScoresStatus>("scores_status"),
  refreshScores: () => invoke<ScoresStatus>("refresh_scores"),
  setAaKey: (key: string) => invoke<void>("set_aa_key", { key }),
  openLicenses: () => invoke<void>("open_licenses"),
  openAa: () => invoke<void>("open_aa"),
  openAaSignup: () => invoke<void>("open_aa_signup"),
  setArchived: (projectId: string, on: boolean) => invoke<void>("set_archived", { projectId, on }),
  olderReports: (projectId: string) => invoke<number>("older_reports", { projectId }),
  projectsHome: () => invoke<[string, string | null]>("projects_home"),
  setProjectsHome: (folder: string) => invoke<void>("set_projects_home", { folder }),
  folderAvailable: (projectId: string) => invoke<boolean>("folder_available", { projectId }),
  moveProject: (projectId: string, newParent: string) => invoke<string>("move_project", { projectId, newParent }),
  removeProject: (projectId: string, trashFolder: boolean) => invoke<void>("remove_project", { projectId, trashFolder }),
  isProjectFolder: (folder: string) => invoke<boolean>("is_project_folder", { folder }),
  openExisting: (folder: string, name?: string) => invoke<Project>("open_existing", { folder, name: name || null }),
  deliverables: (projectId: string) => invoke<{ path: string; bytes: number; changed?: string }[]>("deliverables", { projectId }),
  openDeliverable: (projectId: string, path: string, reveal: boolean) => invoke<void>("open_deliverable", { projectId, path, reveal }),
  aboutMe: () => invoke<[string, string]>("about_me"),
  setAboutMe: (text: string) => invoke<void>("set_about_me", { text }),
  showAboutMe: () => invoke<void>("show_about_me"),
  diskUse: (projectId: string) => invoke<{ total: number; build: number; buildDirs: string[] }>("disk_use", { projectId }),
  cleanBuildFiles: (projectId: string) => invoke<number>("clean_build_files", { projectId }),
  retryAgent: (agentId: string) => invoke<void>("retry_agent", { agentId }),
  agentWalls: () => invoke<Record<string, boolean>>("agent_walls"),
  protectionLog: () =>
    invoke<{ time: string; project: string; agent: string; path: string; action: string; stopped: boolean; what: string }[]>("protection_log"),
  testProtection: (projectId: string) => invoke<string[]>("test_protection", { projectId }),
  listUsage: (projectId: string) => invoke<Usage[]>("list_usage", { projectId }),
  /** `all`: also plans not in use whose CLI is installed. `fresh`: skip the one-minute cache. */
  planLimits: (all = false, fresh = false) => invoke<PlanLimits[]>("plan_limits", { all, fresh }),
  openUsagePage: (provider: string) => invoke<void>("open_usage_page", { provider }),
  listNotes: (projectId: string) => invoke<NoteCard[]>("list_notes", { projectId }),
  searchNotes: (projectId: string, query: string) => invoke<string[]>("search_notes", { projectId, query }),
  openNote: (projectId: string, id: string) => invoke<NotePage>("open_note", { projectId, id }),
  notePicture: (projectId: string, id: string) => invoke<string>("note_picture", { projectId, id }),
  showNote: (projectId: string, id: string, reveal: boolean) => invoke<void>("show_note", { projectId, id, reveal }),
  /** `ai` is a plan's kind or an added AI's id; no `model` means the app picks. `text` is null when it couldn't answer; `failed` says why. */
  helpAsk: (ai: string, model: string | null, projectId: string | null, history: HelpTurn[], question: string, onScreen: string[]) =>
    invoke<{ text: string | null; by: string; failed: string | null }>("help_ask", { ai, model, projectId, history, question, onScreen }),
  detectProviders: () => invoke<Detected[]>("detect_providers"),
  openInTerminal: (kind: string, action: "login" | "install") => invoke<void>("open_in_terminal", { kind, action }),
  connectStart: (kind: string) => invoke<void>("connect_start", { kind }),
  connectStatus: () => invoke<Partial<Record<Detected["kind"], ConnectProgress>>>("connect_status"),
  connectCancel: (kind: string) => invoke<void>("connect_cancel", { kind }),
  /** The projects whose run stops when this AI is disconnected. */
  runsOnAi: (kind: string) => invoke<string[]>("runs_on_ai", { kind }),
  disconnectAi: (kind: string, signOut: boolean) => invoke<void>("disconnect_ai", { kind, signOut }),
  connectorUpdates: () => invoke<ConnectorUpdate[]>("connector_updates"),
  updateConnector: (kind: string) => invoke<void>("update_connector", { kind }),
  voiceStatus: () => invoke<VoiceStatus>("voice_status"),
  voiceDownload: () => invoke<void>("voice_download"),
  voiceStart: () => invoke<void>("voice_start"),
  voiceLevel: () => invoke<number>("voice_level"),
  voiceStop: () => invoke<string>("voice_stop"),
  voiceCancel: () => invoke<void>("voice_cancel"),
};

export type VoiceStatus = {
  ready: boolean;
  recording: boolean;
  downloading: [number, number] | null;
  error: string | null;
  modelMb: number;
};

export function onHubEvent(cb: (e: HubEvent) => void): Promise<UnlistenFn> {
  return listen<HubEvent>("hub-event", (e) => cb(e.payload));
}
