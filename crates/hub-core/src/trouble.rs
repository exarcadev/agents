//! Ask Help, on the "Something not working?" page: for when the lead itself
//! can't answer. It runs apart from the lead, on the first connected AI that
//! works, and only talks: no hub tools, an empty folder of its own, every
//! request to do something refused (see `ask::ask_talking`), and nothing
//! about the project's work. It gets the app's guide, which AIs are
//! connected, and recent error messages with keys and personal details out.

use anyhow::{bail, Result};
use chrono::{Duration as Days, Utc};
use serde::{Deserialize, Serialize};
use regex::Regex;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::hub::Hub;
use crate::model::*;
use crate::providers;

/// How long one AI gets before the next is tried.
const TRY_FOR: Duration = Duration::from_secs(90);
/// How long they get together, so an answer or "none could" always comes.
const ALL_FOR: Duration = Duration::from_secs(240);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelpTurn {
    /// "you" or "help".
    pub who: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HelpAnswer {
    /// The answer; none when no connected AI could give one.
    pub text: Option<String>,
    /// Which AI answered.
    pub by: Option<String>,
    /// The ones that didn't work, and why.
    pub failed: Vec<String>,
}

const TALK: &str = "\
You are Help inside Exarca Agents, a desktop app. Something isn't working for the owner. Find out what, and say how to fix it: plain \
language, short, one step at a time, naming the button to press. You only talk: you have no tools, can't see their work or files, and \
can't start, stop or change anything. Use only what is below; if it isn't there, say you don't know. Call it \"the app\", except where \
macOS lists it by its full name. Questions about their work are for the lead, in its Chat. Never ask for a password or key.";

/// Starts of the messages the app writes when something went wrong.
const TROUBLE: [&str; 4] = ["Error: ", crate::sandbox::NOT_WALLED, "Couldn't ", "Run paused: "];

impl Hub {
    /// The last week's error messages, newest first: the project's, or every
    /// project's when none is open. Keys and personal details are taken out.
    pub fn recent_errors(&self, project_id: Option<Id>) -> String {
        let ids: Vec<Id> = match project_id {
            Some(id) => vec![id],
            None => self.list_projects().unwrap_or_default().into_iter().map(|p| p.id).collect(),
        };
        let since = Utc::now() - Days::days(7);
        let mut found: Vec<ChatMessage> = ids
            .into_iter()
            .flat_map(|id| self.store().messages_starting(id, &TROUBLE, since).unwrap_or_default())
            .filter(|m| matches!(m.kind, MessageKind::System | MessageKind::Board))
            .collect();
        found.sort_by_key(|m| std::cmp::Reverse(m.created_at));
        let lines: Vec<String> = found
            .iter()
            .take(10)
            .map(|m| {
                let who = match m.agent_id.and_then(|id| self.agent(id).ok()) {
                    Some(a) => {
                        let who = if crate::roles::is_lead(&a) { "the lead" } else { "an agent" };
                        format!("{who} on {}", providers::label(&named(&m.text).unwrap_or(a.config.provider)))
                    }
                    None => "the app".into(),
                };
                format!("- {}, {who}: {}", ago(m.created_at), clean(&m.text))
            })
            .collect();
        if lines.is_empty() { "(none)\n".into() } else { lines.join("\n") + "\n" }
    }

    /// The connected AIs, in the order Help tries them. Ones the owner added
    /// come last, and one that just failed after those that didn't.
    fn helpers(&self, connected: &[&str]) -> Vec<(String, ModelPick, Option<Id>)> {
        let plan = connected.iter().filter_map(|k| {
            let provider = crate::connect::provider(k)?;
            // A lighter Claude is plenty for this.
            let model = if provider == Provider::ClaudeCode { "sonnet" } else { providers::default_model(&provider)? };
            let seat = ModelPick { model: self.latest_of(&provider, model), effort: Some("medium".into()), chat_only: Some(true), provider };
            Some((providers::label(&seat.provider).to_owned(), seat, None))
        });
        let mut all: Vec<_> = plan.collect();
        let hour = Utc::now() - Days::hours(1);
        let failing: Vec<Provider> = self
            .list_projects()
            .unwrap_or_default()
            .into_iter()
            .flat_map(|p| self.store().messages_starting(p.id, &["Error: "], hour).unwrap_or_default())
            .filter(|m| matches!(m.kind, MessageKind::System))
            .filter_map(|m| named(&m.text).or_else(|| Some(self.agent(m.agent_id?).ok()?.config.provider)))
            .collect();
        all.sort_by_key(|(_, s, _)| failing.contains(&s.provider));
        all.extend(self.other_ais().into_iter().map(|o| (o.name, ModelPick { provider: o.provider, model: o.model, effort: None, chat_only: None }, Some(o.id))));
        all
    }

    /// Answer one question on the "Something not working?" page. `history` is
    /// the chat so far; `on_screen` holds errors the window shows right now.
    pub async fn help_ask(self: &Arc<Self>, project_id: Option<Id>, history: Vec<HelpTurn>, question: String, on_screen: Vec<String>) -> Result<HelpAnswer> {
        let found = providers::detect().await;
        let ready: Vec<&str> = found.iter().filter(|d| d.installed && d.signed_in != Some(false) && d.missing.is_none()).map(|d| d.kind).collect();
        let state: String = found
            .iter()
            .map(|d| {
                let how = if !d.installed {
                    "not connected"
                } else if d.signed_in == Some(false) {
                    "signed out"
                } else if d.missing.is_some() {
                    "setup not finished"
                } else {
                    "ready"
                };
                format!("- {}: {how}\n", d.label)
            })
            .collect();
        self.help_from(self.helpers(&ready), &state, project_id, history, question, on_screen).await
    }

    async fn help_from(
        self: &Arc<Self>,
        helpers: Vec<(String, ModelPick, Option<Id>)>,
        connections: &str,
        project_id: Option<Id>,
        history: Vec<HelpTurn>,
        question: String,
        on_screen: Vec<String>,
    ) -> Result<HelpAnswer> {
        if question.trim().is_empty() {
            bail!("write what isn't working first");
        }
        let prompt = self.help_prompt(connections, project_id, &history, &question, &on_screen);
        let mut answer = HelpAnswer::default();
        let started = Instant::now();
        for (name, seat, added) in helpers {
            let left = TRY_FOR.min(ALL_FOR.saturating_sub(started.elapsed()));
            if left.is_zero() {
                answer.failed.push(format!("{name}: not tried, the others took too long"));
                continue;
            }
            let key = match added {
                Some(id) => {
                    // Off this thread: macOS may stop to ask about the Keychain.
                    let hub = self.clone();
                    let key = tokio::task::spawn_blocking(move || hub.saved_key(id));
                    match tokio::time::timeout(left, key).await {
                        Ok(k) => k.ok().and_then(Result::ok).flatten(),
                        Err(_) => {
                            answer.failed.push(format!("{name}: its key wasn't unlocked in time"));
                            continue;
                        }
                    }
                }
                None => None,
            };
            let dir = std::env::temp_dir().join(format!("exarca-help-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir)?;
            let res = crate::ask::ask_talking(&self.http, &seat, key, &dir.display().to_string(), &prompt, left).await;
            let _ = std::fs::remove_dir_all(&dir);
            match res {
                Ok(text) if !text.trim().is_empty() => {
                    answer.text = Some(text.trim().to_owned());
                    answer.by = Some(name);
                    return Ok(answer);
                }
                Ok(_) => answer.failed.push(format!("{name}: it gave no answer")),
                Err(e) => {
                    // There's no chat with it here to send a message in.
                    let why = format!("{e:#}").replace(" Send it a message to start it again.", "");
                    answer.failed.push(format!("{name}: {}", clean(&why)));
                }
            }
        }
        Ok(answer)
    }

    fn help_prompt(&self, connections: &str, project_id: Option<Id>, history: &[HelpTurn], question: &str, on_screen: &[String]) -> String {
        let mut out = format!("{TALK}\n\n[How the app works]\n{}\n\n[AIs on this Mac]\n{connections}", crate::help::GUIDE);
        if let Some(p) = project_id.and_then(|id| self.project(id).ok()) {
            let cards = self.pending.lock().unwrap().values().filter(|(_, m)| m.project_id == p.id).count();
            let s = &p.settings;
            out.push_str(&format!(
                "\n[The open project]\nRun: {}\nLead: {}\nCards waiting for the owner: {cards}\nWall: {}\n",
                if s.archived {
                    "none, the project is archived"
                } else if s.run_active {
                    "going"
                } else if s.run_finished {
                    "finished"
                } else {
                    "not going"
                },
                providers::label(&s.lead.provider),
                if s.sandbox { "on" } else { "off" },
            ));
        } else {
            out.push_str("\nNo project is open.\n");
        }
        let shown: Vec<String> = on_screen.iter().filter(|e| !e.trim().is_empty()).take(5).map(|e| format!("- {}\n", clean(e))).collect();
        if !shown.is_empty() {
            out.push_str(&format!("\n[On screen now]\n{}", shown.concat()));
        }
        out.push_str(&format!("\n[Recent errors, newest first; some may be fixed since]\n{}", self.recent_errors(project_id)));
        if !history.is_empty() {
            out.push_str("\n[The chat so far]\n");
            for t in &history[history.len().saturating_sub(12)..] {
                out.push_str(&format!("{}: {}\n", if t.who == "you" { "Owner" } else { "Help" }, t.text));
            }
        }
        out.push_str(&format!("\n[The owner asks]\n{}\n", question.trim()));
        out
    }
}

/// The plan AI an error names. The agent may be on another one by now.
fn named(error: &str) -> Option<Provider> {
    [Provider::ClaudeCode, Provider::Codex, Provider::Antigravity].into_iter().find(|p| error.contains(providers::label(p)))
}

fn ago(at: chrono::DateTime<Utc>) -> String {
    match (Utc::now() - at).num_minutes().max(0) {
        m @ 0..=59 => format!("{m} min ago"),
        m @ 60..=1439 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / 1440),
    }
}

/// One line of an error message, safe to send to an AI: no keys, email
/// addresses, folder paths, computer user name or the end of web addresses.
pub(crate) fn clean(text: &str) -> String {
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    clean_for(text, &user)
}

fn clean_for(text: &str, user: &str) -> String {
    let re = |r: &'static str| Regex::new(r).expect("a valid pattern");
    static RULES: OnceLock<[(Regex, &str); 5]> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            // The site is enough: the rest can name an account or hold a key.
            (re(r#"(?i)\b(https?|wss?)://(?:[^\s/@"']*@)?([^\s/?\#"'<>)\]},;@]+)[^\s"'<>)\]},;]*"#), "$1://$2"),
            (re(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+"), "[email]"),
            // "Bearer x", "api_key = x", {"password":"x"}, "Invalid API key: x".
            (re(r"(?i)\b(bearer|basic)\s+[^\s,;]+"), "$1 [removed]"),
            (
                re(r#"(?i)((?:key|token|password|passwd|passphrase|secret|credentials?|authorization|cookie)["']?\s*[:=]\s*)(?:(?:bearer|basic|invalid|incorrect|wrong)\s+)*["'\[]*[^\s"',;}]+"#),
                "$1[removed]",
            ),
            // "password is x", but not "the token is expired".
            (re(r#"(?i)\b((?:key|token|password|passphrase|secret)\s+(?:is|was)\s+["']?)(?:[^\s"',;]*[0-9_$!-][^\s"',;]*)"#), "$1[removed]"),
        ]
    });
    let mut line = no_paths(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    for (r, with) in rules {
        line = r.replace_all(&line, *with).into_owned();
    }
    // Keys and account ids standing on their own.
    static WORD: OnceLock<Regex> = OnceLock::new();
    line = WORD
        .get_or_init(|| re(r"[A-Za-z0-9_\-]{8,}"))
        .replace_all(&line, |c: &regex::Captures| if looks_secret(&c[0]) { "[removed]".to_owned() } else { c[0].to_owned() })
        .into_owned();
    if user.chars().count() > 2 {
        if let Ok(name) = Regex::new(&format!(r"(?i)(^|[^\p{{L}}\p{{N}}]){}($|[^\p{{L}}\p{{N}}])", regex::escape(user))) {
            // Twice: two names side by side share the character between them.
            for _ in 0..2 {
                line = name.replace_all(&line, "$1[name]$2").into_owned();
            }
        }
    }
    if line.chars().count() > 400 { line.chars().take(400).collect::<String>() + "…" } else { line }
}

/// Folder and file paths become "[path]". Names in them can have spaces, so
/// one runs on to a quote, bracket, comma or colon, or to words that plainly
/// say what went wrong: better to lose a few words than leave half a name.
fn no_paths(text: &str) -> String {
    static START: OnceLock<Regex> = OnceLock::new();
    static END: OnceLock<Regex> = OnceLock::new();
    let start = START.get_or_init(|| Regex::new(r#"(?i)(^|[\s"'`=:(\[{,<>|])(file:/+|~/|/[^\s/"'`,:;)\]}|<>]|[a-z]:\\)"#).expect("a valid pattern"));
    let end = END.get_or_init(|| {
        Regex::new(r#"["'`,:;)\]}|<>\n]|\.(?:\s|$)|\s(?:E[A-Z]{3,}\b|\(|[a-z]+://|~?/|(?:failed|exited|because|denied|does not|doesn't|not found|timed out|no such|is not|isn't|was not|wasn't)\b)"#).expect("a valid pattern")
    });
    let (mut out, mut rest) = (String::new(), text);
    while let Some(c) = start.captures(rest) {
        let at = c.get(2).expect("a path's start");
        out.push_str(&rest[..at.start()]);
        out.push_str("[path]");
        let tail = &rest[at.end()..];
        rest = end.find(tail).map_or("", |e| &tail[e.start()..]);
    }
    out + rest
}

fn looks_secret(w: &str) -> bool {
    const STARTS: [&str; 14] = ["sk-", "sk_", "pk_", "rk_", "ghp_", "gho_", "ghs_", "github_pat_", "xox", "aiza", "akia", "eyj", "hf_", "gsk_"];
    let low = w.to_lowercase();
    if STARTS.iter().any(|s| low.starts_with(s)) || Uuid::parse_str(w).is_ok() {
        return true;
    }
    // A long run of letters and digits together: a key or an account's id.
    w.split('-').any(|p| p.len() >= 20 && p.chars().any(|c| c.is_ascii_digit()) && p.chars().any(|c| c.is_ascii_alphabetic()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    async fn hub_with_lead() -> Result<(Arc<Hub>, Agent)> {
        let hub = Hub::with_store(Store::in_memory()?, None).await?;
        let d = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&d)?;
        let p = hub.create_project("Secret plans".into(), d.display().to_string())?;
        let lead = hub.sync_lead(p.id).await?;
        Ok((hub, lead))
    }

    #[test]
    fn errors_lose_keys_and_personal_details() {
        let c = |t: &str| clean_for(t, "dana");
        for (dirty, gone) in [
            (concat!("bad key sk-", "ant-abc123 used"), "abc123"),
            ("header Authorization: Bearer abc.def", "abc.def"),
            ("api_key=hunter2 refused", "hunter2"),
            ("password: hunter2", "hunter2"),
            ("signed in as \"dana@example.com\".", "dana"),
            ("can't open /Users/dana/My Work/plan.md: denied", "Work"),
            ("can't open '/Users/dana/plan.md'", "plan"),
            ("no folder for dana here", "dana"),
            ("can't open /Users/dana/My Secret Work/plan.md: denied", "Secret"),
            ("ENOENT:/Users/dana/acme/x.txt", "acme"),
            ("{\"cwd\":\"/Users/dana/acme\",\"code\":1}", "acme"),
            ("no folder /Users/dana/Acme Client", "Client"),
            ("spawn ~/Acme Client/run failed", "Client"),
            ("x-api-key: hunter2-abc", "hunter2"),
            ("Invalid API key: hunter2abc", "hunter2"),
            ("access_token: hunter2abc", "hunter2"),
            ("{\"password\":\"hunter2\"}", "hunter2"),
            ("api_key = hunter2", "hunter2"),
            ("password is hunter2", "hunter2"),
            ("token: invalid hunter2", "hunter2"),
            ("Authorization: Basic ZGFuYTpwdw==", "ZGFu"),
            ("(user:dana) dana's Mac user=dana dana dana", "dana"),
            ("GET https://dana:pw@api.example.com/v1/acct_9?key=x failed", "acct"),
            ("org 8f14e45fceea167a5a36dedd4bea2543 is over", "8f14"),
            ("request 0b5d1c1e-6d1f-4a53-9b0e-2f6f0c4b7a11", "0b5d"),
        ] {
            assert!(!c(dirty).contains(gone), "{dirty} -> {}", c(dirty));
        }
        assert_eq!(c("GET https://api.example.com/v1/x failed"), "GET https://api.example.com failed");
        assert_eq!(c("can't open /Users/dana/My Work/plan.md: denied"), "can't open [path]: denied");
        // What says what went wrong stays.
        for plain in ["Claude Code needs you to sign in again. Use Sign in next to Claude Code under Connections, then try again.", "timed out after 120 s", "404 at 12:30, read/write is off", "model claude-opus-5-5-20260101 not found (404)", "The token is expired"] {
            assert_eq!(c(plain), plain);
        }
    }

    #[tokio::test]
    async fn the_prompt_has_the_errors_but_not_the_work() -> Result<()> {
        let (hub, lead) = hub_with_lead().await?;
        let mut s = hub.project(lead.project_id)?.settings;
        s.goal = "Launch the moon shop".into();
        hub.update_project(lead.project_id, "Secret plans".into(), s)?;
        hub.system(&lead, concat!("Error: Claude Code has hit its usage limit, key sk-", "ant-abc123"));
        hub.system(&lead, "Just a status line");
        for open in [Some(lead.project_id), None] {
            let p = hub.help_prompt("- Codex: ready\n", open, &[HelpTurn { who: "you".into(), text: "earlier".into() }], "Why?", &["Can't read /Users/x/y".into()]);
            assert!(p.contains(crate::help::GUIDE) && p.contains("the lead on Claude Code: Error: Claude Code has hit its usage limit") && p.contains("Owner: earlier"));
            for private in ["moon shop", "Secret plans", "abc123", "status line", "/Users/x"] {
                assert!(!p.contains(private), "{private}");
            }
        }
        // The lead gets the errors with the guide.
        assert!(hub.app_guide(&lead)?.contains("has hit its usage limit, key [removed]"));
        Ok(())
    }

    #[tokio::test]
    async fn an_ai_that_just_failed_is_tried_last() -> Result<()> {
        let (hub, lead) = hub_with_lead().await?;
        let names = |hub: &Hub| hub.helpers(&["claudeCode", "codex"]).into_iter().map(|h| h.0).collect::<Vec<_>>();
        assert_eq!(names(&hub), ["Claude Code", "Codex"]);
        hub.system(&lead, "Error: Claude Code needs you to sign in again.");
        assert_eq!(names(&hub), ["Codex", "Claude Code"]);
        // The error stays Claude's once the lead has moved to Codex, however
        // much has happened since.
        let mut config = lead.config.clone();
        config.provider = Provider::Codex;
        hub.update_agent(lead.id, "Lead".into(), config).await?;
        for _ in 0..450 {
            hub.system(&lead, "Just a status line");
        }
        assert_eq!(names(&hub), ["Codex", "Claude Code"]);
        assert!(hub.recent_errors(None).contains("the lead on Claude Code: "));
        // With nothing connected there's no answer, and no error either.
        let a = hub.help_from(vec![], "", None, vec![], "Why?".into(), vec![]).await?;
        assert!(a.text.is_none() && a.failed.is_empty());
        Ok(())
    }

    /// The first AI can't start; the next one answers.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn help_moves_on_to_an_ai_that_works() -> Result<()> {
        let (hub, lead) = hub_with_lead().await?;
        let ai = |command: &str, args: Vec<String>| ModelPick {
            provider: Provider::CustomAcp { command: command.into(), args },
            model: String::new(),
            effort: None,
            chat_only: None,
        };
        let standin = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/standins/agent.py");
        let list = vec![("Broken".into(), ai("no-such-program", vec![]), None), ("Works".into(), ai("python3", vec![standin.into()]), None)];
        let before = hub.project(lead.project_id)?.settings;
        let a = hub.help_from(list, "", Some(lead.project_id), vec![], "Why no answer?".into(), vec![]).await?;
        assert!(a.text.is_some_and(|t| t.starts_with("done: ")) && a.by.as_deref() == Some("Works"));
        assert!(a.failed.len() == 1 && a.failed[0].starts_with("Broken: "), "{:?}", a.failed);
        assert_eq!(hub.project(lead.project_id)?.settings, before);
        // One that stops halfway says so, without advice that fits only a chat.
        let crash = vec![("Works".into(), ai("python3", vec![standin.into()]), None)];
        let a = hub.help_from(crash, "", None, vec![], "DO:crash".into(), vec![]).await?;
        assert_eq!(a.failed, ["Works: It stopped unexpectedly."]);
        assert_eq!(hub.list_messages(lead.project_id, 100)?.iter().filter(|m| m.kind == MessageKind::User).count(), 0);
        Ok(())
    }
}
