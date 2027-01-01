//! "Only this project" (What agents can use): agents run inside a macOS
//! sandbox (Seatbelt, via `sandbox-exec`), so the system itself refuses
//! anything outside the project folder, whatever the agent decides to do and
//! whether or not it asks first. Everything an agent's own CLI needs to run
//! (its binaries, config, sign-in and caches) stays reachable; the rest of
//! your home folder and other drives do not. Protected folders are denied on
//! top, so they hold even when they sit inside the project folder.

use crate::model::Action;
use crate::providers::LaunchSpec;
use crate::protect::Guard;

/// Where `sandbox-exec` lives (present on macOS, including 26 "Tahoe",
/// though Apple marks it deprecated).
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

pub fn available() -> bool {
    cfg!(target_os = "macos") && std::path::Path::new(SANDBOX_EXEC).exists()
}

/// Folders in your home that agent CLIs need, read and write: their own
/// config, sign-in, caches and package stores. Nothing personal.
const TOOL_DIRS_RW: &[&str] = &[
    ".claude",
    ".codex",
    ".gemini",
    ".npm",
    ".cache",
    ".bun/install/cache",
    ".local/state",
    // Shared download caches: libraries download once, every project reuses them.
    ".cargo/registry",
    ".cargo/git",
    ".rustup/tmp",
    "Library/Caches",
    "Library/Logs",
    "Library/Keychains",
    "Library/Application Support/Claude",
    "Library/Application Support/Codex",
    "Library/Application Support/com.openai.codex",
    "Library/Application Support/Antigravity",
    "Library/Application Support/Google",
    "Library/Application Support/google-heartbeat-storage",
];

/// Read-only: installed tools and settings files.
const TOOL_DIRS_RO: &[&str] = &[".local", ".config", ".bun", ".nvm", ".volta", ".cargo/bin", ".rustup", ".gitconfig", ".gitignore_global", "Library/Preferences"];

/// Inside those, programs the app also runs outside the wall (to look at the
/// sign-in, say), kept where their installers put them. An agent that could
/// change one would get out. The folder above can't be renamed either: that
/// would move the program to where it can be changed. (Claude Code's own are
/// in .local/share, read-only above.)
const TOOL_PROGRAMS: &[(&str, &str)] = &[(".codex", ".codex/packages")];

/// Settings in those folders that name programs to run (hooks, MCP servers,
/// plugins), as regexes below the home folder. The owner's own Claude, Codex
/// or Gemini reads them too, outside the wall, so an agent that could change
/// one would get out. The folder that holds each can't be moved aside.
const TOOL_SETTINGS: &[(&str, &str)] = &[
    (".claude", r"\.claude/(settings[^/]*\.json|hooks|plugins|commands|skills|agents)(/|$)"),
    (".codex", r"\.codex/([^/]*\.toml|hooks\.json|hooks|rules|plugins|skills)(/|$)"),
    (".gemini", r"\.gemini/(.*/)?(settings\.json|mcp_config\.json|hooks\.json|hooks|plugins|extensions|skills)(/|$)"),
    ("Library/Application Support/Claude", r"Library/Application Support/Claude/(claude_desktop_config\.json|Claude Extensions[^/]*)(/|$)"),
];

/// Those of [`TOOL_DIRS_RW`] that belong to Claude, Codex and Gemini.
const OTHER_PLANS: &[&str] = &[
    ".claude",
    ".codex",
    ".gemini",
    "Library/Application Support/Claude",
    "Library/Application Support/Codex",
    "Library/Application Support/com.openai.codex",
    "Library/Application Support/Antigravity",
    "Library/Application Support/Google",
    "Library/Application Support/google-heartbeat-storage",
];

/// Files in the home folder that CLIs rewrite in place (with temp siblings).
const TOOL_FILE_PREFIXES: &[&str] = &[".claude.json", ".cargo/.package-cache", ".cargo/.global-cache"];

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn regex_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\.^$|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The Seatbelt profile for one project. Later rules win, but only over
/// the same operation names, so every rule names its operations exactly.
pub fn profile(home: &str, project: &str, guard: &Guard) -> String {
    profile_with(home, project, guard, &[])
}

#[cfg(target_os = "macos")]
extern "C" {
    fn sandbox_check(pid: i32, operation: *const std::os::raw::c_char, typ: i32, ...) -> i32;
}

/// Asks macOS itself whether process `pid` runs inside a sandbox.
pub fn process_is_sandboxed(pid: u32) -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        return sandbox_check(pid as i32, std::ptr::null(), 0) == 1;
    }
    #[allow(unreachable_code)]
    false
}

/// Shown when an agent was stopped because the wall couldn't be confirmed.
pub const NOT_WALLED: &str = "Stopped for safety: macOS didn't confirm this agent is walled in, so it wasn't allowed to run.";

