// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use hub_core::connect::{Connect, Progress};
use hub_core::model::{Agent, AgentConfig, ChatMessage, Project, ProjectSettings, Role};
use hub_core::others::OtherAi;
use hub_core::providers::{self, Detected};
use hub_core::trouble::{HelpAnswer, HelpTurn};
use hub_core::{roles, Hub};
use std::sync::Arc;
use tauri::{Emitter, Manager, State};
use uuid::Uuid;

mod background;
mod look;
#[cfg(feature = "proof")]
mod proof;
mod quit;
mod voice;

type HubState<'a> = State<'a, Arc<Hub>>;
type ConnectState<'a> = State<'a, Arc<Connect>>;
type VoiceState<'a> = State<'a, Arc<voice::Voice>>;
type CmdResult<T> = Result<T, String>;

/// Whether an address belongs to the app itself.
fn own_page(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,
        "http" | "https" => url.host_str() == Some("tauri.localhost") || (cfg!(debug_assertions) && url.host_str() == Some("localhost")),
        _ => false,
    }
}

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

#[tauri::command]
fn list_usage(hub: HubState, project_id: Uuid) -> CmdResult<Vec<hub_core::usage::Usage>> {
    hub.list_usage(project_id).map_err(err)
}

#[tauri::command]
async fn plan_limits(
    hub: HubState<'_>,
    all: Option<bool>,
    fresh: Option<bool>,
) -> CmdResult<Vec<hub_core::usage::PlanLimits>> {
    // The plans that some project's agents run on. With `all`, also any
    // other plan whose CLI is installed, so every plan you have can be looked
    // at: the UI asks for that once at start and while the Usage panel is
    // open; its regular background checks keep to the plans in use.
    let used = hub.plan_providers(None);
    let installed = if all.unwrap_or(false) { hub_core::usage::installed_plan_providers() } else { vec![] };
    let providers: Vec<&str> =
        hub_core::usage::PLAN_PROVIDERS.into_iter().filter(|p| used.contains(p) || installed.contains(p)).collect();
    if fresh.unwrap_or(false) {
        hub_core::usage::forget_probes();
    }
    Ok(tokio::task::spawn_blocking(move || hub_core::usage::plan_limits(&providers)).await.unwrap_or_default())
}

/// Open a plan's usage page in the browser (only the pages usage_page names).
#[tauri::command]
fn open_usage_page(provider: String) -> CmdResult<()> {
    let url = hub_core::usage::usage_page(&provider).ok_or("no usage page for that agent")?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(&url).spawn().map_err(err)?;
    #[cfg(target_os = "linux")]
    std::process::Command::new("xdg-open").arg(&url).spawn().map_err(err)?;
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer").arg(&url).spawn().map_err(err)?;
    Ok(())
}

/// The project's notes as cards, for the Notes page. Off the main thread, as
/// it reads every note.
#[tauri::command]
async fn list_notes(hub: HubState<'_>, project_id: Uuid) -> CmdResult<Vec<hub_core::notes::Card>> {
    let hub = hub.inner().clone();
    tokio::task::spawn_blocking(move || hub.list_notes(project_id)).await.map_err(err)?.map_err(err)
}

/// The ids of the cards whose full text has `query` in it.
#[tauri::command]
async fn search_notes(hub: HubState<'_>, project_id: Uuid, query: String) -> CmdResult<Vec<String>> {
    let hub = hub.inner().clone();
    tokio::task::spawn_blocking(move || hub.search_notes(project_id, &query)).await.map_err(err)?.map_err(err)
}

#[tauri::command]
async fn open_note(hub: HubState<'_>, project_id: Uuid, id: String) -> CmdResult<hub_core::notes::Page> {
    let hub = hub.inner().clone();
    tokio::task::spawn_blocking(move || hub.open_note(project_id, &id)).await.map_err(err)?.map_err(err)
}

