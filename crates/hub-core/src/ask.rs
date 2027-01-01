//! One-off questions to a model in a short, read-only session of its official
//! agent (Claude Code, Codex, Antigravity, Grok Build): the report and listening use it.
//! It draws on your plan like any other agent.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;

use crate::acp::{permission_answer, AcpConnection, AcpEvent};
use crate::model::{ModelPick, Provider};
use crate::providers;

pub const ASK_TIMEOUT: Duration = Duration::from_secs(300);

/// How a one-off session answers a permission request: reads and plainly
/// safe commands in the project go ahead, so it can check the work; anything
/// else is refused with the agent's own reject option. ("Cancelled" would end
/// the whole turn, and with it the answer.)
pub fn pick_permission(params: &Value, cwd: &str, sandboxed: bool) -> Value {
    let read = params.get("toolCall").is_some_and(|t| crate::safety::is_safe(t, cwd, &[], sandboxed));
    if read { choose(params, &["allow_once", "allow_always"], None) } else { refuse(params) }
}

fn refuse(params: &Value) -> Value {
    choose(params, &["reject_once", "reject_always"], Some("Refused: you can't do that here. Don't try it another way; answer from what you have."))
}

/// The first option of one of these kinds, or "cancelled" when there's none.
fn choose(params: &Value, kinds: &[&str], no: Option<&str>) -> Value {
    let options = params.get("options").and_then(Value::as_array).cloned().unwrap_or_default();
    let choice = kinds.iter().find_map(|k| options.iter().find(|o| o.get("kind").and_then(Value::as_str) == Some(k)).and_then(|o| o.get("optionId").cloned()));
    permission_answer(choice.as_ref().and_then(Value::as_str), no)
}

/// Ask a model one question in a short read-only session and return its reply.
pub async fn ask_model(seat: &ModelPick, cwd: &str, prompt: &str) -> Result<String> {
    ask_model_with(seat, cwd, prompt, vec![]).await
}

/// One question to an AI the owner added: an endpoint (with `key`, if it
/// needs one) or an ACP agent.
pub async fn ask_added(http: &reqwest::Client, seat: &ModelPick, key: Option<String>, cwd: &str, prompt: &str) -> Result<String> {
    ask_any(http, seat, key, cwd, prompt, ASK_TIMEOUT, false).await
}

/// A question to any AI that may only talk: `ask_added` for the plan AIs too,
/// with every tool the app can take away taken away. It refuses whatever the
/// AI asks to do, ends the session if it reaches for a tool anyway, and on a
/// Mac never starts it unwalled.
pub async fn ask_talking(http: &reqwest::Client, seat: &ModelPick, key: Option<String>, cwd: &str, prompt: &str, limit: Duration) -> Result<String> {
    ask_any(http, seat, key, cwd, prompt, limit, true).await
}

async fn ask_any(http: &reqwest::Client, seat: &ModelPick, key: Option<String>, cwd: &str, prompt: &str, limit: Duration, talk: bool) -> Result<String> {
    let Provider::OpenAiCompatible { base_url, .. } = &seat.provider else {
        return ask_within(seat, cwd, prompt, vec![], limit, talk).await;
    };
    let mut chat = crate::openai::OpenAiChat::new(base_url.clone(), key, seat.model.clone(), "Answer what you are asked. You have no tools.".into());
    match tokio::time::timeout(limit, chat.send(http, prompt)).await {
        Err(_) => Err(anyhow!("timed out after {} s", limit.as_secs())),
        Ok(r) => r.map_err(|e| anyhow!(providers::plain_error(&seat.provider, &format!("{e:#}")))),
    }
}

/// `ask_model` with extra prompt content blocks (audio, images) after the text.
pub async fn ask_model_with(seat: &ModelPick, cwd: &str, prompt: &str, blocks: Vec<Value>) -> Result<String> {
    ask_within(seat, cwd, prompt, blocks, ASK_TIMEOUT, false).await
}

/// What a talk-only session can't open: the other AIs' sign-ins and chats.
fn other_ais_data(provider: &Provider, home: &str) -> Vec<String> {
    let own: &[&str] = match provider {
        Provider::ClaudeCode => &[".claude", ".claude.json", "Library/Application Support/Claude"],
        Provider::Codex => &[".codex", "Library/Application Support/Codex", "Library/Application Support/com.openai.codex"],
        Provider::Antigravity => &[".gemini", "Library/Application Support/Antigravity"],
        Provider::Grok => &[".grok"],
        _ => &[],
    };
    [
        ".claude",
        ".claude.json",
        "Library/Application Support/Claude",
        ".codex",
        "Library/Application Support/Codex",
        "Library/Application Support/com.openai.codex",
        ".gemini",
        "Library/Application Support/Antigravity",
        ".grok",
    ]
    .iter()
    .filter(|d| !own.contains(d))
    .map(|d| format!("{home}/{d}"))
    .collect()
}