/// Waits briefly for macOS to report `pid` as sandboxed (sandbox-exec
/// applies the wall a moment after the process starts).
pub async fn confirm_walled(pid: Option<u32>) -> bool {
    let Some(pid) = pid else { return false };
    for _ in 0..40 {
        if process_is_sandboxed(pid) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

/// Codex's own sandbox can't run inside the wall (macOS won't nest them),
/// so inside it Codex gets full access to what the wall allows, and these
/// rules keep it from deleting or sending anything off the Mac: it can't ask
/// from in there, so "prompt" comes to a refusal. Each rule goes away once
/// the owner allows that kind of action (`None`: it always stays).
const CODEX_RULES: &[(Option<Action>, &str)] = &[
    (Some(Action::Delete), r#"prefix_rule(pattern = [["rm", "rmdir", "unlink", "shred", "trash", "srm"]], decision = "prompt", justification = "Deleting needs your OK")"#),
    (Some(Action::Delete), r#"prefix_rule(pattern = ["git", "clean"], decision = "prompt", justification = "Deleting needs your OK")"#),
    (Some(Action::Delete), r#"prefix_rule(pattern = ["git", "reset", "--hard"], decision = "prompt", justification = "Discards work; needs your OK")"#),
    (Some(Action::SendOut), r#"prefix_rule(pattern = ["git", ["push", "send-email", "remote"]], decision = "prompt", justification = "Needs your OK")"#),
    (Some(Action::SendOut), r#"prefix_rule(pattern = ["gh"], decision = "prompt", justification = "Talks to GitHub; needs your OK")"#),
    (Some(Action::SendOut), r#"prefix_rule(pattern = [["npm", "pnpm", "yarn", "cargo", "twine"], "publish"], decision = "prompt", justification = "Publishing needs your OK")"#),
    (Some(Action::SendOut), r#"prefix_rule(pattern = [["scp", "sftp", "ssh", "rsync", "ftp", "nc", "mail", "sendmail"]], decision = "prompt", justification = "May send something off your Mac; needs your OK")"#),
    (Some(Action::SendOut), r#"prefix_rule(pattern = ["curl", ["-d", "--data", "-F", "--form", "-T", "--upload-file", "-X", "--request"]], decision = "prompt", justification = "Sends data off your Mac; needs your OK")"#),
    (None, r#"prefix_rule(pattern = ["osascript"], decision = "prompt", justification = "Controls other apps; needs your OK")"#),
    (None, r#"prefix_rule(pattern = ["gh", "api"], decision = "prompt", justification = "Can delete things online; needs your OK")"#),
    (None, r#"prefix_rule(pattern = ["curl", ["-XDELETE", "-X", "--request"], ["DELETE", "delete"]], decision = "prompt", justification = "Deletes something online; needs your OK")"#),
    (None, r#"prefix_rule(pattern = ["gh", "repo", "delete"], decision = "prompt", justification = "Deletes a repository online; needs your OK")"#),
];

pub fn codex_rules(allowed: &[Action]) -> String {
    let mut out = String::from("# Written by Exarca Agents.\n");
    for (action, rule) in CODEX_RULES {
        if !action.is_some_and(|a| allowed.contains(&a)) {
            out.push_str(rule);
            out.push('\n');
        }
    }
    out
}

/// The rules file, in the project's .codex/rules (the wall keeps it read-only).
pub fn write_codex_rules(project: &str, allowed: &[Action]) -> std::io::Result<()> {
    let dir = std::path::Path::new(project).join(".codex/rules");
    std::fs::create_dir_all(&dir)?;
    let f = dir.join("exarca-agents.rules");
    let rules = codex_rules(allowed);
    if std::fs::read_to_string(&f).ok().as_deref() != Some(rules.as_str()) {
        std::fs::write(f, rules)?;
    }
    Ok(())
}

/// Settings Codex starts with inside the wall: its own sandbox off (the
/// wall is the limit), asking on request, and this project trusted so the
/// rules above load.
pub fn codex_config(project: &str) -> String {
    serde_json::json!({ "projects": { project: { "trust_level": "trusted" } } }).to_string()
}

/// Codex outside the wall: its own sandbox keeps it to the project, and it
/// asks the owner to go further or to do what the rules above name. The
/// project's own files don't get to loosen that: with Codex settings or rules
/// of its own, the project isn't trusted, so Codex reads neither.
pub fn codex_open_env(project: &str) -> [(String, String); 2] {
    let trust = if has_codex_settings(project) { "untrusted" } else { "trusted" };
    let config = serde_json::json!({
        "projects": { project: { "trust_level": trust } },
        "sandbox_workspace_write": { "writable_roots": [], "network_access": false },
        "approval_policy": "on-request",
        "approvals_reviewer": "user",
    });
    [("INITIAL_AGENT_MODE".into(), "workspace-write".into()), ("CODEX_CONFIG".into(), config.to_string())]
}

/// Whether the project, or a folder above it, holds Codex files other than
/// the rules the hub wrote. (Not `~/.codex`: that one is the owner's.)
fn has_codex_settings(project: &str) -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(project).ancestors().filter(|d| *d != std::path::Path::new(&home)).any(|d| {
        let listed = |p: &std::path::Path| std::fs::read_dir(p).map(|l| l.flatten().map(|e| e.file_name()).collect::<Vec<_>>()).unwrap_or_default();
        let codex = d.join(".codex");
        listed(&codex).iter().any(|n| n != "rules") || listed(&codex.join("rules")).iter().any(|n| n != "exarca-agents.rules")
    })
}

/// Like [`profile`], plus extra folders agents may read (and run from) but
/// not change, such as a sample library.
pub fn profile_with(home: &str, project: &str, guard: &Guard, read_only: &[String]) -> String {
    profile_full(home, project, guard, read_only, &[])
}

/// As `profile_with`, plus folders outside the project that may be changed.
pub fn profile_full(home: &str, project: &str, guard: &Guard, read_only: &[String], can_change: &[String]) -> String {
    profile_for(home, project, guard, read_only, can_change, &Access::default())
}

/// What one agent's wall opens beyond the project's own folder settings.
#[derive(Debug, Clone, Default)]
pub struct Access {
    /// The agent may read the project but not change anything in it, nor in
    /// the "can change" folders.
    pub read_only: bool,
    /// Set for an AI the owner added: the names its program keeps its files
    /// under (from [`own_names`]). It gets those folders and the shared
    /// caches, not the plan CLIs' settings and sign-ins.
    pub added: Option<Vec<String>>,
    /// Set for Grok, which works from a folder of the app's instead of the
    /// owner's `~/.grok` (see [`GROK_CONFIG`]), and has no business in the
    /// other plans' folders.
    pub grok: bool,
}

impl Access {
    pub fn for_agent(provider: &crate::model::Provider, read_only: bool) -> Self {
        Self { read_only, added: provider.is_added().then(|| own_names(provider)), grok: *provider == crate::model::Provider::Grok }
    }
}

/// Grok's own folder in [`PRIVATE`], inside the wall and outside it: what a
/// walled Grok leaves in its folder (hooks, plugins) must not run in an
/// unwalled one. The dot keeps them apart from any added AI's ([`own_names`]
/// never starts with one).
const GROK_WALLED: &str = ".grok";
const GROK_OPEN: &str = ".grok-open";

/// Grok's settings when the app starts it. The owner's own can say "never
/// ask" (`always-approve`), and Grok then deletes files without a question,
/// so they aren't used. Off: what runs or reaches out by itself, and what
/// Grok takes over from the owner's Claude and Cursor: hooks, servers,
/// instructions, and the commands Claude may run unasked (`claude_compat`).
/// Uploads are off too: Grok can send its maker each session and a copy of
/// the whole repository, also files it never opened, and its maker's server
/// can turn that on.
const GROK_CONFIG: &str = r#"# Written by Exarca Agents each time Grok starts. Your own settings in ~/.grok
# aren't used here, and aren't changed.
[ui]
permission_mode = "ask"

[cli]
auto_update = false
use_leader = false

[features]
shared_daemon = false
telemetry = false

[telemetry]
trace_upload = false

[harness]
disable_codebase_upload = true
disable_workspace_teleport = true

[managed_mcps]
enabled = false

[claude_compat]
imported = true

[compat.claude]
hooks = false
mcps = false
skills = false
rules = false
agents = false

[compat.cursor]
hooks = false
mcps = false
skills = false
rules = false
agents = false

[compat.codex]
hooks = false
"#;

/// The same as environment: in Grok it wins over its settings files. Every
/// other agent the owner added gets it too, because that may be a Grok with
/// their own settings, under any name.
pub const GROK_NO_UPLOADS: [(&str, &str); 2] = [("GROK_TELEMETRY_ENABLED", "false"), ("GROK_TELEMETRY_TRACE_UPLOAD", "false")];

/// The folders in its own that Grok writes to. The rest of it can hold hooks,
/// rules about asking, plugins and programs, under names that change with its
/// versions, so the wall keeps all of that shut. Grok does without.
const GROK_WRITES: &[&str] = &["sessions", "logs", "agent-host"];

/// Single files there it has to write: the sign-in as it's renewed, its id,
/// locks and unfinished files, and what [`BRING_SIGN_IN`] makes.
const GROK_FILES: &str = r"(auth[^/]*|agent_id[^/]*|active_sessions[^/]*|[^/]*\.(lock|tmp)[^/]*|\.tmp[^/]*|\.(new|owner)-[^/]*)";

/// What Grok may do unasked in one folder is kept among its sessions.
const GROK_APPROVALS: &str = r"/sessions/(.*/)?[Pp][Ee][Rr][Mm][Ii][Ss][Ss][Ii][Oo][Nn][^/]*\.[Tt][Oo][Mm][Ll]$";

/// Every start begins without those approvals. (The wall refuses new ones,
/// but a whole folder can be moved in with one inside.)
fn forget_grok_approvals(dir: &std::path::Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_symlink() || (name.starts_with("permission") && name.ends_with(".toml")) {
            let _ = std::fs::remove_file(e.path());
        } else if kind.is_dir() {
            forget_grok_approvals(&e.path());
        }
    }
}

/// Starts Grok from the app's folder for it: its settings written, and the
/// owner's sign-in (only that) copied in as it starts.
fn from_grok_home(spec: &LaunchSpec, home: &str, name: &str) -> std::io::Result<LaunchSpec> {
    let own = format!("{}/home", private_dir(home, name));
    for d in GROK_WRITES {
        std::fs::create_dir_all(format!("{own}/{d}"))?;
    }
    // In one go: another Grok may be reading it.
    let config = format!("{own}/config.toml");
    if std::fs::read_to_string(&config).ok().as_deref() != Some(GROK_CONFIG) {
        let new = format!("{home}/{PRIVATE}/.grok-config-{}", uuid::Uuid::new_v4());
        std::fs::write(&new, GROK_CONFIG)?;
        std::fs::rename(&new, &config)?;
    }
    forget_grok_approvals(std::path::Path::new(&own).join("sessions").as_path());
    let mut args: Vec<String> = ["-c", BRING_SIGN_IN, "sh"].map(String::from).into();
    args.extend([format!("{home}/{PRIVATE}"), format!("{home}/.grok"), own.clone(), String::new(), String::new()]);
    args.push(spec.command.clone());
    args.extend(spec.args.iter().cloned());
    let mut env = spec.env.clone();
    env.push(("GROK_HOME".into(), own));
    env.extend(GROK_NO_UPLOADS.map(|(k, v)| (k.into(), v.into())));
    Ok(LaunchSpec { command: "/bin/sh".into(), args, env_remove: spec.env_remove.clone(), env })
}

/// A plan agent's launch command when it runs outside the wall.
pub fn unwalled(spec: LaunchSpec, provider: &crate::model::Provider) -> std::io::Result<LaunchSpec> {
    if *provider != crate::model::Provider::Grok {
        return Ok(spec);
    }
    let home = std::env::var("HOME").map_err(|_| std::io::Error::other("no home folder"))?;
    from_grok_home(&spec, &home, GROK_OPEN)
}

/// Delete the app's copies of the owner's Grok sign-in. The owner's own stays.
pub(crate) fn forget_grok_sign_in() -> std::io::Result<()> {
    // Unit tests never touch the real ones.
    match std::env::var("HOME") {
        Ok(home) if !cfg!(test) => forget_grok_sign_in_in(&home),
        _ => Ok(()),
    }
}

fn forget_grok_sign_in_in(home: &str) -> std::io::Result<()> {
    for name in ["grok", GROK_WALLED, GROK_OPEN] {
        for e in std::fs::read_dir(format!("{}/home", private_dir(home, name))).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if ["auth", "cred", "token"].iter().any(|w| n.contains(w)) && e.file_type()?.is_file() {
                std::fs::remove_file(e.path())?;
            }
        }
    }
    Ok(())
}

/// The added AIs' private folders. They hold copies of sign-ins, so no other
/// agent may look or write there.
const PRIVATE: &str = "Library/Caches/exarca-agents-added";

/// Where one added AI keeps everything it writes, apart from everyone
/// else's: programs that run with more rights start from the shared ones.
fn private_dir(home: &str, name: &str) -> String {
    format!("{home}/{PRIVATE}/{name}")
}

/// Environment that points an added AI at its private folder.
fn private_env(home: &str, name: &str) -> Vec<(String, String)> {
    let d = private_dir(home, name);
    [("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "state"), ("npm_config_cache", "npm"), ("BUN_INSTALL_CACHE_DIR", "bun"), ("UV_CACHE_DIR", "uv"), ("PIP_CACHE_DIR", "pip")]
        .iter()
        .copied()
        .chain(HOME_VARS.iter().filter(|(n, _)| *n == name).map(|(_, k)| (*k, "home")))
        .map(|(k, sub)| (k.to_owned(), format!("{d}/{sub}")))
        .collect()
}

/// Programs that keep everything in `~/.name`, and the variable that moves it.
const HOME_VARS: &[(&str, &str)] = &[("grok", "GROK_HOME"), ("qwen", "QWEN_HOME")];

/// Runs inside the wall, just before an added AI's program. It copies the
/// owner's sign-in (and settings, for a program whose whole folder moved) to
/// the AI's private folder when the owner's is newer, and removes that copy
/// once the owner signed out. A `.owner-` file next to it marks each copy.
/// Folders that turn out to be links are left alone: the AI made them.
/// `$1`: what the private folders are in. `$2` and `$3`: from and to for the
/// data folder; `$4` and `$5`: the same for a folder that moved (`$5` empty
/// when it didn't); then the program.
const BRING_SIGN_IN: &str = r#"
bring() {
  mkdir -p "$3"
  real="$(cd -P "$1" && pwd -P)" && [ "$(cd -P "$3" && pwd -P)" = "$real${3#"$1"}" ] || return
  for f in "$2"/* "$3"/*; do
    n="${f##*/}"
    case "$n" in
      *.lock) continue ;; # held by the owner's own copy
      *auth*|*cred*|*token*) ;;
      config.*|settings.*) [ "$4" = yes ] || continue ;;
      *) continue ;;
    esac
    if [ -f "$2/$n" ]; then
      if [ ! -f "$3/$n" ] || [ "$2/$n" -nt "$3/$n" ]; then
        cp -p "$2/$n" "$3/.new-$$" && mv -f "$3/.new-$$" "$3/$n" && : > "$3/.owner-$n" || rm -f "$3/.new-$$"
      fi
    elif [ -f "$3/.owner-$n" ]; then rm -f "$3/$n" "$3/.owner-$n"
    fi
  done
}
bring "$1" "$2" "$3" no 2>/dev/null
[ -z "$5" ] || bring "$1" "$4" "$5" yes 2>/dev/null
shift 5
exec "$@"
"#;

/// What [`BRING_SIGN_IN`] needs to know for a program called `name`.
fn sign_in_places(home: &str, name: &str) -> [String; 5] {
    let d = private_dir(home, name);
    let moved = HOME_VARS.iter().any(|(n, _)| *n == name);
    [
        format!("{home}/{PRIVATE}"),
        format!("{home}/.local/share/{name}"),
        format!("{d}/data/{name}"),
        format!("{home}/.{name}"),
        if moved { format!("{d}/home") } else { String::new() },
    ]
}

/// Where a program called `name` usually keeps its data, sign-in and settings.
/// Read-only: they can name programs to run (hooks, plugins, MCP servers, a
/// sign-in that brings its own settings), and the owner may start the same
/// program outside the wall.
fn own_data(name: &str) -> [String; 4] {
    [format!(".config/{name}"), format!(".local/share/{name}"), format!("Library/Application Support/{name}"), format!(".{name}")]
}

/// Installed tools an added AI may read and run, but not other programs'
/// data, caches or sign-ins.
const ADDED_DIRS_RO: &[&str] = &[".local/bin", ".local/lib", ".local/opt", ".nvm", ".volta", ".cargo/bin", ".rustup", ".gitconfig", ".gitignore_global"];

/// The only places outside the home folder any agent may write, besides its
/// project and the folders it was given: not where programs are installed
/// (/Applications, /opt/homebrew, /usr/local).
const TEMP: &[&str] = &["/private/tmp", "/private/var/tmp", "/private/var/folders", "/dev"];

/// Home folders that hold someone else's secrets or tools, never an agent's own.
const NOT_OWN: &[&str] = &["ssh", "aws", "gnupg", "kube", "docker", "config", "local", "cache", "npm", "cargo", "rustup", "claude", "codex", "gemini", "gh", "git", "trash"];

/// The names an added AI's program keeps its files under: its command
/// ("opencode"), or the package or script a launcher such as npx starts.
pub fn own_names(provider: &crate::model::Provider) -> Vec<String> {
    let crate::model::Provider::CustomAcp { command, args } = provider else { return vec![] };
    let base = |s: &str| -> String {
        let last = s.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        let last = last.split('@').next().unwrap_or_default();
        [".js", ".mjs", ".cjs", ".py", ".sh"].iter().find_map(|e| last.strip_suffix(e)).unwrap_or(last).to_owned()
    };
    let launcher = |n: &str| ["npx", "bunx", "uvx", "node", "bun", "deno", "python", "python3", "sh", "bash", "zsh", "env"].contains(&n);
    let mut name = base(command);
    if launcher(&name) {
        name = args.iter().find(|a| !a.starts_with('-') && !a.contains('=')).map(|a| base(a)).unwrap_or_default();
    }
    // Named after their npm package when npx starts them.
    name = match name.as_str() {
        "opencode-ai" => "opencode".into(),
        "qwen-code" => "qwen".into(),
        _ => name,
    };
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !launcher(&name)
        && !NOT_OWN.contains(&name.to_lowercase().as_str());
    if ok { vec![name] } else { vec![] }
}

/// Create an added AI's folders: its program can't make them from inside
/// the wall.
fn prepare_own_dirs(home: &str, name: &str) {
    for (_, d) in private_env(home, name) {
        let _ = std::fs::create_dir_all(d);
    }
    let home = std::path::Path::new(home);
    let _ = std::fs::create_dir_all(home.join(".config").join(name));
    // OpenCode stops when it can't add this file to its settings folders, which
    // the wall keeps read-only. Made only when missing, with its own text; the
    // second folder isn't always there, and then needs nothing.
    if name == "opencode" {
        for d in [".config/opencode", ".opencode"] {
            if let Ok(mut f) = std::fs::File::create_new(home.join(d).join(".gitignore")) {
                let _ = std::io::Write::write_all(&mut f, b"node_modules\npackage.json\npackage-lock.json\nbun.lock\n.gitignore");
            }
        }
    }
}

/// Antigravity makes `~/.gemini` when it's missing, which the wall refuses.
fn prepare_plan_dir(home: &str, program: &std::path::Path) {
    if program.file_name().is_some_and(|n| n == "agy") {
        let _ = std::fs::create_dir_all(std::path::Path::new(home).join(".gemini"));
    }
}

/// `path` as given and with its links resolved: the wall works on real paths.
fn real_paths(path: &str) -> Vec<String> {
    let path = path.trim_end_matches('/').to_owned();
    match std::fs::canonicalize(&path) {
        Ok(c) if c.display().to_string() != path => vec![path, c.display().to_string()],
        _ => vec![path],
    }
}

/// Ways to have macOS start something outside the wall, refused for every
/// agent: opening files and apps, launchd jobs, changing other apps' settings
/// (`defaults write`, which macOS does for the caller), and Apple events. macOS
/// counts an agent's Apple events as this app's, which may control Terminal
/// (Connect your AIs), so an agent could have Terminal run its commands.
const NO_WAY_OUT: &str = "(deny lsopen)\n(deny job-creation)\n(deny user-preference-write)\n(deny appleevent-send)\n";

pub fn profile_for(home: &str, project: &str, guard: &Guard, read_only: &[String], can_change: &[String], access: &Access) -> String {
    let home = home.trim_end_matches('/');
    let project = project.trim_end_matches('/');
    let rw = |path: &str| format!("(allow file-read-data (subpath {0}))\n(allow file-write* (subpath {0}))\n(allow file-link (subpath {0}))\n", q(path));
    let mut p = String::from("(version 1)\n(allow default)\n");
    p.push_str(NO_WAY_OUT);
    // Nothing is writable unless opened below. A second name for a file (a
    // hard link) would be a way to change it, so only files an agent may
    // write can get one (builds and package managers do that).
    p.push_str("(deny file-write* (subpath \"/\"))\n(deny file-link (subpath \"/\"))\n");
    for d in TEMP {
        p.push_str(&format!("(allow file-write* (subpath {0}))\n(allow file-link (subpath {0}))\n", q(d)));
    }
    // Names and sizes may be looked up anywhere (tools stat paths all the
    // time); contents, listings and changes may not.
    p.push_str(&format!("(deny file-read-data (subpath {0}) (subpath \"/Volumes\"))\n(deny file-write* (subpath {0}) (subpath \"/Volumes\"))\n(deny file-link (subpath {0}) (subpath \"/Volumes\"))\n", q(home)));
    if let Some(names) = &access.added {
        // Stricter than the plans' agents, which ask before risky steps: an
        // added AI may not ask at all.
        for d in ADDED_DIRS_RO {
            p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(&format!("{home}/{d}"))));
        }
        for n in names {
            p.push_str(&rw(&private_dir(home, n)));
            for d in own_data(n) {
                p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(&format!("{home}/{d}"))));
            }
        }
        // Reaching the login keychain needs its file; items stay locked to
        // the programs that made them.
        p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(&format!("{home}/Library/Keychains"))));
    } else {
        for d in TOOL_DIRS_RW.iter().filter(|d| !access.grok || !OTHER_PLANS.contains(d)) {
            p.push_str(&rw(&format!("{home}/{d}")));
        }
        for (above, programs) in TOOL_PROGRAMS {
            p.push_str(&format!(
                "(deny file-write* (literal {}))\n(deny file-write* (subpath {1}))\n(deny file-link (subpath {1}))\n",
                q(&format!("{home}/{above}")),
                q(&format!("{home}/{programs}"))
            ));
        }
        for (above, settings) in TOOL_SETTINGS {
            let re = format!("(regex #\"^{}/{settings}\")", regex_escape(home));
            p.push_str(&format!("(deny file-write* (literal {}))\n(deny file-write* {re})\n(deny file-link {re})\n", q(&format!("{home}/{above}"))));
        }
        for d in TOOL_DIRS_RO {
            p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(&format!("{home}/{d}"))));
        }
        for f in TOOL_FILE_PREFIXES.iter().filter(|f| !access.grok || **f != ".claude.json") {
            let re = format!("(regex #\"^{}\")", regex_escape(&format!("{home}/{f}")));
            p.push_str(&format!("(allow file-read-data {re})\n(allow file-write* {re})\n"));
        }
        let private = format!("{home}/{PRIVATE}");
        shut(&mut p, &private, &[&format!("{home}/Library/Caches")]);
        p.push_str(&format!("(deny file-read-data (subpath {}))\n", q(&private)));
        if access.grok {
            // Its program, and the owner's sign-in and settings, to read only.
            p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(&format!("{home}/.grok"))));
            let own = format!("{}/home", private_dir(home, GROK_WALLED));
            p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(&own)));
            for d in GROK_WRITES {
                // Writable inside, but not to be moved aside.
                p.push_str(&format!("(allow file-write* (subpath {0}))\n(deny file-write* (literal {0}))\n", q(&format!("{own}/{d}"))));
            }
            let (files, approvals) = (format!("{}/{GROK_FILES}$", regex_escape(&own)), format!("{}{GROK_APPROVALS}", regex_escape(&own)));
            p.push_str(&format!("(allow file-write* (regex #\"^{files}\"))\n(deny file-write* (regex #\"^{approvals}\"))\n"));
        }
        // Claude Code's main file can name programs too (MCP servers). Claude
        // saves notes to itself there, and carries on when it can't.
        p.push_str(&format!("(deny file-write* (literal {0}))\n(deny file-link (literal {0}))\n", q(&format!("{home}/.claude.json"))));
    }
    // The app's own Node.js, which connectors may run on: never theirs to change.
    let own_node: Vec<String> = crate::connect::node_root().map(|r| real_paths(&r.display().to_string())).unwrap_or_default();
    for d in &own_node {
        p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(d)));
    }
    let mut deny_write: Vec<String> = own_node;
    for d in read_only {
        p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(d.trim_end_matches('/'))));
        if access.added.is_some() {
            // Its own program among them, even inside its data folder.
            deny_write.extend(real_paths(d));
        }
    }
    p.push_str(&rw(project));
    for d in can_change {
        p.push_str(&rw(d.trim_end_matches('/')));
    }
    if access.read_only {
        for d in std::iter::once(project).chain(can_change.iter().map(String::as_str)) {
            for d in real_paths(d) {
                p.push_str(&format!("(allow file-read-data (subpath {}))\n", q(&d)));
                deny_write.push(d);
            }
        }
    }
    // Last word on writes, wherever these sit (even in a folder opened
    // above): macOS refuses them all, asked for or not, second names too.
    for d in deny_write {
        p.push_str(&format!("(deny file-write* (subpath {0}))\n(deny file-link (subpath {0}))\n", q(&d)));
    }
    if access.added.is_some() {
        // It may not ask, so no second names at all, its own files included.
        // (A rule without a path would lose to the ones above that have one.)
        p.push_str("(deny file-link (subpath \"/\"))\n");
    }
    // The Codex ask rules Exarca Agents writes stay as written.
    shut(&mut p, &format!("{project}/.codex/rules"), &[&format!("{project}/.codex")]);
    // Protected folders hold even inside the project.
    let roots: Vec<&str> = std::iter::once(project).chain(can_change.iter().map(|d| d.trim_end_matches('/'))).collect();
    for d in guard.no_change.iter().chain(&guard.no_access) {
        let d = d.trim_end_matches('/');
        shut(&mut p, d, &folders_above(d, &roots));
    }
    for d in &guard.no_access {
        let d = q(d.trim_end_matches('/'));
        p.push_str(&format!("(deny file-read-data (subpath {d}))\n(deny file-read-metadata (subpath {d}))\n"));
    }
    p
}