/// A picture among the notes, as a data: address.
#[tauri::command]
async fn note_picture(hub: HubState<'_>, project_id: Uuid, id: String) -> CmdResult<String> {
    let hub = hub.inner().clone();
    tokio::task::spawn_blocking(move || hub.note_picture(project_id, &id)).await.map_err(err)?.map_err(err)
}

/// Open the file behind a card, or show it in Finder.
#[tauri::command]
fn show_note(hub: HubState, project_id: Uuid, id: String, reveal: bool) -> CmdResult<()> {
    let full = hub.note_file(project_id, &id).map_err(err)?;
    let mut c = std::process::Command::new("open");
    if reveal || !hub_core::results::only_shows(&full) {
        c.arg("-R");
    }
    c.arg(full).spawn().map_err(err)?;
    Ok(())
}

/// Open the project's folder in Finder.
#[tauri::command]
fn show_project_folder(hub: HubState, project_id: Uuid) -> CmdResult<()> {
    let p = hub.project(project_id).map_err(err)?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(&p.folder).spawn().map_err(err)?;
    #[cfg(target_os = "linux")]
    std::process::Command::new("xdg-open").arg(&p.folder).spawn().map_err(err)?;
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer").arg(&p.folder).spawn().map_err(err)?;
    Ok(())
}

#[tauri::command]
fn list_projects(hub: HubState) -> CmdResult<Vec<Project>> {
    hub.list_projects().map_err(err)
}

#[tauri::command]
async fn create_project(hub: HubState<'_>, name: String, folder: String) -> CmdResult<Project> {
    let p = hub.create_project(name, folder).map_err(err)?;
    hub.use_connected(p.id, &providers::ready_kinds().await).map_err(err)?;
    hub.inner().sync_lead(p.id).await.map_err(err)?;
    hub.project(p.id).map_err(err)
}

/// Saves the settings; a changed lead pick moves the lead's agent to it.
#[tauri::command]
async fn update_project(hub: HubState<'_>, project_id: Uuid, name: String, settings: ProjectSettings) -> CmdResult<Project> {
    hub.update_project(project_id, name, settings).map_err(err)?;
    hub.enforce_read_only(project_id).await;
    hub.enforce_approvals(project_id).await;
    hub.enforce_wall(project_id).await;
    hub.inner().sync_lead(project_id).await.map_err(err)?;
    hub.project(project_id).map_err(err)
}

#[tauri::command]
fn research_status(hub: HubState) -> hub_core::research::ResearchStatus {
    hub.research_status()
}

#[tauri::command]
async fn start_run(hub: HubState<'_>, project_id: Uuid) -> CmdResult<()> {
    hub.inner().start_run(project_id).await.map_err(err)
}

#[tauri::command]
async fn stop_run(hub: HubState<'_>, project_id: Uuid) -> CmdResult<()> {
    hub.stop_run(project_id).await.map_err(err)
}

#[tauri::command]
async fn delete_project(hub: HubState<'_>, project_id: Uuid) -> CmdResult<()> {
    hub.delete_project(project_id).await.map_err(err)
}

#[tauri::command]
fn list_agents(hub: HubState, project_id: Uuid) -> CmdResult<Vec<Agent>> {
    hub.list_agents(project_id).map_err(err)
}

#[tauri::command]
fn create_agent(hub: HubState, project_id: Uuid, name: String, config: AgentConfig) -> CmdResult<Agent> {
    hub.create_agent(project_id, name, config).map_err(err)
}

#[tauri::command]
async fn update_agent(hub: HubState<'_>, agent_id: Uuid, name: String, config: AgentConfig) -> CmdResult<Agent> {
    hub.update_agent(agent_id, name, config).await.map_err(err)
}

#[tauri::command]
async fn delete_agent(hub: HubState<'_>, agent_id: Uuid) -> CmdResult<()> {
    hub.delete_agent(agent_id).await.map_err(err)
}

/// What each agent is doing, for a page that has just (re)loaded.
#[tauri::command]
fn agent_statuses(hub: HubState) -> std::collections::HashMap<Uuid, hub_core::hub::AgentStatus> {
    hub.agent_statuses()
}

