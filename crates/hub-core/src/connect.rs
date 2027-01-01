//! "Connect your AIs": sets up one of the official tools (Claude Code, Codex,
//! Antigravity, Grok Build) from a single button, for people who never open Terminal.
//!
//! Each step is the company's own: its install script, then its own sign-in,
//! which opens the browser. The app never sees a password. Claude Code and
//! Codex talk to the app through a small connector that runs on Node.js. When
//! the Mac has none, the app gets the official build from nodejs.org, checks
//! it against the checksum below and keeps it in its own data folder, where
//! nothing else on the Mac uses or notices it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::model::Provider;
use crate::providers::{self, find_on_path, LaunchSpec};

/// The Node.js build the app fetches (a long-term support release). When
/// changing it, copy the checksums from nodejs.org/dist/<version>/SHASUMS256.txt.
const NODE_VERSION: &str = "v26.15.1";
const NODE_BUILDS: [(&str, &str, &str, &str); 4] = [
    ("macos", "aarch64", "darwin-arm64", "61736b6519adcc3142aba5a7cffe0763cd750f96b58a27ea4c95f109d9fe6515"),
    ("macos", "x86_64", "darwin-x64", "e03baed9ebdf74d98987bff133984d3546458ace517fe6669c6e995ff0c61a32"),
    ("linux", "aarch64", "linux-arm64", "445cbe20f8dd106dabd470c81bcb0f7758684dac81dc2b68dffcb8af6de927b5"),
    ("linux", "x86_64", "linux-x64", "1866b4e5a0116e006cdffd40c32980429760613406df18fa5e8900efd0a662cd"),
];
/// The oldest Node.js Claude's connector runs on.
const CLAUDE_NEEDS_NODE: u32 = 22;

pub(crate) const INSTALL_TIME: Duration = Duration::from_secs(30 * 60);
/// For a connector an agent or a model list is waiting for.
const FETCH_TIME: Duration = Duration::from_secs(5 * 60);
const SIGN_IN_TIME: Duration = Duration::from_secs(15 * 60);
const SIGN_OUT_TIME: Duration = Duration::from_secs(60);
const MAX_SCRIPT: usize = 4 << 20;

/// Where the app keeps its own Node.js; set once at start.
static NODE_ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);
/// The Mac's own Node.js is too old for Claude's connector (from the last look).
static OLD_NODE: AtomicBool = AtomicBool::new(false);

/// Call once at start, before anything else runs: adds the folder the
/// official installers use, and the app's own Node.js, to the end of PATH.
/// Both may still be empty: whatever is installed later is then found
/// without a restart. Tools the person installed themselves come first.
pub fn set_up_path(node_root: &Path) {
    *NODE_ROOT.write().unwrap() = Some(node_root.to_path_buf());
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let local = std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/bin"));
    for d in local.into_iter().chain([node_root.join("current/bin")]) {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        std::env::set_var("PATH", path);
    }
}

/// The folder the app keeps its Node.js in, for the wall: agents may run it,
/// never change it.
pub fn node_root() -> Option<PathBuf> {
    NODE_ROOT.read().unwrap().clone()
}

fn own_node_bin() -> Option<PathBuf> {
    node_root().map(|r| r.join("current/bin")).filter(|b| b.join("npx").is_file())
}

/// PATH for Claude's connector when the Mac's Node.js is too old for it: the
/// app's own first. `None` when PATH is fine as it is.
pub(crate) fn claude_path() -> Option<String> {
    if !OLD_NODE.load(Ordering::Relaxed) {
        return None;
    }
    let mut dirs = vec![own_node_bin()?];
    dirs.extend(std::env::split_paths(&std::env::var_os("PATH")?));
    std::env::join_paths(dirs).ok()?.into_string().ok()
}

fn major(version: &str) -> Option<u32> {
    version.trim().trim_start_matches('v').split('.').next()?.parse().ok()
}

/// Whether the connector for `kind` has a Node.js it can run on.
pub(crate) async fn node_ready(kind: &str) -> bool {
    if matches!(kind, "antigravity" | "grok") {
        return true;
    }
    if find_on_path("npx").is_none() {
        return false;
    }
    if kind != "claudeCode" {
        return true;
    }
    let old = providers::version_of("node").await.and_then(|v| major(&v)).is_some_and(|m| m < CLAUDE_NEEDS_NODE);
    OLD_NODE.store(old, Ordering::Relaxed);
    !old || own_node_bin().is_some()
}

