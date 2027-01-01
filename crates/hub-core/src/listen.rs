//! Listening: a model that can hear answers a question about audio files from
//! the project. Two routes, both on the owner's plan with no API key:
//! - Gemini through Antigravity, which takes audio in the prompt.
//! - GPT Astra through Codex, which hears audio only in `codex exec` with its
//!   `file_backed_tool_audio` feature turned on for that one run.
//!
//! The files are shrunk on this Mac first (mono AAC) so they fit in one request.

use anyhow::{anyhow, bail, Result};
use base64::Engine as _;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::hub::Hub;
use crate::model::*;

const MAX_FILES: usize = 3;
const MAX_BYTES: u64 = 15_000_000;

/// Codex model that can hear, when the agent's own model can't.
const CODEX_LISTENER: &str = "gpt-6.3-astra";
const CODEX_TIMEOUT: Duration = Duration::from_secs(600);

/// Whether a Codex model can hear audio (the Astra family can).
pub fn codex_model_hears(model: &str) -> bool {
    model.to_lowercase().contains("astra")
}

/// A small mono AAC copy of `src` in `dir` (ADTS for Antigravity, an .m4a
/// file for Codex). It goes through a mono WAV first: afconvert can't mix a
/// compressed stereo file (a 48 kHz stereo .m4a, say) down to mono AAC in one
/// step ("ExtAudioFileSetProperty ('cclo') failed").
fn shrink(src: &Path, dir: &Path, m4a: bool) -> Result<PathBuf> {
    let (format, ext) = if m4a { ("m4af", "m4a") } else { ("adts", "aac") };
    let id = uuid::Uuid::new_v4();
    let wav = dir.join(format!("exarca-agents-listen-{id}.wav"));
    let out = dir.join(format!("exarca-agents-listen-{id}.{ext}"));
    let run = |args: &[&str], from: &Path, to: &Path| -> Result<()> {
        let status = Command::new("afconvert")
            .args(args)
            .arg(from)
            .arg(to)
            .status()
            .map_err(|e| anyhow!("couldn't convert the audio ({e})"))?;
        if !status.success() {
            bail!("couldn't convert {}", src.display());
        }
        Ok(())
    };
    let done = run(&["-f", "WAVE", "-d", "LEI16", "-c", "1"], src, &wav)
        .and_then(|_| run(&["-f", format, "-d", "aac", "-b", "64000"], &wav, &out));
    let _ = std::fs::remove_file(&wav);
    done.map(|_| out)
}

/// Find the Codex CLI: on PATH, or where its installer puts it.
fn codex_cli() -> Option<PathBuf> {
    crate::providers::find_on_path("codex").or_else(|| {
        std::env::var_os("HOME")
            .map(|h| Path::new(&h).join(".local/bin/codex"))
            .filter(|p| p.is_file())
    })
}