#[tauri::command]
async fn stop_agent(hub: HubState<'_>, agent_id: Uuid) -> CmdResult<()> {
    hub.stop_agent(agent_id).await;
    Ok(())
}

#[tauri::command]
async fn cancel_turn(hub: HubState<'_>, agent_id: Uuid) -> CmdResult<()> {
    hub.cancel_turn(agent_id).await.map_err(err)
}

#[tauri::command]
fn list_messages(hub: HubState, project_id: Uuid) -> CmdResult<Vec<ChatMessage>> {
    hub.list_messages(project_id, 2000).map_err(err)
}

#[tauri::command]
async fn send_message(hub: HubState<'_>, agent_id: Uuid, text: String) -> CmdResult<()> {
    hub.inner().owner_direct_message(agent_id, text).await.map_err(err)
}

#[tauri::command]
async fn respond_permission(hub: HubState<'_>, request_id: String, option_id: Option<String>, note: Option<String>) -> CmdResult<()> {
    hub.inner().respond_permission_with(&request_id, option_id, note).await.map_err(err)
}

#[tauri::command]
fn add_standing_rule(hub: HubState, agent_id: Uuid, rule: String) -> CmdResult<Agent> {
    hub.add_standing_rule(agent_id, rule).map_err(err)
}

#[tauri::command]
async fn answer_question(hub: HubState<'_>, request_id: String, text: String) -> CmdResult<()> {
    hub.inner().answer_question(&request_id, text).await.map_err(err)
}

/// The handoff a step receives: (from step, markdown), if any.
#[tauri::command]
fn protected_paths(hub: HubState) -> (Vec<String>, Vec<String>) {
    (hub.global_protected(), hub.global_hidden())
}

#[tauri::command]
fn attachments(hub: HubState, project_id: Uuid) -> CmdResult<Vec<String>> {
    hub.attachments(project_id).map_err(err)
}

#[tauri::command]
fn attach_files(hub: HubState, project_id: Uuid, paths: Vec<String>) -> CmdResult<Vec<String>> {
    hub.attach_files(project_id, paths).map_err(err)
}

#[tauri::command]
fn detach_file(hub: HubState, project_id: Uuid, name: String) -> CmdResult<()> {
    hub.detach_file(project_id, name).map_err(err)
}

#[tauri::command]
async fn change_goal(hub: HubState<'_>, project_id: Uuid, goal: String) -> CmdResult<()> {
    hub.change_goal(project_id, goal).await.map_err(err)
}

/// Ask Help, on the "Something not working?" page.
#[tauri::command]
async fn help_ask(hub: HubState<'_>, ai: String, model: Option<String>, project_id: Option<Uuid>, history: Vec<HelpTurn>, question: String, on_screen: Vec<String>) -> CmdResult<HelpAnswer> {
    hub.inner().help_ask(ai, model, project_id, history, question, on_screen).await.map_err(err)
}

/// Off the main thread, because macOS may stop to ask about the Keychain.
async fn with_keys<T: Send + 'static>(hub: &Arc<Hub>, f: impl FnOnce(&Hub) -> anyhow::Result<T> + Send + 'static) -> CmdResult<T> {
    let hub = hub.clone();
    tokio::task::spawn_blocking(move || f(&hub)).await.map_err(err)?.map_err(err)
}

#[tauri::command]
fn found_agents() -> Vec<hub_core::others::FoundAgent> {
    hub_core::others::found_agents()
}

#[tauri::command]
fn other_ais(hub: HubState) -> Vec<OtherAi> {
    hub.other_ais()
}

#[tauri::command]
async fn save_other_ai(hub: HubState<'_>, ai: OtherAi, key: Option<String>) -> CmdResult<Vec<OtherAi>> {
    with_keys(&hub, move |h| h.save_other_ai(ai, key)).await
}

#[tauri::command]
async fn remove_other_ai(hub: HubState<'_>, id: Uuid) -> CmdResult<Vec<OtherAi>> {
    with_keys(&hub, move |h| h.remove_other_ai(id)).await
}