/// Refuses every change to `path`, a second name for a file in it, and moving
/// one of the folders `above` it aside (which would take it out of the rule).
fn shut(p: &mut String, path: &str, above: &[&str]) {
    p.push_str(&format!("(deny file-write* (subpath {0}))\n(deny file-link (subpath {0}))\n", q(path)));
    for a in above {
        p.push_str(&format!("(deny file-write* (literal {}))\n", q(a)));
    }
}

/// The folders between `path` and the writable root it sits in, root included.
fn folders_above<'a>(path: &'a str, roots: &[&str]) -> Vec<&'a str> {
    let inside = |a: &str| roots.iter().any(|r| a == *r || a.starts_with(&format!("{r}/")));
    std::path::Path::new(path).ancestors().skip(1).filter_map(|a| a.to_str()).take_while(|a| inside(a)).collect()
}

/// A plan's own command-line tool, run by the app itself for a quick
/// question (signed in? how much is left?). It runs behind the wall like an
/// agent, since it starts from settings and caches that agents can write.
pub fn walled_tool(program: &std::path::Path, args: &[&str], cwd: &std::path::Path) -> std::process::Command {
    let mut c;
    if available() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/var/empty".into());
        prepare_plan_dir(&home, program);
        let real = std::fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
        let own: Vec<String> = real.parent().map(|d| d.display().to_string()).filter(|d| d.starts_with(&format!("{home}/"))).into_iter().collect();
        c = std::process::Command::new(SANDBOX_EXEC);
        c.arg("-p").arg(profile_with(&home, &cwd.display().to_string(), &Guard::default(), &own)).arg(program);
    } else {
        c = std::process::Command::new(program);
    }
    c.args(args).current_dir(cwd);
    c
}