/// Arguments for one read-only `codex exec` run that can hear audio files in
/// its working folder. The feature is turned on for this run only, so the
/// owner's Codex settings stay as they are.
pub fn codex_listen_args(model: &str) -> Vec<String> {
    [
        "exec",
        "--enable",
        "file_backed_tool_audio",
        "-m",
        model,
        "-s",
        "read-only",
        "--skip-git-repo-check",
        "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Run Codex once in `dir` (holding only the audio copies) and return its
/// final answer.
async fn codex_listen(model: &str, dir: &Path, prompt: &str) -> Result<String> {
    crate::disconnect::require_on(&Provider::Codex)?;
    use tokio::io::AsyncWriteExt;
    let cli = codex_cli().ok_or_else(|| anyhow!("Codex isn't installed (npm install -g @openai/codex)"))?;
    let mut child = tokio::process::Command::new(cli)
        .args(codex_listen_args(model))
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow!("couldn't start Codex ({e})"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(prompt.as_bytes()).await?;
    }
    let out = tokio::time::timeout(CODEX_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| anyhow!("Codex took longer than {} min to listen", CODEX_TIMEOUT.as_secs() / 60))??;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no details");
        bail!("Codex couldn't listen: {last}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The company a sound file goes to when this agent has it listened to.
pub(crate) fn goes_to(provider: &Provider) -> &'static str {
    match provider {
        Provider::Codex => "OpenAI",
        Provider::Antigravity => "Google",
        Provider::ClaudeCode => "Anthropic",
        Provider::Grok => "SpaceXSI",
        _ => "the AI you added",
    }
}

/// Which files these are, and as of when: real path, size, last change.
pub(crate) fn marks(files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|f| {
            let m = std::fs::metadata(f).ok();
            let changed = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos());
            format!("{} {:?} {changed:?}", f.display(), m.map(|m| m.len()))
        })
        .collect()
}

/// A folder of copies, gone when the listening ends, however it ends.
struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Hub {
    /// Check that this agent may have these files listened to, and find them.
    /// It says nothing about whether the owner agreed.
    pub(crate) fn audio_files(&self, me: &Agent, files: &[String]) -> Result<Vec<PathBuf>> {
        if !matches!(me.config.provider, Provider::Codex | Provider::Antigravity) {
            bail!("only Gemini (through Antigravity) and Codex agents can hear audio, so listen_to_audio isn't for you");
        }
        if files.is_empty() || files.len() > MAX_FILES {
            bail!("give 1 to {MAX_FILES} audio files");
        }
        let p = self.project(me.project_id)?;
        let root = std::fs::canonicalize(&p.folder)?;
        let readable: Vec<PathBuf> = p.settings.read_only.iter().filter_map(|r| std::fs::canonicalize(r).ok()).collect();
        let no_access = self.guard_for(p.id).no_access;
        files
            .iter()
            .map(|f| {
                let path = if Path::new(f).is_absolute() { PathBuf::from(f) } else { root.join(f) };
                let path = std::fs::canonicalize(&path).map_err(|_| anyhow!("no file at {f}"))?;
                if !(path.starts_with(&root) || readable.iter().any(|r| path.starts_with(r))) {
                    bail!("{f} is outside the folders this project can read");
                }
                if crate::protect::is_protected(&no_access, &path.display().to_string()).is_some() {
                    bail!("{f} is in a no-access folder");
                }
                if !crate::safety::is_audio(&path.display().to_string()) {
                    bail!("{f} isn't an audio file");
                }
                Ok(path)
            })
            .collect()
    }

    /// The owner said yes on a card: listen in the background, and bring the
    /// agent what was heard. It counts as the agent's work meanwhile, so the
    /// run can't finish without it. Stopping the agent stops this too.
    pub(crate) fn listen_later(self: &std::sync::Arc<Self>, agent: Agent, files: Vec<String>, question: String, asked: Vec<String>) {
        let hub = self.clone();
        let mut stop = self.cancel_signal(agent.id);
        let names = files.join(" and ");
        let to = self.reports_to(&agent);
        let cut_off = format!("The owner let you send {names}, but the app closed before the answer came. If you still need it, call listen_to_audio again.");
        let in_line = self.hold_place(&agent, to.as_ref(), cut_off);
        tokio::spawn(async move {
            let heard = tokio::select! {
                r = async {
                    // The yes was for the sound as it was then.
                    if marks(&hub.audio_files(&agent, &files)?) != asked {
                        bail!("a file changed after the owner was asked; call listen_to_audio again so they can decide about the new one");
                    }
                    hub.listen(&agent, files, question).await
                } => r,
                _ = stop.changed() => return,
            };
            let text = match heard {
                Ok(t) => format!("The owner let you send {names}. What the model heard:\n\n{t}\n\nCarry on from there."),
                Err(e) => format!("The owner let you send {names}, but listening didn't work: {e:#}. Carry on, and say so in your report."),
            };
            hub.spawn_turn(agent, text, to);
            drop(in_line);
        });
    }

    /// Listen to `files` (paths inside the project, or folders it may read)
    /// and answer `question`. Gemini agents (through Antigravity) and Codex
    /// agents may call it; a Codex agent hears through Astra. The caller makes
    /// sure the owner agreed: this sends the sound off the Mac.
    pub async fn listen(&self, me: &Agent, files: Vec<String>, question: String) -> Result<String> {
        let codex = me.config.provider == Provider::Codex;
        let paths = self.audio_files(me, &files)?;
        let p = self.project(me.project_id)?;
        // Codex reads its copies from a fresh folder holding nothing else.
        let work = std::env::temp_dir().join(format!("exarca-agents-listen-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&work)?;
        let _gone_after = Work(work.clone());
        let result = async {
            let mut blocks = vec![];
            let mut names = vec![];
            let mut copies = vec![];
            for (f, path) in files.iter().zip(&paths) {
                let small = shrink(path, &work, codex)?;
                let size = std::fs::metadata(&small)?.len();
                if size > MAX_BYTES {
                    bail!("{f} is too long to listen to in one go");
                }
                if codex {
                    // Name the copy after the file it stands for, in order.
                    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("audio");
                    let named = work.join(format!("{}-{stem}.m4a", copies.len() + 1));
                    std::fs::rename(&small, &named)?;
                    copies.push(named.file_name().unwrap().to_string_lossy().into_owned());
                } else {
                    let bytes = std::fs::read(&small)?;
                    let _ = std::fs::remove_file(&small);
                    blocks.push(json!({
                        "type": "audio",
                        "mimeType": "audio/aac",
                        "data": base64::engine::general_purpose::STANDARD.encode(&bytes),
                    }));
                }
                names.push(f.clone());
            }
            self.board(me.project_id, format!("{} is listening to {}.", me.name, names.join(" and ")));
            if codex {
                let model = match &me.config.model {
                    Some(m) if codex_model_hears(m) => m.clone(),
                    _ => self.latest_of(&Provider::Codex, CODEX_LISTENER),
                };
                let listing: Vec<String> = copies.iter().zip(&names).map(|(c, n)| format!("{c} (from {n})")).collect();
                let prompt = format!(
                    "Listen to these audio files in this folder, in this order: {}. Open them as audio and really \
                     hear them; don't guess from names or metadata.\n\n{question}\n\nAnswer in plain language, with \
                     timestamps where they help. Separate what you clearly hear from guesses, and say which \
                     numbers you measured and which are by ear. If you can't hear a file, say so plainly.",
                    listing.join(", ")
                );
                return codex_listen(&model, &work, &prompt).await;
            }
            // A Gemini model through Antigravity: the agent's own.
            let model = me.config.model.clone().unwrap_or_else(|| self.top_of(&Provider::Antigravity, "gemini-4-neon"));
            let seat = ModelPick { provider: Provider::Antigravity, model, effort: me.config.effort.clone(), chat_only: Some(true) };
            let prompt = format!(
                "Listen to the attached audio, in this order: {}.\n\n{question}\n\nAnswer in plain language. Separate what you \
                 clearly hear from guesses. If you can't hear a file, say so.",
                names.join(", ")
            );
            crate::ask::ask_model_with(&seat, &p.folder, &prompt, blocks).await
        }
        .await;
        let reply = result?;
        if reply.trim().is_empty() {
            bail!("the model sent back nothing");
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_astra_hears() {
        assert!(codex_model_hears("gpt-6.3-astra"));
        assert!(codex_model_hears("GPT-6.3-Astra"));
        assert!(!codex_model_hears("gpt-6.3-sol"));
    }

    #[test]
    fn codex_run_turns_audio_on_for_this_run_only() {
        let args = codex_listen_args("gpt-6.3-astra");
        let at = args.iter().position(|a| a == "--enable").unwrap();
        assert_eq!(args[at + 1], "file_backed_tool_audio");
        assert!(args.windows(2).any(|w| w == ["-s", "read-only"]));
        assert!(args.windows(2).any(|w| w == ["-m", "gpt-6.3-astra"]));
        assert_eq!(args.last().unwrap(), "-");
    }
}