#[tauri::command]
async fn test_other_ai(hub: HubState<'_>, ai: OtherAi, key: Option<String>) -> CmdResult<String> {
    hub.inner().test_other_ai(ai, key).await.map_err(err)
}

#[tauri::command]
async fn endpoint_models(hub: HubState<'_>, base_url: String, key: Option<String>, id: Option<Uuid>) -> CmdResult<Vec<String>> {
    hub.endpoint_models(&base_url, key, id).await.map_err(err)
}

#[tauri::command]
async fn write_report(hub: HubState<'_>, project_id: Uuid) -> CmdResult<String> {
    hub.inner().write_report(project_id).await.map_err(err)
}

#[tauri::command]
fn model_catalog(hub: HubState) -> (hub_core::models::Catalog, bool) {
    (hub.model_catalog(), hub.auto_upgrade_models())
}

#[tauri::command]
async fn refresh_models(hub: HubState<'_>) -> CmdResult<hub_core::models::Catalog> {
    Ok(hub.inner().refresh_models().await)
}

#[tauri::command]
fn scores_status(hub: HubState) -> hub_core::scores::ScoresStatus {
    hub.scores_status()
}

#[tauri::command]
async fn refresh_scores(hub: HubState<'_>) -> CmdResult<hub_core::scores::ScoresStatus> {
    Ok(hub.inner().refresh_scores().await)
}

#[tauri::command]
async fn set_aa_key(hub: HubState<'_>, key: String) -> CmdResult<()> {
    with_keys(&hub, move |h| h.set_aa_key(&key)).await
}

/// Open the licence texts of the open-source software in the app.
#[tauri::command]
fn open_licenses(app: tauri::AppHandle) -> CmdResult<()> {
    let file = app.path().resource_dir().map_err(err)?.join("THIRD-PARTY-LICENSES.txt");
    if !file.is_file() {
        return Err("The licence file is missing from this build.".into());
    }
    let opener = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(opener).arg(&file).spawn().map_err(err)?;
    Ok(())
}