/// How far setting one AI up has come.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    /// Running the company's installer.
    Tool,
    /// Getting Node.js.
    Node,
    /// Getting the connector.
    Connector,
    /// Waiting for the person in the browser.
    SignIn,
    Done,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: Stage,
    pub running: bool,
    pub error: Option<String>,
}

struct Job {
    /// Shared with its own task only: a stopped job can't write into the next.
    progress: Arc<Mutex<Progress>>,
    task: tokio::task::AbortHandle,
}

/// One official tool: how it's installed and signed in to.
#[derive(Debug, Clone)]
struct Tool {
    kind: &'static str,
    name: &'static str,
    cli: &'static str,
    /// The company's install script, and the shell its docs run it with.
    script: String,
    shell: &'static str,
    login: &'static [&'static str],
    logout: &'static [&'static str],
}

fn tool(kind: &str) -> Option<Tool> {
    let (kind, name, script, shell, login): (_, _, _, _, &'static [&'static str]) = match kind {
        "claudeCode" => ("claudeCode", "Claude Code", "https://claude.ai/install.sh", "bash", &["auth", "login"]),
        "codex" => ("codex", "Codex", "https://chatgpt.com/codex/install.sh", "sh", &["login"]),
        "antigravity" => ("antigravity", "Antigravity", "https://antigravity.google/cli/install.sh", "bash", &["login"]),
        "grok" => ("grok", "Grok Build", "https://x.ai/cli/install.sh", "bash", &["login"]),
        _ => return None,
    };
    let logout: &'static [&'static str] = if kind == "claudeCode" { &["auth", "logout"] } else { &["logout"] };
    Some(Tool { kind, name, cli: providers::plan_cli(kind)?, script: script.into(), shell, login, logout })
}

/// The same steps as a Terminal command, for when the button doesn't work.
/// Only these fixed commands, never text from the UI.
pub fn terminal_command(kind: &str, action: &str) -> Option<String> {
    let t = tool(kind)?;
    match action {
        "install" => Some(format!("curl -fsSL {} | {}", t.script, t.shell)),
        "login" => {
            // The full path: a new Terminal window may not know the folder yet.
            let cli = find_on_path(t.cli).map(|p| p.display().to_string()).unwrap_or_else(|| t.cli.into());
            Some(format!("'{}' {}", cli.replace('\'', "'\\''"), t.login.join(" ")))
        }
        _ => None,
    }
}

/// Sign the company's tool out, for everything on this computer that uses it.
pub(crate) async fn sign_out(kind: &str) -> Result<()> {
    sign_out_tool(&tool(kind).ok_or_else(|| anyhow!("unknown AI"))?).await
}

async fn sign_out_tool(t: &Tool) -> Result<()> {
    let Some(cli) = find_on_path(t.cli) else { return Ok(()) };
    let mut c = Command::new(cli);
    c.args(t.logout);
    let ended = run(c, Some(vec![]), SIGN_OUT_TIME).await;
    // What it says afterwards counts: signing out twice is an error for some.
    match providers::signed_in(t.kind).await {
        Some(false) => Ok(()),
        Some(true) => Err(ended.err().unwrap_or_else(|| anyhow!("it still says it's signed in"))),
        None => ended,
    }
    .with_context(|| format!("{} is disconnected from this app, but signing out didn't work", t.name))
}

/// Stops a program and everything it started when dropped, so Cancel leaves
/// nothing behind.
struct Group(Option<i32>);

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.0.filter(|p| *p > 1) {
            unsafe { libc::killpg(group, libc::SIGTERM) };
        }
    }
}