async fn ask_within(seat: &ModelPick, cwd: &str, prompt: &str, blocks: Vec<Value>, limit: Duration, talk: bool) -> Result<String> {
    crate::disconnect::require_on(&seat.provider)?;
    let mut spec = providers::launch_spec(&seat.provider)
        .ok_or_else(|| anyhow!("this needs Claude Code, Codex, Antigravity or Grok Build"))?;
    // These only read: wall them into the project folder too.
    let sandboxed = crate::sandbox::available();
    let added = seat.provider.is_added();
    if added {
        providers::deny_changes(&mut spec);
    }
    // An added AI, or one that may only talk, is never started without the wall.
    let must_wall = (added || talk) && cfg!(target_os = "macos");
    if must_wall && !sandboxed {
        return Err(anyhow!(crate::sandbox::NOT_WALLED));
    }
    let guard = match std::env::var("HOME") {
        Ok(home) if talk && !added => crate::protect::Guard { no_access: other_ais_data(&seat.provider, &home), ..Default::default() },
        _ => crate::protect::Guard::default(),
    };
    if added && cfg!(target_os = "macos") {
        let access = crate::sandbox::Access::for_agent(&seat.provider, true);
        spec = crate::sandbox::wrap_for(&spec, cwd, &crate::protect::Guard::default(), &crate::sandbox::program_dirs(&seat.provider), &[], &access)?;
    } else if sandboxed {
        spec = crate::sandbox::wrap_for(&spec, cwd, &guard, &[], &[], &crate::sandbox::Access::for_agent(&seat.provider, false))?;
    } else {
        spec = crate::sandbox::unwalled(spec, &seat.provider)?;
    }
    if talk && seat.provider == Provider::Codex {
        // After the wall's own settings, which let it work without asking.
        spec.env.extend(providers::codex_talk_env());
    }
    // If the download fails, the start below says what's wrong.
    let _ = crate::connect::connector_ready(&seat.provider).await;
    crate::disconnect::require_on(&seat.provider)?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let conn = AcpConnection::spawn(&spec, cwd, tx).map_err(|e| anyhow!(providers::plain_error(&seat.provider, &format!("{e:#}"))))?;
    if must_wall && !crate::sandbox::confirm_walled(conn.pid).await {
        conn.kill().await;
        return Err(anyhow!(crate::sandbox::NOT_WALLED));
    }

    // Collect the reply; let it read, and refuse anything else.
    let collector = {
        let conn = conn.clone();
        let cwd = cwd.to_owned();
        tokio::spawn(async move {
            let mut text = String::new();
            while let Some(ev) = rx.recv().await {
                match ev {
                    AcpEvent::Update { update, .. } => {
                        if talk && update.get("sessionUpdate").and_then(Value::as_str) == Some("tool_call") {
                            conn.kill().await;
                            return Err(anyhow!("it tried to do something instead of answering"));
                        }
                        if update.get("sessionUpdate").and_then(Value::as_str) == Some("agent_message_chunk") {
                            if let Some(t) = update.pointer("/content/text").and_then(Value::as_str) {
                                text.push_str(t);
                            }
                        }
                    }
                    AcpEvent::Request { rpc_id, method, params } => {
                        let reply = if method == "session/request_permission" {
                            Ok(if talk { refuse(&params) } else { pick_permission(&params, &cwd, sandboxed && !added) })
                        } else {
                            Err("read-only session".to_owned())
                        };
                        let _ = conn.respond(rpc_id, reply);
                    }
                    AcpEvent::Exited(_) => break,
                    AcpEvent::Stderr(_) | AcpEvent::Flush(_) => {}
                }
            }
            Ok(text)
        })
    };

    let run = async {
        conn.initialize(false).await?;
        let extra = if seat.chat_only() {
            providers::chat_only_params(
                &seat.provider,
                "Answer what you are asked, in the format asked. You have no tools.",
            )
        } else {
            providers::read_only_params(
                &seat.provider,
                "You can read the project's files (Read, Grep, Glob) to check the work before you answer; you \
                 can't change anything. Answer what you are asked, in the format asked.",
            )
        };
        let (session, info) = conn.new_session_with(cwd, &[], extra).await?;
        let notes = conn.apply_model_and_effort(&session, &info, Some(&seat.model), seat.effort.as_deref()).await;
        // A mistyped model name must not pass as working on the default one.
        // In Ask Help, no effort means that the owner picked the model.
        let picked = talk && seat.effort.is_none();
        let wrong = notes.iter().find(|n| added || (picked && (n.starts_with("Model ") || n.starts_with("Could not set model"))));
        // An older Claude by its full id would run as the newest of its family.
        if picked && seat.provider == Provider::ClaudeCode && !info.to_string().contains(&format!("\"{}\"", seat.model)) && providers::other_version(&seat.model) {
            return Err(anyhow!("Model {} isn't offered. Pick one from the list", seat.model));
        }
        if let Some(n) = wrong {
            return Err(anyhow!("{}", n.replace("; using the default", "").replace(", using the agent's default", "")));
        }
        let mut content = vec![json!({ "type": "text", "text": prompt })];
        content.extend(blocks);
        conn.request("session/prompt", json!({ "sessionId": session, "prompt": content })).await
    };
    let outcome = tokio::select! {
        r = tokio::time::timeout(limit, run) => r,
        e = crate::disconnect::until_off(&seat.provider) => Ok(Err(e)),
    };
    conn.kill().await;
    let text = collector.await.unwrap_or_else(|_| Ok(String::new()))?;
    match outcome {
        Err(_) => Err(anyhow!("timed out after {} s", limit.as_secs())),
        Ok(Err(e)) => Err(anyhow!(providers::plain_error(&seat.provider, &format!("{e:#}")))),
        Ok(Ok(_)) => Ok(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talking_keeps_the_other_ais_data_shut() {
        let shut = other_ais_data(&Provider::Codex, "/Users/a");
        assert!(shut.contains(&"/Users/a/.claude".to_owned()) && shut.contains(&"/Users/a/.gemini".to_owned()));
        assert!(!shut.iter().any(|d| d.contains("odex")));
    }

    #[test]
    fn talking_refuses_even_reading() {
        let ask = json!({ "toolCall": { "kind": "read", "locations": [] }, "options": [
            { "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }] });
        assert_eq!(refuse(&ask).pointer("/outcome/optionId"), Some(&json!("no")));
    }
}