/// The credit Artificial Analysis asks for links to its site.
#[tauri::command]
fn open_aa() -> CmdResult<()> {
    std::process::Command::new("open").arg("https://artificialanalysis.ai").spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn open_aa_signup() -> CmdResult<()> {
    std::process::Command::new("open").arg("https://artificialanalysis.ai/data-api").spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn set_auto_upgrade_models(hub: HubState, on: bool) -> CmdResult<()> {
    hub.set_auto_upgrade_models(on).map_err(err)
}

#[tauri::command]
async fn set_archived(hub: HubState<'_>, project_id: Uuid, on: bool) -> CmdResult<()> {
    hub.inner().set_archived(project_id, on).await.map_err(err)
}

#[tauri::command]
fn older_reports(hub: HubState, project_id: Uuid) -> usize {
    hub.older_reports(project_id)
}

#[tauri::command]
fn projects_home(hub: HubState) -> (String, Option<String>) {
    hub.projects_home()
}

#[tauri::command]
fn set_projects_home(hub: HubState, folder: String) -> CmdResult<()> {
    hub.set_projects_home(&folder).map_err(err)
}

#[tauri::command]
fn folder_available(hub: HubState, project_id: Uuid) -> bool {
    hub.folder_available(project_id)
}

#[tauri::command]
async fn move_project(hub: HubState<'_>, project_id: Uuid, new_parent: String) -> CmdResult<String> {
    hub.inner().move_project(project_id, new_parent).await.map_err(err)
}

#[tauri::command]
async fn remove_project(hub: HubState<'_>, project_id: Uuid, trash_folder: bool) -> CmdResult<()> {
    hub.remove_project(project_id, trash_folder).await.map_err(err)
}

#[tauri::command]
fn is_project_folder(folder: String) -> bool {
    hub_core::transfer::is_project_folder(&folder)
}

#[tauri::command]
fn open_existing(hub: HubState, folder: String, name: Option<String>) -> CmdResult<hub_core::model::Project> {
    hub.open_existing(&folder, name).map_err(err)
}

#[tauri::command]
fn deliverables(hub: HubState, project_id: Uuid) -> CmdResult<Vec<hub_core::results::Deliverable>> {
    hub.deliverables(project_id).map_err(err)
}

#[tauri::command]
fn open_deliverable(hub: HubState, project_id: Uuid, path: String, reveal: bool) -> CmdResult<()> {
    let full = hub.deliverable_path(project_id, &path).map_err(err)?;
    let mut c = std::process::Command::new("open");
    if reveal || !hub_core::results::only_shows(&full) {
        c.arg("-R");
    }
    c.arg(full).spawn().map_err(err)?;
    Ok(())
}

#[tauri::command]
fn about_me(hub: HubState) -> (String, String) {
    (hub.about_me(), hub.about_me_path().map(|p| p.display().to_string()).unwrap_or_default())
}

#[tauri::command]
fn set_about_me(hub: HubState, text: String) -> CmdResult<()> {
    hub.set_about_me(text).map_err(err)
}

#[tauri::command]
fn show_about_me(hub: HubState) -> CmdResult<()> {
    let p = hub.about_me_path().ok_or_else(|| "no About me note".to_string())?;
    std::process::Command::new("open").arg("-R").arg(p).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn disk_use(hub: HubState, project_id: Uuid) -> CmdResult<hub_core::storage::DiskUse> {
    hub.disk_use(project_id).map_err(err)
}

#[tauri::command]
fn clean_build_files(hub: HubState, project_id: Uuid) -> CmdResult<u64> {
    hub.clean_build_files(project_id).map_err(err)
}

#[tauri::command]
async fn retry_agent(hub: HubState<'_>, agent_id: Uuid) -> CmdResult<()> {
    hub.inner().retry_agent(agent_id).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn agent_walls(hub: HubState<'_>) -> Result<std::collections::HashMap<String, bool>, String> {
    Ok(hub.walls().await.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

#[tauri::command]
fn protection_log(hub: HubState) -> Vec<serde_json::Value> {
    hub.protection_log()
}

#[tauri::command]
async fn test_protection(hub: HubState<'_>, project_id: Uuid) -> CmdResult<Vec<String>> {
    hub.inner().test_protection(project_id).await.map_err(err)
}

#[tauri::command]
fn set_protected_paths(hub: HubState, no_change: Vec<String>, no_access: Vec<String>) -> CmdResult<()> {
    hub.set_global_protected(no_change, no_access).map_err(err)
}

#[tauri::command]
async fn detect_providers() -> Vec<Detected> {
    providers::detect().await
}

/// Install one of the official tools and open its own sign-in page.
#[tauri::command]
async fn connect_start(hub: HubState<'_>, connect: ConnectState<'_>, kind: String) -> CmdResult<()> {
    let signed_out = hub.reconnect(&kind).map_err(err)?;
    connect.inner().start(&kind, signed_out).map_err(err)
}

#[tauri::command]
fn connect_status(connect: ConnectState) -> std::collections::HashMap<&'static str, Progress> {
    connect.status()
}

#[tauri::command]
fn connect_cancel(connect: ConnectState, kind: String) {
    connect.cancel(&kind)
}

/// The projects whose run stops when this AI is disconnected.
#[tauri::command]
fn runs_on_ai(hub: HubState, kind: String) -> CmdResult<Vec<String>> {
    hub.runs_on(&kind).map_err(err)
}

/// Stop using one of the official AIs here, and sign its tool out if asked.
#[tauri::command]
async fn disconnect_ai(hub: HubState<'_>, connect: ConnectState<'_>, kind: String, sign_out: bool) -> CmdResult<()> {
    connect.cancel(&kind);
    hub.inner().disconnect(&kind, sign_out).await.map_err(err)
}

/// Newer connectors for Claude Code and Codex than the ones in use.
#[tauri::command]
async fn connector_updates(hub: HubState<'_>) -> CmdResult<Vec<hub_core::connectors::ConnectorUpdate>> {
    hub.inner().connector_updates().await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn update_connector(hub: HubState<'_>, kind: String) -> CmdResult<()> {
    hub.inner().update_connector(&kind).await.map_err(|e| format!("{e:#}"))
}

/// Open Terminal with the official sign-in or install command for one agent,
/// for when Connect doesn't work. Only fixed commands, never text from the UI.
#[tauri::command]
async fn open_in_terminal(kind: String, action: String) -> CmdResult<()> {
    let command = hub_core::connect::terminal_command(&kind, &action).ok_or("unknown action")?;
    #[cfg(target_os = "macos")]
    {
        let text = command.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("tell application \"Terminal\"\nactivate\ndo script \"{text}\"\nend tell");
        std::process::Command::new("osascript").args(["-e", &script]).spawn().map_err(err)?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(format!("Open a terminal and run: {command}"))
    }
}

#[tauri::command]
fn role_presets() -> Vec<Role> {
    roles::presets()
}

/// Apps opened from Finder get a minimal PATH, so `npx`, `claude`, `codex` and
/// `agy` would not be found. Borrow the PATH from the user's login shell.
#[cfg(unix)]
fn inherit_login_shell_path() {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    if let Ok(out) = std::process::Command::new(shell).args(["-lc", "printf %s \"$PATH\""]).output() {
        if out.status.success() {
            if let Ok(path) = String::from_utf8(out.stdout) {
                if !path.trim().is_empty() {
                    std::env::set_var("PATH", path.trim());
                }
            }
        }
    }
}

// ---- Voice input (on-device Whisper) ----

#[tauri::command]
fn voice_status(v: VoiceState) -> voice::VoiceStatus {
    v.status()
}

#[tauri::command]
fn voice_download(v: VoiceState) -> CmdResult<()> {
    v.download().map_err(err)
}

#[tauri::command]
async fn voice_start(v: VoiceState<'_>) -> CmdResult<()> {
    let v = v.inner().clone();
    tokio::task::spawn_blocking(move || v.start()).await.map_err(err)?.map_err(err)
}

#[tauri::command]
fn voice_level(v: VoiceState) -> f32 {
    v.level()
}

#[tauri::command]
async fn voice_stop(v: VoiceState<'_>) -> CmdResult<String> {
    let v = v.inner().clone();
    tokio::task::spawn_blocking(move || v.stop()).await.map_err(err)?.map_err(err)
}

#[tauri::command]
fn voice_cancel(v: VoiceState) {
    v.cancel()
}

fn main() {
    look::choose_page();
    // The same binary doubles as the team-bus MCP server that agents launch.
    if std::env::args().any(|a| a == "--hub-bus") {
        if let Err(e) = hub_bus::run() {
            eprintln!("hub-bus: {e:#}");
            std::process::exit(1);
        }
        return;
    }

    #[cfg(unix)]
    inherit_login_shell_path();
    look::no_auto_full_screen_item();
    look::plain_quotes();

    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // The window only ever shows the app: a link dropped on it, say, must
        // not take its place.
        .plugin(tauri::plugin::Builder::<tauri::Wry>::new("stay").on_navigation(|_, url| own_page(url)).build())
        .setup(|app| {
            // The standard menu, plus Settings… (⌘,) in the app's own menu, View >
            // Team (⌘1), Notes (⌘2), Show/Hide Sidebar (⌘S), zoom (⌘=, ⌘−, ⌘0) and
            // Fill Screen (⌃⌘F), and Help.
            {
                use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu, HELP_SUBMENU_ID};
                let menu = Menu::default(app.handle())?;
                let toggle = MenuItem::with_id(app, "toggle_sidebar", "Show/Hide Sidebar", true, Some("Cmd+S"))?;
                let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("Cmd+,"))?;
                // Takes ⌃⌘F from macOS full screen, which goes solid (see look.rs).
                let fill = MenuItem::with_id(app, "fill_screen", "Fill Screen", true, Some("Ctrl+Cmd+F"))?;
                let team = MenuItem::with_id(app, "team", "Team", true, Some("Cmd+1"))?;
                let notes = MenuItem::with_id(app, "notes", "Notes", true, Some("Cmd+2"))?;
                // The page zooms itself, and takes ⌘+ too (App.tsx).
                let zoom_in = MenuItem::with_id(app, "zoom_in", "Zoom In", true, Some("Cmd+="))?;
                let zoom_out = MenuItem::with_id(app, "zoom_out", "Zoom Out", true, Some("Cmd+-"))?;
                let actual = MenuItem::with_id(app, "actual_size", "Actual Size", true, Some("Cmd+0"))?;
                let view = menu
                    .items()?
                    .into_iter()
                    .filter_map(|i| i.as_submenu().cloned())
                    .find(|m| m.text().map(|t| t == "View").unwrap_or(false));
                match view {
                    Some(v) => {
                        // The standard full screen item uses ⌃⌘F too; the green
                        // button still enters macOS full screen. (muda doesn't
                        // translate its "Toggle Full Screen" label, so matching
                        // the text is safe.)
                        for item in v.items()? {
                            if let tauri::menu::MenuItemKind::Predefined(p) = &item {
                                if p.text().map(|t| t.contains("Full Screen")).unwrap_or(false) {
                                    v.remove(&item)?;
                                }
                            }
                        }
                        let line = || PredefinedMenuItem::separator(app);
                        v.insert_items(&[&team, &notes, &toggle, &line()?, &actual, &zoom_in, &zoom_out, &line()?], 0)?;
                        v.append(&fill)?;
                    }
                    None => {
                        menu.append(&Submenu::with_items(app, "View", true, &[&team, &notes, &toggle, &actual, &zoom_in, &zoom_out, &fill])?)?;
                    }
                }
                // After About and its line, where Mac apps have it. Elsewhere
                // there's no app menu, and the first one will do.
                if let Some(first) = menu.items()?.first().and_then(|i| i.as_submenu()) {
                    let at = if cfg!(target_os = "macos") { 2 } else { 0 };
                    first.insert(&settings, at)?;
                    first.insert(&PredefinedMenuItem::separator(app)?, at + 1)?;
                }
                if let Some(help) = menu.get(HELP_SUBMENU_ID).and_then(|i| i.as_submenu().cloned()) {
                    help.append(&MenuItem::with_id(app, "quick_guide", "Quick Guide", true, None::<&str>)?)?;
                    help.append(&MenuItem::with_id(app, "trouble", "Something Not Working?", true, None::<&str>)?)?;
                    help.append(&MenuItem::with_id(app, "shortcuts", "Keyboard Shortcuts", true, Some("Cmd+/"))?)?;
                }
                app.set_menu(menu)?;
                app.on_menu_event(|app, ev| {
                    if ev.id() == "toggle_sidebar" {
                        let _ = app.emit("toggle-sidebar", ());
                    } else if ev.id() == "team" {
                        let _ = app.emit("show-view", "team");
                    } else if ev.id() == "notes" {
                        let _ = app.emit("show-view", "notes");
                    } else if ev.id() == "settings" {
                        let _ = app.emit("show-settings", ());
                    } else if ev.id() == "quick_guide" {
                        let _ = app.emit("show-guide", ());
                    } else if ev.id() == "trouble" {
                        let _ = app.emit("show-trouble", ());
                    } else if ev.id() == "shortcuts" {
                        let _ = app.emit("toggle-shortcuts", ());
                    } else if ev.id() == "zoom_in" {
                        let _ = app.emit("zoom", 1);
                    } else if ev.id() == "zoom_out" {
                        let _ = app.emit("zoom", -1);
                    } else if ev.id() == "actual_size" {
                        let _ = app.emit("zoom", 0);
                    } else if ev.id() == "fill_screen" {
                        if let Some(w) = app.get_webview_window("main") {
                            look::toggle_fill_screen(&w);
                        }
                    }
                });
            }
            if let Some(w) = app.get_webview_window("main") {
                look::before_load(&w);
            }
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db = data_dir.join("exarca-agents.db");
            let exe = std::env::current_exe()?;
            // Before the hub starts anything: agents find their tools on PATH.
            let node = data_dir.join("node");
            hub_core::connect::set_up_path(&node);
            let connect = Connect::new(&node)?;
            let hub = tauri::async_runtime::block_on(Hub::start(&db, Some((exe, vec!["--hub-bus".into()]))))?;

            // Forward every hub event to the UI.
            let mut rx = hub.subscribe();
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            let _ = handle.emit("hub-event", ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            });
            app.manage(hub);
            quit::ask_first(app.handle());
            app.manage(connect.clone());
            tauri::async_runtime::spawn(async move { connect.keep_node_current().await });
            app.manage(Arc::new(voice::Voice::new(&data_dir)));
            Ok(())
        })
        .manage(look::LookState::default())
        .on_page_load(|webview, load| {
            if load.event() == tauri::webview::PageLoadEvent::Finished {
                if let Some(w) = webview.app_handle().get_webview_window(webview.label()) {
                    look::page_loaded(&w);
                    #[cfg(feature = "proof")]
                    proof::start(&w);
                }
            }
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if quit::window_closing(window.app_handle()) {
                    api.prevent_close();
                }
            }
            if matches!(event, tauri::WindowEvent::Resized(_) | tauri::WindowEvent::Focused(_)) {
                if let Some(w) = window.app_handle().get_webview_window(window.label()) {
                    look::check_full_screen(&w);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(feature = "proof")]
            proof::proof_report,
            #[cfg(feature = "proof")]
            proof::proof_echo,
            #[cfg(feature = "proof")]
            proof::proof_mark,
            #[cfg(feature = "proof")]
            proof::proof_burst,
            #[cfg(feature = "proof")]
            proof::proof_keys,
            #[cfg(feature = "proof")]
            proof::proof_mouse,
            look::set_window_look,
            look::is_full_screen,
            look::reduces_transparency,
            background::pick_background,
            background::save_background,
            background::background,
            look::set_app_icon,
            list_projects,
            list_usage,
            plan_limits,
            open_usage_page,
            list_notes,
            search_notes,
            open_note,
            note_picture,
            show_note,
            create_project,
            update_project,
            start_run,
            stop_run,
            delete_project,
            list_agents,
            create_agent,
            update_agent,
            delete_agent,
            stop_agent,
            agent_statuses,
            cancel_turn,
            list_messages,
            send_message,
            respond_permission,
            role_presets,
            add_standing_rule,
            answer_question,
            protected_paths,
            protection_log,
            agent_walls,
            retry_agent,
            disk_use,
            about_me,
            deliverables,
            open_existing,
            is_project_folder,
            remove_project,
            projects_home,
            set_projects_home,
            folder_available,
            move_project,
            older_reports,
            set_archived,
            model_catalog,
            refresh_models,
            set_auto_upgrade_models,
            scores_status,
            research_status,
            refresh_scores,
            set_aa_key,
            open_aa,
            open_aa_signup,
            open_licenses,
            write_report,
            open_deliverable,
            found_agents,
            other_ais,
            save_other_ai,
            remove_other_ai,
            test_other_ai,
            endpoint_models,
            set_about_me,
            show_about_me,
            change_goal,
            attachments,
            attach_files,
            detach_file,
            clean_build_files,
            test_protection,
            show_project_folder,
            set_protected_paths,
            detect_providers,
            help_ask,
            open_in_terminal,
            connect_start,
            connect_status,
            connect_cancel,
            runs_on_ai,
            disconnect_ai,
            connector_updates,
            update_connector,
            voice_status,
            voice_download,
            voice_start,
            voice_level,
            voice_stop,
            voice_cancel,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Exarca Agents");
}