/// Runs `cmd` to the end. The error has the last line it printed.
/// `input` goes to its stdin, which stays open when there is none: the
/// sign-in tools take a closed one as "never mind".
async fn run(mut cmd: Command, input: Option<Vec<u8>>, limit: Duration) -> Result<()> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // Sign in with the plan, never with a paid key that happens to be set.
    cmd.env_remove("ANTHROPIC_API_KEY").env_remove("OPENAI_API_KEY").env_remove("XAI_API_KEY");
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    let mut group = Group(child.id().and_then(|p| i32::try_from(p).ok()));
    let mut stdin = child.stdin.take();
    let mut out = child.stdout.take().context("no output")?;
    let mut err = child.stderr.take().context("no output")?;
    let said = Arc::new(Mutex::new(Vec::<u8>::new()));
    let keep = |said: &Mutex<Vec<u8>>, new: &[u8]| {
        let mut s = said.lock().unwrap();
        s.extend_from_slice(new);
        let extra = s.len().saturating_sub(8192);
        s.drain(..extra);
    };
    let work = async {
        let write = async {
            if let Some(text) = input {
                if let Some(mut s) = stdin.take() {
                    let _ = s.write_all(&text).await;
                }
            }
        };
        let read_out = async {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = out.read(&mut buf).await {
                keep(&said, &buf[..n]);
            }
        };
        let read_err = async {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = err.read(&mut buf).await {
                keep(&said, &buf[..n]);
            }
        };
        // Done when the program itself ends: something it left running in the
        // background may hold its output open.
        let io = async { tokio::join!(write, read_out, read_err) };
        tokio::pin!(io);
        tokio::select! {
            s = child.wait() => {
                let _ = tokio::time::timeout(Duration::from_millis(300), &mut io).await;
                s
            }
            _ = &mut io => child.wait().await,
        }
    };
    let status = tokio::time::timeout(limit, work).await.map_err(|_| anyhow!("it took too long"))??;
    group.0 = None;
    if status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&said.lock().unwrap()).into_owned();
    let last = text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("it stopped without saying why");
    bail!("{}", last.chars().filter(|c| !c.is_control()).take(300).collect::<String>())
}

/// A failed download in plain words.
fn download_error(e: reqwest::Error) -> anyhow::Error {
    if e.is_connect() || e.is_timeout() {
        anyhow!("couldn't reach {}. Check your internet connection", e.url().and_then(|u| u.host_str()).unwrap_or("the download page"))
    } else {
        anyhow!(e.without_url())
    }
}

pub struct Connect {
    http: reqwest::Client,
    node_root: PathBuf,
    jobs: Mutex<HashMap<&'static str, Job>>,
    /// One Node.js download at a time: Claude and Codex may both want it.
    node: tokio::sync::Mutex<()>,
}

impl Connect {
    /// `node_root` is the folder given to [`set_up_path`].
    pub fn new(node_root: &Path) -> Result<Arc<Self>> {
        let http = reqwest::Client::builder()
            .https_only(!cfg!(test))
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()?;
        Ok(Arc::new(Self { http, node_root: node_root.to_path_buf(), jobs: Default::default(), node: Default::default() }))
    }