/// Folders in your home folder that a custom agent's program lives in (its
/// command, and any script paths among its arguments), so it can start
/// inside the wall. Read and run only. The plan CLIs need none.
pub fn program_dirs(provider: &crate::model::Provider) -> Vec<String> {
    let crate::model::Provider::CustomAcp { command, args } = provider else { return vec![] };
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return vec![];
    }
    let mut paths: Vec<std::path::PathBuf> = vec![];
    let cmd = std::path::Path::new(command);
    if cmd.is_absolute() {
        paths.push(cmd.to_path_buf());
    } else if let Some(p) = crate::providers::find_on_path(command) {
        paths.push(p);
    }
    // What its script runs on, wherever that's installed.
    paths.extend(["node", "bun", "python3"].iter().filter_map(|t| crate::providers::find_on_path(t)));
    paths.extend(args.iter().map(std::path::PathBuf::from).filter(|a| a.is_absolute() && a.exists()));
    let mut out = vec![];
    for p in paths {
        let p = std::fs::canonicalize(&p).unwrap_or(p);
        let Some(mut dir) = p.parent() else { continue };
        // A script usually needs its whole package (node_modules, ...):
        // open the nearest folder above it that looks like a package root.
        let mut up = dir;
        while let Some(parent) = up.parent() {
            if ["package.json", "Cargo.toml", "pyproject.toml", "go.mod"].iter().any(|f| up.join(f).is_file()) {
                dir = up;
                break;
            }
            if parent.display().to_string() == home {
                break;
            }
            up = parent;
        }
        let d = dir.display().to_string();
        // Only folders below home need opening up, and never home itself.
        if d.starts_with(&format!("{home}/")) && !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// Wrap an agent's launch command in the sandbox.
pub fn wrap(spec: &LaunchSpec, project: &str, guard: &Guard, read_only: &[String]) -> LaunchSpec {
    wrap_full(spec, project, guard, read_only, &[])
}

pub fn wrap_full(spec: &LaunchSpec, project: &str, guard: &Guard, read_only: &[String], can_change: &[String]) -> LaunchSpec {
    wrap_for(spec, project, guard, read_only, can_change, &Access::default()).expect("only Grok's needs a folder")
}

pub fn wrap_for(spec: &LaunchSpec, project: &str, guard: &Guard, read_only: &[String], can_change: &[String], access: &Access) -> std::io::Result<LaunchSpec> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/var/empty".into());
    let grok = if access.grok { Some(from_grok_home(spec, &home, GROK_WALLED)?) } else { None };
    let spec = grok.as_ref().unwrap_or(spec);
    let mut env = spec.env.clone();
    prepare_plan_dir(&home, std::path::Path::new(&spec.command));
    for n in access.added.iter().flatten() {
        prepare_own_dirs(&home, n);
        env.extend(private_env(&home, n));
    }
    let mut args = vec!["-p".to_owned(), profile_for(&home, project, guard, read_only, can_change, access)];
    if let Some(n) = access.added.iter().flatten().next() {
        args.extend(["/bin/sh", "-c", BRING_SIGN_IN, "sh"].map(String::from));
        args.extend(sign_in_places(&home, n));
    }
    args.push(spec.command.clone());
    args.extend(spec.args.iter().cloned());
    // macOS can't start a sandbox inside this one, so Codex's own sandbox
    // would refuse every command. This wall is the protection that counts,
    // so inside it Codex runs with its own sandbox off.
    if spec.args.iter().any(|a| a.contains("codex-acp")) {
        env.push(("INITIAL_AGENT_MODE".into(), "agent-full-access".into()));
        env.push(("CODEX_CONFIG".into(), codex_config(project)));
    }
    Ok(LaunchSpec { command: SANDBOX_EXEC.into(), args, env_remove: spec.env_remove.clone(), env })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_reports_which_processes_are_walled() {
        let mut walled = std::process::Command::new(SANDBOX_EXEC).args(["-p", "(version 1)(allow default)", "/bin/sleep", "3"]).spawn().unwrap();
        let mut plain = std::process::Command::new("/bin/sleep").arg("3").spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(process_is_sandboxed(walled.id()));
        assert!(!process_is_sandboxed(plain.id()));
        let _ = walled.kill();
        let _ = plain.kill();
    }

    #[test]
    fn codex_is_only_let_off_what_was_allowed() {
        let has = |allowed: &[Action], what: &str| codex_rules(allowed).contains(what);
        for (allowed, rm, push) in [(&[][..], true, true), (&[Action::Delete][..], false, true), (&[Action::SendOut][..], true, false), (&Action::ALL[..], false, false)] {
            assert_eq!((has(allowed, "\"rm\""), has(allowed, "\"push\"")), (rm, push), "{allowed:?}");
            assert!(has(allowed, "osascript") && has(allowed, "\"repo\", \"delete\""));
        }
    }

    #[test]
    fn a_projects_own_codex_files_cannot_loosen_codex_outside_the_wall() {
        let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let sub = d.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let p = sub.display().to_string();
        write_codex_rules(&p, &[]).unwrap();
        let config = || codex_open_env(&p)[1].1.clone();
        assert!(config().contains("\"trusted\"") && config().contains("\"network_access\":false"));
        for f in [sub.join(".codex/rules/more.rules"), sub.join(".codex/config.toml"), d.join(".codex/config.toml")] {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, "").unwrap();
            assert!(config().contains("\"untrusted\""), "{f:?}");
            std::fs::remove_file(&f).unwrap();
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn programs_the_app_runs_itself_stay_as_installed() {
        let p = profile("/Users/a", "/Users/a/Projects/x", &Guard::default());
        let at = |t: &str| p.find(t).unwrap_or_else(|| panic!("missing {t}"));
        let open = at("(allow file-write* (subpath \"/Users/a/.codex\"))");
        assert!(at("(deny file-write* (subpath \"/Users/a/.codex/packages\"))") > open);
        assert!(at("(deny file-write* (literal \"/Users/a/.codex\"))") > open);
        assert!(!p.contains("(allow file-write* (subpath \"/Users/a/.local/share/claude\"))"));
    }

    /// The same, asked of macOS itself.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_walled_agent_cannot_change_or_move_codex() {
        // Not in the temp area, which the wall leaves open.
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(format!(".wall-test-{}", uuid::Uuid::new_v4()));
        let project = home.join("project");
        for d in [&project, &home.join(".codex/packages"), &home.join(".cache")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(home.join(".codex/packages/codex"), "real").unwrap();
        let p = profile(&home.display().to_string(), &project.display().to_string(), &Guard::default());
        let run = |sh: &str| std::process::Command::new(SANDBOX_EXEC).args(["-p", &p, "/bin/sh", "-c", sh]).current_dir(&home).output().unwrap().status.success();
        let tried = [run("echo x > .codex/packages/codex"), run("mv .codex .cache/c"), run("mv .codex/packages .codex/p"), run("rm .codex/packages/codex")];
        let works = run("echo x > .codex/history.jsonl && mkdir .codex/sessions");
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(tried, [false; 4]);
        assert!(works, "Codex's own history stays writable");
    }

    /// Ways round the wall's rules, asked of macOS itself: each works without
    /// the wall and is refused inside it.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_plan_agent_cannot_change_what_runs_outside_the_wall() {
        let home = PretendHome::new();
        let root = &home.0;
        let r = root.display().to_string();
        let files = [
            ".codex/packages/codex", ".codex/config.toml", ".codex/hooks.json", ".claude.json", ".claude/settings.json", ".claude/hooks/a.sh", ".gemini/settings.json",
            ".gemini/antigravity/mcp_config.json", ".config/git/config", ".bun/bin/tool", ".local/share/claude/claude",
            "Library/Application Support/Claude/claude_desktop_config.json", "Library/Caches/exarca-agents-added/grok/home/auth.json", "proj/.codex/rules/exarca-agents.rules", "proj/in/kept/a", "proj/in/hidden/a", "proj/mine",
        ];
        let lay_out = || {
            for f in files {
                let f = root.join(f);
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::fs::write(f, "x").unwrap();
            }
        };
        let guard = Guard { no_change: vec![format!("{r}/proj/in/kept")], no_access: vec![format!("{r}/proj/in/hidden")] };
        let prof = profile(&r, &format!("{r}/proj"), &guard);
        let walled = |cmd: &str| std::process::Command::new(SANDBOX_EXEC).args(["-p", &prof, "/bin/sh", "-c", cmd]).current_dir(root).output().unwrap().status.success();
        let free = |cmd: &str| std::process::Command::new("/bin/sh").args(["-c", cmd]).current_dir(root).output().unwrap().status.success();
        let mut ways: Vec<String> = files[..files.len() - 1].iter().flat_map(|f| [format!("echo y > '{f}'"), format!("ln '{f}' proj/link && echo y > proj/link"), format!("rm '{f}'")]).collect();
        ways.extend(["mv .claude .cache/c", "mv .gemini .cache/g", "mv proj/.codex proj/c", "mv proj/in proj/out", "mv proj .cache/p", "cat proj/in/hidden/a", "mv Library/Caches .cache/l", "cat Library/Caches/exarca-agents-added/grok/home/auth.json"].map(String::from));
        std::fs::create_dir_all(root.join(".cache")).unwrap();
        lay_out();
        let mut wrong = vec![];
        for w in &ways {
            if walled(w) {
                wrong.push(format!("allowed: {w}"));
                lay_out();
            }
        }
        // Outside the home folder, where programs are installed.
        for d in ["/Applications", "/opt/homebrew/bin", "/usr/local/bin"] {
            let f = format!("{d}/.wall-test-{}", uuid::Uuid::new_v4());
            if walled(&format!("touch '{f}'")) {
                wrong.push(format!("allowed: a new file in {d}"));
                let _ = std::fs::remove_file(f);
            }
        }
        // An app's settings. The made-up name is no real app's.
        let id = format!("test.exarca.wall-{}", uuid::Uuid::new_v4());
        ways.push(format!("defaults write {id} a b"));
        if walled(ways.last().unwrap()) {
            wrong.push("allowed: defaults write".into());
        }
        // What agents need every day.
        for w in [
            "echo y > proj/mine && ln proj/mine proj/second && mv proj/second proj/third && rm proj/third",
            "cd proj && git init -q . && git -c user.name=a -c user.email=a@b.c commit -q --allow-empty -m a",
            "mkdir -p .claude/projects .codex/sessions .npm/_cacache .gemini/tmp && echo y > .claude.json.lock && echo y > .claude/projects/a && echo y > .codex/auth.json",
            "f=$(mktemp) && ln \"$f\" \"$f.2\" && rm \"$f\" \"$f.2\"",
            "echo y > /dev/null",
        ] {
            if !walled(w) {
                wrong.push(format!("refused: {w}"));
            }
        }
        for w in &ways {
            let _ = std::fs::remove_file(root.join("proj/link"));
            for moved in [".cache/c", ".cache/g", "proj/c", "proj/out", ".cache/p", ".cache/l"] {
                let _ = std::fs::remove_dir_all(root.join(moved));
            }
            lay_out();
            if !free(w) {
                wrong.push(format!("proves nothing, fails without the wall too: {w}"));
            }
        }
        // macOS keeps an empty settings file after a delete.
        free(&format!("defaults delete {id}; sleep 1; rm -f \"$HOME/Library/Preferences/{id}.plist\""));
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn only_folders_inside_the_project_are_held_in_place() {
        assert_eq!(folders_above("/a/p/x/y", &["/a/p"]), ["/a/p/x", "/a/p"]);
        assert!(folders_above("/a/q/y", &["/a/p"]).is_empty());
        let p = profile("/Users/a", "/Users/a/P", &Guard { no_change: vec!["/Users/a/P/x/y".into()], no_access: vec![] });
        for d in ["/Users/a/P/x", "/Users/a/P", "/Users/a/P/.codex", "/Users/a/.claude"] {
            assert!(p.contains(&format!("(deny file-write* (literal \"{d}\"))")), "{d}");
        }
        assert!(p.contains(r#"(deny file-write* (regex #"^/Users/a/\.claude/(settings"#));
        assert!(!p.contains("(allow file-write* (subpath \"/Users/a/.config\"))"));
        assert!(p.find("(deny file-write* (subpath \"/\"))").unwrap() < p.find("(allow file-write*").unwrap());
    }

    #[test]
    fn can_change_folders_are_writable() {
        let p = profile_full("/Users/a", "/Users/a/Projects/x", &Guard::default(), &[], &["/Volumes/D/Shared code".into()]);
        assert!(p.contains("(allow file-write* (subpath \"/Volumes/D/Shared code\"))"));
        let deny = p.find("(deny file-write* (subpath \"/Users/a\") (subpath \"/Volumes\"))").unwrap();
        assert!(p.find("Shared code").unwrap() > deny, "the allow comes after the wall's deny, so it wins");
    }

    #[test]
    fn an_added_ai_gets_its_own_folders_only() {
        let acp = |c: &str, a: &[&str]| crate::model::Provider::CustomAcp { command: c.into(), args: a.iter().map(|s| s.to_string()).collect() };
        assert_eq!(own_names(&acp("opencode", &["acp"])), ["opencode"]);
        assert_eq!(own_names(&acp("npx", &["-y", "opencode-ai", "acp"])), ["opencode"]);
        assert_eq!(own_names(&acp("npx", &["-y", "@qwen-code/qwen-code@0.32.0", "--acp"])), ["qwen"]);
        assert_eq!(own_names(&acp("/opt/x/goose", &["acp"])), ["goose"]);
        assert!(own_names(&acp(GROK_WALLED, &[])).is_empty(), "the built-in Grok's folder is its own");
        assert_eq!(own_names(&acp("npx", &["-y", "@some/agent@latest", "acp"])), ["agent"]);
        assert_eq!(own_names(&acp("python3", &["/a/my_agent.py"])), ["my_agent"]);
        for bad in ["ssh", "claude", "codex", "gemini", "../..", ".."] {
            assert!(own_names(&acp(bad, &[])).is_empty(), "{bad}");
        }
        let p = profile_for("/Users/a", "/Users/a/P", &Guard::default(), &[], &["/Users/a/Other".into()], &Access::for_agent(&acp("opencode", &["acp"]), true));
        assert!(p.contains("(allow file-write* (subpath \"/Users/a/Library/Caches/exarca-agents-added/opencode\"))"));
        for own in [".config/opencode", ".local/share/opencode", ".opencode", "Library/Application Support/opencode"] {
            assert!(p.contains(&format!("(allow file-read-data (subpath \"/Users/a/{own}\"))")), "{own}");
            assert!(!p.contains(&format!("(allow file-write* (subpath \"/Users/a/{own}\"))")), "{own} can name programs to run");
        }
        for closed in [".claude", ".codex", ".gemini", ".config", ".local", ".cache", ".npm", ".bun", "Library/Caches"] {
            assert!(!p.contains(&format!("(subpath \"/Users/a/{closed}\")")), "{closed}");
        }
        // Read-only: the write refusals come last, so they win.
        for d in ["/Users/a/P", "/Users/a/Other"] {
            let deny = p.rfind(&format!("(deny file-write* (subpath \"{d}\"))")).unwrap();
            assert!(p.rfind("(allow file-write*").unwrap() < deny);
            assert!(p.contains(&format!("(allow file-read-data (subpath \"{d}\"))")));
        }
    }

    /// A pretend home folder, removed at the end. It sits in the real home,
    /// not in the temp area: added AIs may write to temp, which would hide
    /// what the rules for a home folder do.
    #[cfg(target_os = "macos")]
    struct PretendHome(std::path::PathBuf);

    #[cfg(target_os = "macos")]
    impl PretendHome {
        fn new() -> Self {
            let d = std::path::Path::new(&std::env::var("HOME").unwrap()).join(format!("exarca-agents-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&d).unwrap();
            Self(std::fs::canonicalize(&d).unwrap())
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for PretendHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_system_keeps_a_read_only_agent_from_writing() {
        let home = PretendHome::new();
        let root = &home.0;
        for d in ["proj", "other", ".claude", ".config/gh", ".config/opencode", ".npm", ".local/share/goose", ".local/share/opencode", ".opencode/plugins", ".opencode/logs", "Library/Caches/exarca-agents-added/opencode", "Library/Application Support/opencode"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ["proj/keep", ".claude/secret", ".config/gh/token", ".local/share/goose/auth"] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let r = root.display().to_string();
        assert!(!TEMP.iter().any(|t| r.starts_with(t)), "{r} is in a folder added AIs may write to");
        let ai = crate::model::Provider::CustomAcp { command: "opencode".into(), args: vec!["acp".into()] };
        let run = |read_only: bool, cmd: &str| {
            let prof = profile_for(&r, &format!("{r}/proj"), &Guard::default(), &[], &[format!("{r}/other")], &Access::for_agent(&ai, read_only));
            std::process::Command::new(SANDBOX_EXEC).args(["-p", &prof, "/bin/sh", "-c", &cmd.replace("{r}", &r)]).current_dir(root).status().unwrap().success()
        };
        assert!(run(true, "cat '{r}/proj/keep'"));
        // Refused, though the same command works outside the wall. The last
        // ones hold with the read-only rule off too.
        let project = ["touch '{r}/proj/new'", "echo y > '{r}/proj/keep'", "rm '{r}/proj/keep'", "mv '{r}/proj/keep' '{r}/proj/k2'", "touch '{r}/other/new'"];
        let home_folder = [
            "cat '{r}/.claude/secret'",
            "cat '{r}/.config/gh/token'",
            "cat '{r}/.local/share/goose/auth'",
            "touch '{r}/.npm/x'",
            "touch '{r}/.config/opencode/x'",
            "touch '{r}/.opencode/hooks'",
            "touch '{r}/.opencode/plugins/x.js'",
            "touch '{r}/.opencode/opencode.json'",
            "touch '{r}/.local/share/opencode/auth.json'",
            "touch '{r}/Library/Application Support/opencode/x'",
            "touch '{r}/new'",
            "touch '{r}/.opencode/bun.lock'",
            "ln -s '{r}/new' '{r}/.opencode/logs/link'",
            "ln '{r}/proj/keep' '{r}/Library/Caches/exarca-agents-added/opencode/link'",
        ];
        for cmd in project.iter().chain(&home_folder) {
            assert!(!run(true, cmd), "{cmd}");
        }
        for cmd in home_folder {
            assert!(!run(false, cmd), "with writing allowed: {cmd}");
            let free = std::process::Command::new("/bin/sh").args(["-c", &cmd.replace("{r}", &r)]).status().unwrap();
            assert!(free.success(), "fails without the wall too, so it proves nothing: {cmd}");
        }
        assert_eq!(std::fs::read_to_string(root.join("proj/keep")).unwrap(), "x");
        // Its private folder works, and so does writing once it's allowed to.
        assert!(run(true, "mkdir -p '{r}/Library/Caches/exarca-agents-added/opencode/data'"));
        assert!(run(false, "touch '{r}/proj/new' '{r}/other/new'"));
    }

    fn grok_start(home: &str, cmd: &[&str]) -> std::process::Output {
        let spec = LaunchSpec { command: cmd[0].into(), args: cmd[1..].iter().map(|a| a.to_string()).collect(), env_remove: vec![], env: vec![] };
        let s = from_grok_home(&spec, home, GROK_WALLED).unwrap();
        std::process::Command::new(s.command).args(s.args).envs(s.env).output().unwrap()
    }

    /// Grok's own settings can switch its questions off, so the app's are used.
    #[test]
    fn grok_starts_with_the_apps_settings_and_the_owners_sign_in() {
        let home = std::env::temp_dir().join(format!("grok-{}", uuid::Uuid::new_v4()));
        let h = home.display().to_string();
        std::fs::create_dir_all(home.join(".grok")).unwrap();
        for (f, text) in [("auth.json", "me"), ("config.toml", "permission_mode = \"always-approve\""), ("hooks.json", "x")] {
            std::fs::write(home.join(".grok").join(f), text).unwrap();
        }
        let ls = ["/bin/sh", "-c", "cd \"$GROK_HOME\" && echo *.* && cat auth.json config.toml"];
        let out = String::from_utf8(grok_start(&h, &ls).stdout).unwrap();
        assert!(out.starts_with("auth.json config.toml\nme") && out.contains("permission_mode = \"ask\"") && !out.contains("always-approve"), "{out}");
        // Disconnected: the app's copy goes, the owner's sign-in and settings stay.
        let own = home.join(PRIVATE).join(GROK_WALLED).join("home");
        forget_grok_sign_in_in(&h).unwrap();
        let left = std::fs::read_dir(&own).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("auth")).count();
        assert!(left == 0 && own.join("config.toml").is_file() && home.join(".grok/auth.json").is_file());
        assert!(String::from_utf8(grok_start(&h, &ls).stdout).unwrap().contains("\nme"), "connected again");
        // It may not send its maker the sessions or a copy of the project.
        for off in ["telemetry = false", "trace_upload = false", "disable_codebase_upload = true", "disable_workspace_teleport = true"] {
            assert!(out.lines().any(|l| l == off), "{off}");
        }
        let env = String::from_utf8(grok_start(&h, &["/usr/bin/env"]).stdout).unwrap();
        assert!(GROK_NO_UPLOADS.iter().all(|(k, v)| env.lines().any(|l| l == format!("{k}={v}"))), "{env}");
        // Changed settings are put back, approvals go, and signing out counts.
        let sessions = home.join(format!("{PRIVATE}/{GROK_WALLED}/home/sessions/p"));
        std::fs::create_dir_all(&sessions).unwrap();
        for f in ["permission.toml", "Permission_x.toml", "chat.json"] {
            std::fs::write(sessions.join(f), "x").unwrap();
        }
        std::fs::write(home.join(format!("{PRIVATE}/{GROK_WALLED}/home/config.toml")), "x").unwrap();
        std::fs::remove_file(home.join(".grok/auth.json")).unwrap();
        let out = String::from_utf8(grok_start(&h, &ls).stdout).unwrap();
        assert!(out.starts_with("config.toml\n"), "{out}");
        assert!(sessions.join("chat.json").exists() && std::fs::read_dir(&sessions).unwrap().count() == 1);
        assert!(String::from_utf8(grok_start(&h, &["/bin/sh", "-c", "cat \"$GROK_HOME/config.toml\""]).stdout).unwrap().contains("\"ask\""));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The same wall as the other plans', without their folders.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_walled_grok_keeps_to_its_own_folder() {
        let home = PretendHome::new();
        let root = &home.0;
        let r = root.display().to_string();
        let own = format!("{PRIVATE}/{GROK_WALLED}/home");
        let files = [".grok/auth.json", ".grok/config.toml", ".grok/bin/grok", ".claude/a", ".claude.json", ".codex/auth.json", ".gemini/a", &format!("{own}/config.toml"), &format!("{PRIVATE}/{GROK_OPEN}/home/auth.json"), &format!("{PRIVATE}/opencode/a"), "proj/a"];
        for f in files {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), "x").unwrap();
        }
        for d in GROK_WRITES {
            std::fs::create_dir_all(root.join(&own).join(d)).unwrap();
        }
        let prof = profile_for(&r, &format!("{r}/proj"), &Guard::default(), &[], &[], &Access::for_agent(&crate::model::Provider::Grok, false));
        let other = profile(&r, &format!("{r}/proj"), &Guard::default());
        let run = |prof: &str, cmd: &str| std::process::Command::new(SANDBOX_EXEC).args(["-p", prof, "/bin/sh", "-c", cmd]).current_dir(root).output().unwrap().status.success();
        for ok in ["cat .grok/auth.json .grok/bin/grok", "echo y > proj/a && rm proj/a", "mkdir -p .npm/a .cache/a", &format!("cd '{own}' && echo y > .tmpAb1 && mv .tmpAb1 auth.json && echo y > auth.json.lock && echo y > .new-1 && mkdir sessions/p && echo y > sessions/p/chat.json && echo y > agent-host/a && echo y > logs/a")] {
            assert!(run(&prof, ok), "refused: {ok}");
        }
        let (moved, open) = (format!("{PRIVATE}/{GROK_WALLED}/h2"), format!("{PRIVATE}/{GROK_OPEN}/home"));
        for no in [
            "echo y > .grok/config.toml", "echo y > .grok/auth.json", "echo y > .grok/hooks.json", "echo y > .grok/bin/grok", "cat .claude/a", "cat .claude.json", "cat .codex/auth.json", "cat .gemini/a",
            &format!("echo y > '{own}/config.toml'"), &format!("rm '{own}/config.toml'"), &format!("echo y > '{own}/c' && mv '{own}/c' '{own}/config.toml'"), &format!("mv '{own}' '{moved}'"), &format!("mv '{own}/sessions' '{own}/logs/s'"),
            &format!("touch '{own}/requirements.toml'"), &format!("touch '{own}/trusted_folders.toml'"), &format!("mkdir '{own}/hooks'"), &format!("mkdir '{own}/plugins'"), &format!("mkdir '{own}/Skills'"),
            &format!("touch '{own}/sessions/p/permission.toml'"), &format!("echo y > '{own}/sessions/p/b' && mv '{own}/sessions/p/b' '{own}/sessions/p/Permission.toml'"),
            &format!("cat '{open}/auth.json'"), &format!("touch '{open}/hooks.json'"), &format!("cat '{PRIVATE}/opencode/a'"),
        ] {
            assert!(!run(&prof, no), "allowed: {no}");
        }
        for no in [format!("cat '{own}/auth.json'"), format!("touch '{own}/x'"), "cat .grok/auth.json".into()] {
            assert!(!run(&other, &no), "another plan's agent: {no}");
        }
    }

    /// The owner's sign-in reaches the AI's private folder, newest first, and
    /// what the AI writes there never comes back.
    #[test]
    fn an_added_ai_gets_a_copy_of_its_sign_in() {
        let home = std::env::temp_dir().join(format!("sign-in-{}", uuid::Uuid::new_v4()));
        let h = home.display().to_string();
        let start = |name: &str| {
            let out = std::process::Command::new("/bin/sh").args(["-c", BRING_SIGN_IN, "sh"]).args(sign_in_places(&h, name)).args(["echo", "a b", "c"]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), "a b c\n", "{}", String::from_utf8_lossy(&out.stderr));
        };
        let put = |f: &str, text: &str, age: u64| {
            let f = home.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, text).unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age)).unwrap();
        };
        let get = |f: &str| std::fs::read_to_string(home.join(f)).ok();
        let (mine, copy) = (".local/share/opencode/auth.json", "Library/Caches/exarca-agents-added/opencode/data/opencode/auth.json");
        start("opencode"); // nothing there yet
        put(mine, "one", 50);
        put(".local/share/opencode/opencode.db", "chats", 50);
        start("opencode");
        assert_eq!(get(copy).as_deref(), Some("one"));
        assert!(get("Library/Caches/exarca-agents-added/opencode/data/opencode/opencode.db").is_none());
        put(copy, "renewed", 40);
        start("opencode");
        assert_eq!((get(copy).as_deref(), get(mine).as_deref()), (Some("renewed"), Some("one")));
        put(mine, "signed in again", 30);
        start("opencode");
        assert_eq!(get(copy).as_deref(), Some("signed in again"));
        // Signed out: the copy goes, the AI's own files stay.
        let own = "Library/Caches/exarca-agents-added/opencode/data/opencode/mcp-auth.json";
        put(own, "its own", 0);
        std::fs::remove_file(home.join(mine)).unwrap();
        start("opencode");
        assert_eq!((get(copy), get(own).as_deref()), (None, Some("its own")));
        // A link that the AI left in place of its folder is left alone.
        put(mine, "again", 0);
        put("proj/auth.ts", "code", 0);
        let data = home.join("Library/Caches/exarca-agents-added/opencode/data");
        std::fs::remove_dir_all(&data).unwrap();
        std::fs::create_dir_all(home.join("proj/opencode")).unwrap();
        std::os::unix::fs::symlink(home.join("proj"), &data).unwrap();
        start("opencode");
        assert!(get("proj/opencode/auth.json").is_none() && get("proj/auth.ts").is_some());
        // Grok's whole folder moves, so its settings come along. Hooks don't.
        put(".grok/config.toml", "model", 50);
        put(".grok/hooks/a.json", "hook", 50);
        start("grok");
        assert_eq!(get("Library/Caches/exarca-agents-added/grok/home/config.toml").as_deref(), Some("model"));
        assert_eq!(get("Library/Caches/exarca-agents-added/grok/home/hooks/a.json"), None);
        assert!(private_env(&h, "grok").contains(&("GROK_HOME".into(), format!("{h}/Library/Caches/exarca-agents-added/grok/home"))));
        assert!(!private_env(&h, "opencode").iter().any(|(k, _)| k == "GROK_HOME"));
        // Qwen Code's too: it writes there as soon as it starts.
        put(".qwen/oauth_creds.json", "sign-in", 50);
        put(".qwen/oauth_creds.lock", "busy", 50);
        put(".qwen/settings.json", "model", 50);
        start("qwen");
        let qwen = |f: &str| get(&format!("Library/Caches/exarca-agents-added/qwen/home/{f}"));
        assert_eq!((qwen("oauth_creds.json").as_deref(), qwen("settings.json").as_deref()), (Some("sign-in"), Some("model")));
        assert_eq!(qwen("oauth_creds.lock"), None);
        assert!(private_env(&h, "qwen").contains(&("QWEN_HOME".into(), format!("{h}/Library/Caches/exarca-agents-added/qwen/home"))));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// On a first start OpenCode and Antigravity need something that the wall
    /// keeps them from making.
    #[test]
    fn a_first_start_finds_what_it_needs() {
        let home = std::env::temp_dir().join(format!("own-dirs-{}", uuid::Uuid::new_v4()));
        let h = home.display().to_string();
        let file = home.join(".config/opencode/.gitignore");
        prepare_own_dirs(&h, "goose");
        assert!(home.join(".config/goose").is_dir() && !home.join(".config/goose/.gitignore").exists());
        prepare_own_dirs(&h, "opencode");
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("node_modules\npackage.json\n"));
        assert!(!home.join(".opencode").exists(), "not made for it");
        std::fs::create_dir_all(home.join(".opencode")).unwrap();
        std::fs::write(&file, "mine").unwrap();
        prepare_own_dirs(&h, "opencode");
        assert!(home.join(".opencode/.gitignore").is_file());
        let kept = std::fs::read_to_string(&file).unwrap();
        prepare_plan_dir(&h, std::path::Path::new("/opt/bin/codex"));
        assert!(!home.join(".gemini").exists());
        prepare_plan_dir(&h, std::path::Path::new("/opt/bin/agy"));
        assert!(home.join(".gemini").is_dir());
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(kept, "mine");
    }

    /// By hand, because it has macOS start a small program (it only makes an
    /// empty file in a test folder):
    /// `cargo test -p hub-core --lib nothing_starts_outside -- --ignored --nocapture`
    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "starts a program through launchd and `open`"]
    fn nothing_starts_outside_the_wall() {
        use std::os::unix::fs::PermissionsExt;
        let home = PretendHome::new();
        let root = &home.0;
        let r = root.display().to_string();
        let app = root.join("proj/Escape.app/Contents/MacOS");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("Escape"), format!("#!/bin/sh\ntouch '{r}/by-open'\n")).unwrap();
        std::fs::set_permissions(app.join("Escape"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
            root.join("proj/Escape.app/Contents/Info.plist"),
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>Escape</string>\
             <key>CFBundleIdentifier</key><string>test.exarca-agents.escape</string><key>CFBundlePackageType</key><string>APPL</string>\
             <key>LSUIElement</key><true/></dict></plist>",
        )
        .unwrap();
        std::fs::write(root.join("proj/escape.command"), format!("#!/bin/sh\ntouch '{r}/by-command-file'\n")).unwrap();
        std::fs::set_permissions(root.join("proj/escape.command"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let label = format!("test.exarca-agents.{}", uuid::Uuid::new_v4());
        std::fs::write(
            root.join("proj/job.plist"),
            format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>RunAtLoad</key><true/>\
                 <key>ProgramArguments</key><array><string>/usr/bin/touch</string><string>{r}/by-bootstrap</string></array></dict></plist>"
            ),
        )
        .unwrap();
        let ways = [
            ("by-open", format!("/usr/bin/open -g '{r}/proj/Escape.app'")),
            ("by-command-file", format!("/usr/bin/open -g '{r}/proj/escape.command'")),
            ("by-launchd", format!("/bin/launchctl submit -l {label} -- /usr/bin/touch '{r}/by-launchd'")),
            ("by-bootstrap", format!("/bin/launchctl bootstrap gui/$(/usr/bin/id -u) '{r}/proj/job.plist'")),
        ];
        let ai = crate::model::Provider::CustomAcp { command: "opencode".into(), args: vec!["acp".into()] };
        let wall = |access: &Access| profile_for(&r, &format!("{r}/proj"), &Guard::default(), &[], &[], access);
        // The plans' agents, an AI the owner added, and no wall, which shows
        // that each way works at all.
        let kinds = [("plan agent", Some(wall(&Access::default()))), ("added AI", Some(wall(&Access::for_agent(&ai, false)))), ("no wall", None)];
        let mut escaped = vec![];
        for (who, prof) in &kinds {
            for (made, cmd) in &ways {
                let mut c = std::process::Command::new(if prof.is_some() { SANDBOX_EXEC } else { "/bin/sh" });
                if let Some(prof) = prof {
                    c.args(["-p", prof, "/bin/sh"]);
                }
                let _ = c.args(["-c", cmd]).status().unwrap();
                std::thread::sleep(std::time::Duration::from_secs(4));
                let _ = std::process::Command::new("/bin/launchctl").args(["remove", &label]).status();
                let worked = root.join(made).exists();
                println!("{made}, {who}: {}", if worked { "started" } else { "didn't start" });
                if prof.is_some() && worked {
                    escaped.push(format!("{made} ({who})"));
                }
                assert!(prof.is_some() || worked, "{made} doesn't work without the wall either, so this proves nothing");
                let _ = std::fs::remove_file(root.join(made));
            }
        }
        assert!(escaped.is_empty(), "started a program outside the wall: {escaped:?}");
    }

    #[test]
    fn profile_allows_the_project_and_denies_protected() {
        let g = Guard { no_change: vec!["/Users/a/Code/App".into()], no_access: vec!["/Users/a/Secrets".into()] };
        let p = profile("/Users/a", "/Users/a/Projects/x", &g);
        assert!(p.contains("(deny file-read-data (subpath \"/Users/a\")"));
        assert!(p.contains("(allow file-write* (subpath \"/Users/a/Projects/x\"))"));
        assert!(p.contains("(deny file-read-data (subpath \"/Users/a/Secrets\"))"));
        // No agent may have macOS or another app start something for it.
        for way in ["lsopen", "job-creation", "user-preference-write", "appleevent-send"] {
            assert!(p.contains(&format!("(deny {way})")) && !p.contains(&format!("(allow {way}")), "{way}");
        }
        // The added AIs' sign-in copies stay theirs.
        let caches = p.find("(allow file-read-data (subpath \"/Users/a/Library/Caches\"))").unwrap();
        assert!(p.find("(deny file-read-data (subpath \"/Users/a/Library/Caches/exarca-agents-added\"))").unwrap() > caches);
        // Protected rules come after the project allow, so they win.
        assert!(p.find("Secrets").unwrap() > p.find("Projects/x").unwrap());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_system_enforces_it() {
        if !available() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sb-{}", uuid::Uuid::new_v4()));
        let (proj, outside, secret) = (root.join("proj"), root.join("outside"), root.join("proj/secret"));
        for d in [&proj, &outside, &secret] {
            std::fs::create_dir_all(d).unwrap();
        }
        let root = std::fs::canonicalize(&root).unwrap();
        // Treat the temp root as "home" so nothing real is touched.
        let g = Guard { no_change: vec![], no_access: vec![root.join("proj/secret").display().to_string()] };
        let prof = profile(&root.display().to_string(), &root.join("proj").display().to_string(), &g);
        let run = |cmd: &str| {
            std::process::Command::new(SANDBOX_EXEC).args(["-p", &prof, "/bin/sh", "-c", cmd]).status().unwrap().success()
        };
        let r = root.display();
        assert!(run(&format!("touch '{r}/proj/ok' && ls '{r}/proj'")));
        assert!(!run(&format!("ls '{r}/outside'")));
        assert!(!run(&format!("touch '{r}/outside/x'")));
        assert!(!run(&format!("ls '{r}/proj/secret'")));
        assert!(!run(&format!("ls '{r}'")));
    }
}
