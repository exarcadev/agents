//! Ask Help, on the "Something not working?" page: for when the lead itself
//! can't answer. It runs apart from the lead, on the connected AI the owner
//! picks there and no other, and only talks: no hub tools, an empty folder of its own, every
//! request to do something refused (see `ask::ask_talking`), and nothing
//! about the project's work. It gets the app's guide, which AIs are
//! connected, and recent error messages with keys and personal details out.

use anyhow::{bail, Context, Result};
use chrono::{Duration as Days, Utc};
use serde::{Deserialize, Serialize};
use regex::Regex;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use uuid::Uuid;

use crate::hub::Hub;
use crate::model::*;
use crate::providers;

/// How long the AI gets to answer.
const TRY_FOR: Duration = Duration::from_secs(120);

/// An AI that can answer: its name, its model, and its id if the owner added it.
type Helper = (String, ModelPick, Option<Id>);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelpTurn {
    /// "you" or "help".
    pub who: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HelpAnswer {
    /// The answer; none when the AI couldn't give one.
    pub text: Option<String>,
    /// Which AI was asked.
    pub by: String,
    /// Why it couldn't answer.
    pub failed: Option<String>,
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

    /// The AI the owner picked to answer: a plan's kind, such as "codex", or
    /// the id of one they added. `model` is the model they picked for a plan
    /// AI; with none the app picks one. An added AI has its own.
    fn helper(&self, ai: &str, model: Option<&str>) -> Result<Helper> {
        if let Some(provider) = crate::connect::provider(ai) {
            if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
                // No effort: not every model has one. See `ask_within`.
                let seat = ModelPick { model: m.to_owned(), effort: None, chat_only: Some(true), provider };
                return Ok((providers::label(&seat.provider).to_owned(), seat, None));
            }
            // A lighter Claude is plenty for this.
            let model = if provider == Provider::ClaudeCode { Some("sonnet") } else { providers::default_model(&provider) };
            let model = model.with_context(|| format!("{} can't answer here", providers::label(&provider)))?;
            let seat = ModelPick { model: self.latest_of(&provider, model), effort: Some("medium".into()), chat_only: Some(true), provider };
            return Ok((providers::label(&seat.provider).to_owned(), seat, None));
        }
        let o = self.other_ais().into_iter().find(|o| o.id.to_string() == ai).context("It isn't connected any more.")?;
        Ok((o.name, ModelPick { provider: o.provider, model: o.model, effort: None, chat_only: None }, Some(o.id)))
    }

    /// Answer one question on the "Something not working?" page with the AI
    /// and model the owner picked, and no other. `history` is the chat so far;
    /// `on_screen` holds errors the window shows right now.
    pub async fn help_ask(self: &Arc<Self>, ai: String, model: Option<String>, project_id: Option<Id>, history: Vec<HelpTurn>, question: String, on_screen: Vec<String>) -> Result<HelpAnswer> {
        let helper = self.helper(&ai, model.as_deref())?;
        let found = providers::detect().await;
        let how = |d: &providers::Detected| {
            if d.disconnected {
                "disconnected"
            } else if !d.installed {
                "not connected"
            } else if d.signed_in == Some(false) {
                "signed out"
            } else if d.missing.is_some() {
                "setup not finished"
            } else {
                "ready"
            }
        };
        if let Some(d) = found.iter().find(|d| d.kind == ai && how(d) != "ready") {
            return Ok(HelpAnswer { by: helper.0, failed: Some(format!("It's {}. Look under Connections.", how(d))), text: None });
        }
        let state: String = found.iter().map(|d| format!("- {}: {}\n", d.label, how(d))).collect();
        self.help_from(helper, &state, project_id, history, question, on_screen).await
    }

    async fn help_from(
        self: &Arc<Self>,
        (by, seat, added): Helper,
        connections: &str,
        project_id: Option<Id>,
        history: Vec<HelpTurn>,
        question: String,
        on_screen: Vec<String>,
    ) -> Result<HelpAnswer> {
        if question.trim().is_empty() {
            bail!("write what isn't working first");
        }
        let failed = |by: String, why: String| Ok(HelpAnswer { text: None, by, failed: Some(why) });
        let key = match added {
            Some(id) => {
                // Off this thread: macOS may stop to ask about the Keychain.
                let hub = self.clone();
                let key = tokio::task::spawn_blocking(move || hub.saved_key(id));
                match tokio::time::timeout(TRY_FOR, key).await {
                    Ok(k) => k.ok().and_then(Result::ok).flatten(),
                    Err(_) => return failed(by, "Its key wasn't unlocked in time.".into()),
                }
            }
            None => None,
        };
        let prompt = self.help_prompt(connections, project_id, &history, &question, &on_screen);
        let dir = std::env::temp_dir().join(format!("exarca-help-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir)?;
        let res = crate::ask::ask_talking(&self.http, &seat, key, &dir.display().to_string(), &prompt, TRY_FOR).await;
        let _ = std::fs::remove_dir_all(&dir);
        match res {
            Ok(text) if !text.trim().is_empty() => Ok(HelpAnswer { text: Some(text.trim().to_owned()), by, failed: None }),
            Ok(_) => failed(by, "It gave no answer.".into()),
            // There's no chat with it here to send a message in.
            Err(e) => failed(by, clean(&format!("{e:#}").replace(" Send it a message to start it again.", ""))),
        }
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
    [Provider::ClaudeCode, Provider::Codex, Provider::Antigravity, Provider::Grok].into_iter().find(|p| error.contains(providers::label(p)))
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
    async fn an_error_stays_with_the_ai_it_was_about() -> Result<()> {
        let (hub, lead) = hub_with_lead().await?;
        hub.system(&lead, "Error: Claude Code needs you to sign in again.");
        // Also once the lead has moved to Codex.
        let mut config = lead.config.clone();
        config.provider = Provider::Codex;
        hub.update_agent(lead.id, "Lead".into(), config).await?;
        assert!(hub.recent_errors(None).contains("the lead on Claude Code: "));
        Ok(())
    }

    #[tokio::test]
    async fn the_picked_ai_answers_and_no_other() -> Result<()> {
        let (hub, _) = hub_with_lead().await?;
        for (kind, name) in [("claudeCode", "Claude Code"), ("codex", "Codex"), ("antigravity", "Antigravity"), ("grok", "Grok Build")] {
            let (by, seat, added) = hub.helper(kind, None)?;
            assert!(by == name && Some(&seat.provider) == crate::connect::provider(kind).as_ref() && added.is_none());
        }
        // A picked model is used as it is; blank is the app's pick.
        assert_eq!(hub.helper("codex", Some("gpt-x"))?.1.model, "gpt-x");
        assert_eq!(hub.helper("codex", Some(" "))?.1, hub.helper("codex", None)?.1);
        // One that's gone is said, not replaced.
        for gone in ["", &Uuid::new_v4().to_string()] {
            assert!(hub.help_ask(gone.into(), None, None, vec![], "Why?".into(), vec![]).await.is_err());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn help_answers_or_says_why_not() -> Result<()> {
        let (hub, lead) = hub_with_lead().await?;
        let ai = |name: &str, command: &str, args: Vec<String>| {
            let seat = ModelPick { provider: Provider::CustomAcp { command: command.into(), args }, model: String::new(), effort: None, chat_only: None };
            (name.to_owned(), seat, None)
        };
        let standin = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/standins/agent.py");
        let works = || ai("Works", "python3", vec![standin.into()]);
        let before = hub.project(lead.project_id)?.settings;
        let a = hub.help_from(works(), "", Some(lead.project_id), vec![], "Why no answer?".into(), vec![]).await?;
        assert!(a.text.is_some_and(|t| t.starts_with("done: ")) && a.by == "Works" && a.failed.is_none());
        let a = hub.help_from(ai("Broken", "no-such-program", vec![]), "", None, vec![], "Why?".into(), vec![]).await?;
        assert!(a.text.is_none() && a.by == "Broken" && a.failed.is_some());
        assert_eq!(hub.project(lead.project_id)?.settings, before);
        // One that stops halfway says so, without advice that fits only a chat.
        let a = hub.help_from(works(), "", None, vec![], "DO:crash".into(), vec![]).await?;
        assert_eq!(a.failed.as_deref(), Some("It stopped unexpectedly."));
        assert_eq!(hub.list_messages(lead.project_id, 100)?.iter().filter(|m| m.kind == MessageKind::User).count(), 0);
        Ok(())
    }
}