    pub fn status(&self) -> HashMap<&'static str, Progress> {
        self.jobs.lock().unwrap().iter().map(|(k, j)| (*k, j.progress.lock().unwrap().clone())).collect()
    }

    /// Set `kind` up, from whatever is still missing. Returns at once;
    /// [`Connect::status`] tells how it goes. `signed_out`: the app signed it out
    /// before, so it's signed in again unless it says it already is.
    pub fn start(self: &Arc<Self>, kind: &str, signed_out: bool) -> Result<()> {
        self.start_tool(tool(kind).ok_or_else(|| anyhow!("unknown AI"))?, signed_out);
        Ok(())
    }

    fn start_tool(self: &Arc<Self>, t: Tool, signed_out: bool) {
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.get(t.kind).is_some_and(|j| j.progress.lock().unwrap().running) {
            return;
        }
        let progress = Arc::new(Mutex::new(Progress { stage: Stage::Tool, running: true, error: None }));
        let me = self.clone();
        let kind = t.kind;
        let mine = progress.clone();
        let task = tokio::spawn(async move {
            let result = me.set_up(&t, signed_out, |s| mine.lock().unwrap().stage = s).await;
            let mut p = mine.lock().unwrap();
            p.running = false;
            match result {
                Ok(()) => p.stage = Stage::Done,
                Err(e) => p.error = Some(format!("{e:#}")),
            }
        });
        jobs.insert(kind, Job { progress, task: task.abort_handle() });
    }

    pub fn cancel(&self, kind: &str) {
        if let Some(j) = self.jobs.lock().unwrap().remove(kind) {
            j.task.abort();
        }
    }

    async fn set_up(&self, t: &Tool, signed_out: bool, stage: impl Fn(Stage)) -> Result<()> {
        let new = find_on_path(t.cli).is_none();
        if new {
            self.install(t).await.with_context(|| format!("{} couldn't be installed", t.name))?;
        }
        if let Some(package) = crate::connectors::package(t.kind) {
            if !node_ready(t.kind).await {
                stage(Stage::Node);
                self.get_node().await.context("Node.js couldn't be installed")?;
            }
            stage(Stage::Connector);
            fetch_connector(t.kind, &package, INSTALL_TIME).await.with_context(|| format!("The connector for {} couldn't be downloaded", t.name))?;
        }
        // A tool that was already here and can't tell is taken as signed in,
        // as everywhere else: never sign someone in over what they have.
        let signed_in = providers::signed_in(t.kind).await;
        if signed_in == Some(false) || ((new || signed_out) && signed_in.is_none()) {
            stage(Stage::SignIn);
            let cli = find_on_path(t.cli).ok_or_else(|| anyhow!("{} went missing", t.name))?;
            let mut c = Command::new(cli);
            c.args(t.login);
            run(c, None, SIGN_IN_TIME).await.with_context(|| format!("Signing in to {} didn't finish", t.name))?;
            if providers::signed_in(t.kind).await == Some(false) {
                bail!("{} says you're not signed in yet. Try again.", t.name);
            }
        }
        Ok(())
    }

    async fn install(&self, t: &Tool) -> Result<()> {
        // The whole script first: a cut-off download must not run halfway.
        let mut r = self.http.get(&t.script).send().await.and_then(|r| r.error_for_status()).map_err(download_error)?;
        let mut script = vec![];
        while let Some(part) = r.chunk().await.map_err(download_error)? {
            script.extend_from_slice(&part);
            if script.len() > MAX_SCRIPT {
                bail!("the installer isn't what it should be");
            }
        }
        // Some networks answer everything with their own web page.
        if !script.starts_with(b"#!") {
            bail!("the download page answered with something else. Check your internet connection");
        }
        let mut c = Command::new(t.shell);
        c.arg("-s").env("CODEX_NON_INTERACTIVE", "1");
        run(c, Some(script), INSTALL_TIME).await?;
        if find_on_path(t.cli).is_none() {
            bail!("its installer finished, but the app can't find it. Restart Exarca Agents and look again");
        }
        Ok(())
    }

    /// Get the app's own Node.js, unless this version is already there.
    async fn get_node(&self) -> Result<()> {
        let _one = self.node.lock().await;
        let (_, _, build, sha256) = NODE_BUILDS
            .iter()
            .find(|(os, arch, ..)| *os == std::env::consts::OS && *arch == std::env::consts::ARCH)
            .ok_or_else(|| anyhow!("there's no build for this computer. Install it from nodejs.org"))?;
        let name = format!("node-{NODE_VERSION}-{build}");
        self.fetch_node(&format!("https://nodejs.org/dist/{NODE_VERSION}/{name}.tar.gz"), &name, sha256).await
    }

    async fn fetch_node(&self, url: &str, name: &str, sha256: &str) -> Result<()> {
        let home = self.node_root.join(name);
        if !home.join("bin/npx").is_file() {
            std::fs::create_dir_all(&self.node_root)?;
            let work = self.node_root.join(format!("new-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&work)?;
            let _clean = RemoveDir(work.clone());
            let file = work.join("node.tar.gz");
            let mut r = self.http.get(url).send().await.and_then(|r| r.error_for_status()).map_err(download_error)?;
            let mut to = tokio::fs::File::create(&file).await?;
            let mut sum = ring::digest::Context::new(&ring::digest::SHA256);
            while let Some(part) = r.chunk().await.map_err(download_error)? {
                sum.update(&part);
                to.write_all(&part).await?;
            }
            to.flush().await?;
            drop(to);
            let got: String = sum.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
            if got != sha256 {
                bail!("the download was damaged or changed on the way, so it wasn't used. Try again");
            }
            let mut tar = Command::new("tar");
            tar.arg("-xzf").arg(&file).arg("-C").arg(&work);
            run(tar, Some(vec![]), Duration::from_secs(300)).await.context("unpacking it failed")?;
            let mut check = Command::new(work.join(name).join("bin/node"));
            check.arg("--version");
            run(check, Some(vec![]), Duration::from_secs(60)).await.context("it doesn't run on this Mac. It needs macOS 13.5 or newer")?;
            let _ = std::fs::remove_dir_all(&home);
            std::fs::rename(work.join(name), &home)?;
        }
        // Swapped in one go, so PATH never points at half a Node.js.
        #[cfg(unix)]
        {
            let link = self.node_root.join(format!("link-{}", uuid::Uuid::new_v4()));
            std::os::unix::fs::symlink(name, &link)?;
            std::fs::rename(&link, self.node_root.join("current"))?;
        }
        Ok(())
    }

    /// At start: when the app has its own Node.js from an older version of
    /// the app, get the newer one in the background, and remove what's no
    /// longer in use. Does nothing for people who have their own.
    pub async fn keep_node_current(&self) {
        let now = std::fs::read_link(self.node_root.join("current")).unwrap_or_default();
        for e in std::fs::read_dir(&self.node_root).into_iter().flatten().flatten() {
            let n = e.file_name();
            let ours = ["node-v", "new-"].iter().any(|p| n.to_string_lossy().starts_with(p));
            if ours && n != now.as_os_str() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        if now.as_os_str().is_empty() {
            return;
        }
        if !now.to_string_lossy().starts_with(&format!("node-{NODE_VERSION}-")) {
            if let Err(e) = self.get_node().await {
                tracing::info!("newer Node.js: {e:#}");
            }
        }
    }
}

struct RemoveDir(PathBuf);

impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The company's own tool for `kind` is on this computer.
pub(crate) fn installed(kind: &str) -> bool {
    providers::plan_cli(kind).is_some_and(|c| find_on_path(c).is_some())
}

/// Have this provider's connector on the computer before starting it. After an
/// app update it's a download, which can take longer than a start may.
pub(crate) async fn connector_ready(provider: &Provider) -> Result<()> {
    match crate::models::kind_key(provider).and_then(|k| Some((k, crate::connectors::package(k)?))) {
        Some((kind, package)) if installed(kind) => fetch_connector(kind, &package, FETCH_TIME).await,
        _ => Ok(()),
    }
}

/// Fetch a connector, once per version while the app is open. `package` names
/// its version. One at a time per kind: older npm fails when two starts
/// download the same package.
pub(crate) async fn fetch_connector(kind: &str, package: &str, limit: Duration) -> Result<()> {
    static CLAUDE: tokio::sync::Mutex<Option<HashSet<String>>> = tokio::sync::Mutex::const_new(None);
    static CODEX: tokio::sync::Mutex<Option<HashSet<String>>> = tokio::sync::Mutex::const_new(None);
    let mut here = if kind == "claudeCode" { &CLAUDE } else { &CODEX }.lock().await;
    let here = here.get_or_insert_with(HashSet::new);
    if here.contains(package) {
        return Ok(());
    }
    // Behind the wall, like the agents: they share npm's cache, so what is in
    // it must not get to run outside.
    let mut spec = LaunchSpec {
        command: "npx".into(),
        args: vec!["-y".into(), package.into(), "--version".into()],
        env_remove: vec![],
        env: (kind == "claudeCode").then(claude_path).flatten().map(|p| ("PATH".to_owned(), p)).into_iter().collect(),
    };
    let cwd = std::env::temp_dir();
    if crate::sandbox::available() {
        spec = crate::sandbox::wrap(&spec, &cwd.display().to_string(), &Default::default(), &[]);
    }
    let mut c = Command::new(&spec.command);
    c.args(&spec.args).envs(spec.env).current_dir(&cwd);
    run(c, Some(vec![]), limit).await?;
    here.insert(package.to_owned());
    Ok(())
}

/// The plan provider for a `kind`.
pub(crate) fn provider(kind: &str) -> Option<Provider> {
    match kind {
        "claudeCode" => Some(Provider::ClaudeCode),
        "codex" => Some(Provider::Codex),
        "antigravity" => Some(Provider::Antigravity),
        "grok" => Some(Provider::Grok),
        _ => None,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("connect-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Serves `body` at a local address.
    async fn serve(body: Vec<u8>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", l.local_addr().unwrap());
        let app = axum::Router::new().route("/file", axum::routing::get(move || async move { body }));
        tokio::spawn(async move { axum::serve(l, app).await });
        url
    }

    async fn finished(c: &Connect, kind: &str) -> Progress {
        for _ in 0..200 {
            if let Some(p) = c.status().get(kind).filter(|p| !p.running) {
                return p.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never finished");
    }

    fn made_up(cli: &'static str, script: String, login: &'static [&'static str]) -> Tool {
        // Not one of the real kinds, so no connector is fetched and nobody's
        // sign-in is looked at.
        Tool { kind: cli, name: "Test AI", cli, script, shell: "bash", login, logout: &["logout"] }
    }

    #[test]
    fn terminal_commands_are_the_official_ones() {
        assert_eq!(terminal_command("claudeCode", "install").unwrap(), "curl -fsSL https://claude.ai/install.sh | bash");
        assert_eq!(terminal_command("codex", "install").unwrap(), "curl -fsSL https://chatgpt.com/codex/install.sh | sh");
        assert!(terminal_command("codex", "login").unwrap().ends_with("codex' login"));
        assert!(terminal_command("codex", "rm").is_none() && terminal_command("other", "install").is_none());
    }

    #[test]
    fn node_versions() {
        assert_eq!((major("v26.15.1"), major("18.0.0\n"), major("node")), (Some(26), Some(18), None));
    }

    #[tokio::test]
    async fn installs_and_signs_in() {
        let bin = dir("bin");
        std::env::set_var("PATH", format!("{}:{}", std::env::var("PATH").unwrap(), bin.display()));
        let script = format!("#!/bin/bash\nprintf '#!/bin/sh\\necho \"$1\" > {0}/did\\n' > {0}/connect-test-ai\nchmod +x {0}/connect-test-ai\n", bin.display());
        let c = Connect::new(&dir("node")).unwrap();
        c.start_tool(made_up("connect-test-ai", serve(script.into_bytes()).await, &["login"]), false);
        let p = finished(&c, "connect-test-ai").await;
        assert_eq!((p.stage, p.error), (Stage::Done, None));
        assert_eq!(std::fs::read_to_string(bin.join("did")).unwrap(), "login\n");
        let t = made_up("connect-test-ai", String::new(), &["login"]);
        sign_out_tool(&t).await.unwrap();
        assert_eq!(std::fs::read_to_string(bin.join("did")).unwrap(), "logout\n");
        std::fs::write(bin.join("connect-test-ai"), "#!/bin/sh\necho 'no network'\nexit 1\n").unwrap();
        let e = format!("{:#}", sign_out_tool(&t).await.unwrap_err());
        assert!(e.contains("signing out didn't work") && e.contains("no network"), "{e}");
    }

    #[tokio::test]
    async fn a_web_page_is_not_run_as_an_installer() {
        let c = Connect::new(&dir("node")).unwrap();
        c.start_tool(made_up("connect-test-none", serve(b"<html>Sign in to the Wi-Fi</html>".to_vec()).await, &["login"]), false);
        let p = finished(&c, "connect-test-none").await;
        assert!(p.error.unwrap().contains("Check your internet connection"));
    }

    #[tokio::test]
    async fn cancel_stops_everything_it_started() {
        let d = dir("cancel");
        let script = format!("#!/bin/bash\n(sleep 2; touch {0}/late) &\ntouch {0}/started\nwait\n", d.display());
        let c = Connect::new(&dir("node")).unwrap();
        c.start_tool(made_up("connect-test-slow", serve(script.into_bytes()).await, &["login"]), false);
        for _ in 0..100 {
            if d.join("started").exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(d.join("started").exists());
        c.cancel("connect-test-slow");
        assert!(c.status().is_empty());
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert!(!d.join("late").exists(), "the installer's own helper kept running");
    }

    #[tokio::test]
    async fn node_is_used_only_when_its_checksum_fits() {
        let made = dir("made");
        std::fs::create_dir_all(made.join("node-x/bin")).unwrap();
        for n in ["node", "npx"] {
            let f = made.join("node-x/bin").join(n);
            std::fs::write(&f, "#!/bin/sh\necho v26\n").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(std::process::Command::new("tar").args(["-czf", "n.tar.gz", "node-x"]).current_dir(&made).status().unwrap().success());
        let file = std::fs::read(made.join("n.tar.gz")).unwrap();
        let sum: String = ring::digest::digest(&ring::digest::SHA256, &file).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let url = serve(file).await;
        let root = dir("node");
        let c = Connect::new(&root).unwrap();
        let e = c.fetch_node(&url, "node-x", &sum.replace(&sum[..1], "z")).await.unwrap_err();
        assert!(e.to_string().contains("wasn't used"));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing of it stays");
        c.fetch_node(&url, "node-x", &sum).await.unwrap();
        assert!(root.join("current/bin/npx").is_file());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2, "only the build and the link to it");
    }

    /// The real download from nodejs.org, about 60 MB:
    /// cargo test -p hub-core real_node -- --ignored
    #[tokio::test]
    #[ignore]
    async fn real_node_downloads_and_runs() {
        let root = dir("real-node");
        Connect::new(&root).unwrap().get_node().await.unwrap();
        let v = std::process::Command::new(root.join("current/bin/npx")).arg("--version").env("PATH", format!("{}:/usr/bin:/bin", root.join("current/bin").display())).output().unwrap();
        assert!(v.status.success());
        let _ = std::fs::remove_dir_all(root);
    }
}
