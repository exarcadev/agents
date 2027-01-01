//! Whole runs against stand-in agent programs (tests/standins/agent.py): the
//! hub starts them like the real ones, and nothing calls a model. These cover
//! what happens when something goes wrong mid-run: an agent that says
//! nothing, crashes, is stopped, or is cut off by a restart.
#![cfg(unix)]

use hub_core::model::*;
use hub_core::store::Store;
use hub_core::{roles, Hub};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Puts the stand-ins on PATH as `agy`, `npx` and `grok`, once.
fn use_standins() {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("standins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // Copied next to them: inside the macOS wall the repo can't be read.
        let script = dir.join("agent.py");
        std::fs::write(&script, include_str!("standins/agent.py")).unwrap();
        for name in ["agy", "npx", "grok"] {
            let f = dir.join(name);
            std::fs::write(&f, format!("#!/bin/sh\nexec python3 '{}' \"$@\"\n", script.display())).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::env::set_var("PATH", format!("{}:{}", dir.display(), std::env::var("PATH").unwrap_or_default()));
        dir
    });
}

fn bus() -> Option<(PathBuf, Vec<String>)> {
    Some((PathBuf::from("hub-bus"), vec![]))
}

fn folder(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flow-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The benchmark research a lead has to save before it can split work.
fn research() -> serde_json::Value {
    let urls = [
        "https://www.vals.ai/benchmarks/vals_index",
        "https://epoch.ai/benchmarks",
        "https://www.swebench.com/",
        "https://www.tbench.ai/leaderboard",
        "https://livebench.ai/",
    ];
    let scores: Vec<_> = urls.iter().map(|u| json!({ "model": "GPT-6.3 Astra", "benchmark": "Coding", "score": "62%", "date": "2026-12-01", "url": u })).collect();
    json!({ "text": "| coding | GPT-6.3 Astra |\n".repeat(20), "scores": scores })
}

/// A project with a stand-in lead, ready to split work without asking.
async fn project(hub: &Arc<Hub>, tag: &str) -> anyhow::Result<(Project, Agent)> {
    let p = hub.create_project("Demo".into(), folder(tag).display().to_string())?;
    let mut s = p.settings.clone();
    s.approve_split = false;
    s.goal = "A page".into();
    s.rules.stop_near_limit = false;
    hub.update_project(p.id, p.name.clone(), s)?;
    let lead = hub.sync_lead(p.id).await?;
    hub.save_research("Lead", &research())?;
    Ok((hub.project(p.id)?, lead))
}

async fn setup(tag: &str) -> anyhow::Result<(Arc<Hub>, Project, Agent)> {
    use_standins();
    let hub = Hub::with_store(Store::in_memory()?, bus()).await?;
    let (p, lead) = project(&hub, tag).await?;
    Ok((hub, p, lead))
}

async fn split(hub: &Arc<Hub>, lead: &Agent, part: &str, task: &str, model: &str) -> anyhow::Result<Agent> {
    hub.bus_call(lead.id, "split_work", json!({ "parts": [{ "part": part, "task": task, "model": model }], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await?;
    Ok(hub.list_agents(lead.project_id)?.into_iter().find(|a| a.config.part.as_deref() == Some(part)).unwrap())
}

fn log(p: &Project) -> String {
    std::fs::read_to_string(Path::new(&p.folder).join("standin.log")).unwrap_or_default()
}

/// Waits until `f` holds (up to 15 s).
async fn wait(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}");
}

fn heard(hub: &Hub, to: &Agent) -> Vec<String> {
    hub.list_messages(to.project_id, 2000)
        .unwrap()
        .into_iter()
        .filter(|m| m.agent_id == Some(to.id) && matches!(m.kind, MessageKind::FromAgent { .. }))
        .map(|m| m.text)
        .collect()
}

fn open_cards(hub: &Hub, p: &Project) -> usize {
    hub.list_messages(p.id, 2000).unwrap().iter().filter(|m| matches!(m.kind, MessageKind::Permission { resolved: None, .. })).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_old_help_chats_model_goes_away() -> anyhow::Result<()> {
    let db = folder("help-seat").join("hub.db");
    Store::open(&db)?.set_setting("help_seat", r#"{"provider":{"kind":"claudeCode"},"model":"sonnet"}"#)?;
    let _hub = Hub::start(&db, bus()).await?;
    assert_eq!(Store::open(&db)?.get_setting("help_seat")?, None);
    Ok(())
}

/// A lead that sleeps until its agents are done would never get their
/// reports: they come after its turn. So the app ends that turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_lead_that_sleeps_still_gets_its_reports() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("sleeps").await?;
    split(&hub, &lead, "Part", "DO:slow=1.5", "gemini-4-neon").await?;
    hub.owner_direct_message(lead.id, "DO:repeat=Sleep".into()).await?;
    wait("the report to reach the lead", || log(&p).contains("prompt [Report from")).await;
    assert_eq!(open_cards(&hub, &p), 0, "nothing for you to press");
    Ok(())
}

/// "Stop this turn" on a "Seems stuck" card ends that turn only: a report
/// waiting behind it still arrives.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_stuck_lead_keeps_the_waiting_report() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("stuck").await?;
    hub.owner_direct_message(lead.id, "DO:repeat=Check".into()).await?;
    wait("the stuck card", || open_cards(&hub, &p) == 1).await;
    split(&hub, &lead, "Part", "x", "gemini-4-neon").await?;
    wait("the report to wait", || !heard(&hub, &lead).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!log(&p).contains("prompt [Report from"));
    let list = hub.bus_call(lead.id, "list_team", json!({})).await?;
    assert!(list.contains("End your turn now"), "{list}");
    let card = hub.list_messages(p.id, 2000)?.into_iter().find_map(|m| match m.kind {
        MessageKind::Permission { request_id, resolved: None, .. } => Some(request_id),
        _ => None,
    });
    hub.respond_permission(&card.unwrap(), Some("stop".into())).await?;
    wait("the report to reach the lead", || log(&p).contains("prompt [Report from")).await;
    Ok(())
}

/// Your question to the lead mid-run: it answers, and the run stays as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_mid_run_changes_nothing() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("question").await?;
    let part = split(&hub, &lead, "Slow", "DO:slow=30", "gemini-4-neon").await?;
    hub.owner_direct_message(lead.id, "What does Needs you mean? DO:slow=30".into()).await?;
    let h = hub.clone();
    wait("the lead to start answering", || h.busy_agents(p.id).unwrap().contains(&lead.name)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    hub.bus_call(lead.id, "app_guide", json!({})).await?;
    let no = hub.bus_call(lead.id, "message_agent", json!({ "to": part.name, "text": "Stop" })).await.unwrap_err();
    assert!(no.to_string().contains("asked about the app"), "{no}");
    hub.stop_run(p.id).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_reaches_the_lead_whole() -> anyhow::Result<()> {
    let (hub, _p, lead) = setup("whole").await?;
    let want: String = (0..400).map(|i| format!("[{i}]")).collect();
    for round in 0..10 {
        split(&hub, &lead, &format!("Part {round}"), "DO:chunks=400", "gemini-4-neon").await?;
    }
    wait("10 reports", || heard(&hub, &lead).len() >= 10).await;
    let cut = heard(&hub, &lead).iter().filter(|t| **t != want).count();
    assert_eq!(cut, 0, "{cut} of 10 reports were cut short");
    Ok(())
}

fn prompts(p: &Project, with: &str) -> Vec<String> {
    log(p).lines().filter(|l| l.contains(" prompt ") && l.contains(with)).map(str::to_owned).collect()
}

/// Reports that come in while the lead is busy reach it in one turn, each
/// whole and in order; what you write in between keeps its place.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_reports_reach_the_lead_together() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("bundle").await?;
    hub.owner_direct_message(lead.id, "DO:slow=2.5".into()).await?;
    wait("the lead to be busy", || !prompts(&p, "DO:slow=2.5").is_empty()).await;
    let want: String = (0..40).map(|i| format!("[{i}]")).collect();
    for n in 1..=3 {
        split(&hub, &lead, &format!("Part {n}"), "DO:chunks=40", "gemini-4-neon").await?;
        wait("the report to wait", || heard(&hub, &lead).len() == n).await;
    }
    hub.owner_direct_message(lead.id, "How is it going?".into()).await?;
    split(&hub, &lead, "Part 4", "DO:chunks=40", "gemini-4-neon").await?;
    wait("the last report", || prompts(&p, "[Report from").len() == 2).await;
    wait("the lead to be done", || hub.busy_agents(p.id).unwrap().is_empty()).await;
    let got = prompts(&p, "");
    let at = |with: &str| got.iter().position(|l| l.contains(with)).unwrap();
    let together = &got[at("3 reports came in")];
    assert_eq!((together.matches("[Report from").count(), together.matches(&want).count()), (3, 3), "{together}");
    assert!(at("3 reports came in") < at("How is it going?"));
    assert_eq!(got.last().unwrap().matches(&want).count(), 1, "the fourth, by itself, after your question");
    assert_eq!(prompts(&p, "[Report from").len(), 2, "none comes twice");
    Ok(())
}

/// "Stop this turn" while the lead has three: the two behind the first come
/// again, before what you wrote after them.
#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_turn_with_reports_keeps_the_ones_behind_it() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("bundlestop").await?;
    hub.owner_direct_message(lead.id, "DO:slow=3".into()).await?;
    wait("the lead to be busy", || !prompts(&p, "DO:slow=3").is_empty()).await;
    for (n, effort) in [(1, "DO:repeat=Check"), (2, "low"), (3, "high")] {
        let part = json!({ "part": format!("Part {n}"), "task": "DO:chunks=3", "model": "gemini-4-neon", "effort": effort });
        hub.bus_call(lead.id, "split_work", json!({ "parts": [part], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await?;
        wait("the report to wait", || heard(&hub, &lead).len() == n).await;
    }
    hub.owner_direct_message(lead.id, "And now?".into()).await?;
    wait("the stuck card", || open_cards(&hub, &p) == 1).await;
    let card = hub.list_messages(p.id, 2000)?.into_iter().find_map(|m| match m.kind {
        MessageKind::Permission { request_id, resolved: None, .. } => Some(request_id),
        _ => None,
    });
    hub.respond_permission(&card.unwrap(), Some("stop".into())).await?;
    wait("your message", || !prompts(&p, "And now?").is_empty()).await;
    let got = prompts(&p, "");
    assert!(got[got.len() - 2].contains("2 reports came in"), "{got:?}");
    Ok(())
}

/// Cut off while the lead reads them: all of them come again, once.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_reports_that_came_together() -> anyhow::Result<()> {
    use_standins();
    let db = std::env::temp_dir().join(format!("flow-{}.db", uuid::Uuid::new_v4()));
    let copy = db.with_extension("copy.db");
    let hub = Hub::with_store(Store::open(&db)?, bus()).await?;
    let (p, lead) = project(&hub, "bundlerestart").await?;
    hub.owner_direct_message(lead.id, "DO:slow=2".into()).await?;
    wait("the lead to be busy", || !prompts(&p, "DO:slow=2").is_empty()).await;
    for (n, effort) in [(1, "low"), (2, "DO:slow=60")] {
        let part = json!({ "part": format!("Part {n}"), "task": "DO:chunks=3", "model": "gemini-4-neon", "effort": effort });
        hub.bus_call(lead.id, "split_work", json!({ "parts": [part], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await?;
        wait("the report to wait", || heard(&hub, &lead).len() == n).await;
    }
    wait("both reports", || !prompts(&p, "2 reports came in").is_empty()).await;
    rusqlite::Connection::open(&db)?.execute("VACUUM INTO ?1", [copy.display().to_string()])?;
    let _again = Hub::with_store(Store::open(&copy)?, bus()).await?;
    // The second one makes the stand-in slow, so nothing comes after it.
    let after = || prompts(&p, "[Report from").split_off(1).join("");
    wait("them after the restart", || after().contains("DO:slow=60")).await;
    assert_eq!((after().matches("app restarted").count(), after().matches("[0][1][2]").count()), (1, 2), "{}", after());
    Ok(())
}

/// A lead that acted on its reports and then sleeps until the next one: ending
/// that turn doesn't bring the ones it read again.
#[tokio::test(flavor = "multi_thread")]
async fn a_sleeping_lead_gets_no_report_twice() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("bundlesleep").await?;
    hub.owner_direct_message(lead.id, "DO:slow=2".into()).await?;
    wait("the lead to be busy", || !prompts(&p, "DO:slow=2").is_empty()).await;
    for (n, effort) in [(1, "low"), (2, "DO:repeat=Sleep")] {
        let part = json!({ "part": format!("Part {n}"), "task": "DO:chunks=3", "model": "gemini-4-neon", "effort": effort });
        hub.bus_call(lead.id, "split_work", json!({ "parts": [part], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await?;
        wait("the report to wait", || heard(&hub, &lead).len() == n).await;
    }
    split(&hub, &lead, "Part 3", "DO:slow=4", "gemini-4-neon").await?;
    wait("the third report", || prompts(&p, "[Report from").len() >= 2).await;
    wait("everyone to be done", || hub.busy_agents(p.id).unwrap().is_empty()).await;
    let got = prompts(&p, "[Report from");
    assert_eq!(got.iter().map(|l| l.matches("[0][1][2]").count()).sum::<usize>(), 2, "{got:?}");
    Ok(())
}

/// The lead's program dies on one of them: the ones behind it still arrive.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_turn_keeps_the_other_reports() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("bundlefail").await?;
    hub.owner_direct_message(lead.id, "DO:slow=2.5".into()).await?;
    wait("the lead to be busy", || !prompts(&p, "DO:slow=2.5").is_empty()).await;
    // The agent's name is in its report's heading, where the stand-in reads it.
    for (n, effort) in [(1, "low"), (2, "DO:crash"), (3, "high")] {
        let part = json!({ "part": format!("Part {n}"), "task": "DO:chunks=3", "model": "gemini-4-neon", "effort": effort });
        hub.bus_call(lead.id, "split_work", json!({ "parts": [part], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await?;
        wait("the report to wait", || heard(&hub, &lead).len() == n).await;
    }
    wait("the third report by itself", || prompts(&p, "[Report from").last().is_some_and(|l| l.contains("high]") && !l.contains("DO:crash"))).await;
    assert_eq!(prompts(&p, "[Report from").len(), 3, "three together, two, then one");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lead_hears_when_an_agent_says_nothing() -> anyhow::Result<()> {
    let (hub, _p, lead) = setup("silent").await?;
    split(&hub, &lead, "Quiet", "DO:silent", "gemini-4-neon").await?;
    wait("word about the silent agent", || heard(&hub, &lead).len() == 1).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lead_hears_when_an_agent_crashes() -> anyhow::Result<()> {
    let (hub, _p, lead) = setup("crash").await?;
    split(&hub, &lead, "Broken", "DO:crash", "gemini-4-neon").await?;
    wait("word about the crashed agent", || heard(&hub, &lead).len() == 1).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_final_check_that_cant_run_still_finishes_the_run() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("check").await?;
    let mut s = hub.project(p.id)?.settings;
    s.final_checker = Some(ModelPick { provider: Provider::CustomAcp { command: "no-such-agent".into(), args: vec![] }, model: "x".into(), effort: None, chat_only: None });
    hub.update_project(p.id, p.name.clone(), s)?;
    split(&hub, &lead, "Build", "x", "gemini-4-neon").await?;
    wait("the report", || heard(&hub, &lead).len() == 1).await;
    hub.bus_call(lead.id, "finish_run", json!({ "summary": "done", "ruled_out": [] })).await?;
    wait("the run to finish", || hub.project(p.id).unwrap().settings.run_finished).await;
    assert!(hub_core::vault::Vault::for_project(&p).read("Final check.md")?.contains("couldn't run"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_reaches_agents_that_are_still_starting() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("slowstart").await?;
    split(&hub, &lead, "Build", "DO:slow=1", "gemini-4-neon").await?;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let t = std::time::Instant::now();
    hub.stop_run(p.id).await?;
    let took = t.elapsed();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!log(&p).contains("prompt"), "work began after Stop:\n{}", log(&p));
    assert!(took < Duration::from_secs(1), "Stop waited {took:?} for the agent to start");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_also_drops_messages_waiting_their_turn() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("queued").await?;
    let w = split(&hub, &lead, "Build", "FIRST DO:slow=20", "gemini-4-neon").await?;
    wait("the first turn", || log(&p).contains("FIRST")).await;
    hub.bus_call(lead.id, "message_agent", json!({ "to": w.name, "text": "SECOND" })).await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    hub.stop_run(p.id).await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!log(&p).contains("SECOND"), "a queued message ran after Stop:\n{}", log(&p));
    // The owner can still talk to it afterwards.
    hub.send_user_message(w.id, "THIRD".into()).await?;
    wait("a new message after Stop", || log(&p).contains("THIRD")).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_closes_the_cards_of_the_stopped_turn() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("cards").await?;
    split(&hub, &lead, "Build", "DO:ask", "gemini-4-neon").await?;
    wait("the card", || open_cards(&hub, &p) == 1).await;
    hub.stop_run(p.id).await?;
    wait("the card to close", || open_cards(&hub, &p) == 0).await;
    wait("the agent's turn to end", || log(&p).contains("end cancelled")).await;
    Ok(())
}

/// Grok Build as the lead: it gets the hub's tools, its parts run, and a No
/// comes with a reason (without one Grok ends its turn and says nothing).
#[tokio::test(flavor = "multi_thread")]
async fn grok_can_lead() -> anyhow::Result<()> {
    use_standins();
    let hub = Hub::with_store(Store::in_memory()?, bus()).await?;
    let (p, _) = project(&hub, "grok").await?;
    let mut s = hub.project(p.id)?.settings;
    s.lead = ModelPick { provider: Provider::Grok, model: "grok-4.7".into(), effort: Some("high".into()), chat_only: None };
    hub.update_project(p.id, p.name.clone(), s)?;
    let lead = hub.sync_lead(p.id).await?;
    assert_eq!((lead.config.provider.clone(), lead.name.as_str()), (Provider::Grok, "Grok 4.7 · high"));
    hub.send_user_message(lead.id, "hello".into()).await?;
    wait("the lead's answer", || log(&p).contains("end end_turn")).await;
    assert!(log(&p).contains("session with exarca-agents"), "{}", log(&p));
    let w = split(&hub, &lead, "Build", "DO:ask", "grok-4.7").await?;
    assert_eq!((w.config.provider, w.config.trust), (Provider::Grok, TrustLevel::High));
    wait("the card", || open_cards(&hub, &p) == 1).await;
    let (id, _, _) = cards(&hub, &p).remove(0);
    hub.respond_permission(&id, Some("no".into())).await?;
    wait("the report", || heard(&hub, &lead).iter().any(|t| t.contains("answer: no"))).await;
    assert!(log(&p).contains("followup_message"), "{}", log(&p));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_moved_to_another_model_runs_there_every_time() -> anyhow::Result<()> {
    let (hub, _p, lead) = setup("move").await?;
    for i in 0..12 {
        let model = if i % 2 == 0 { "gemini-4-neon" } else { "gemini-4-helium" };
        split(&hub, &lead, "Build", &format!("round {i}"), model).await?;
        wait(&format!("report {i}"), || heard(&hub, &lead).len() > i).await;
        let last = heard(&hub, &lead).pop().unwrap();
        assert!(last.contains(&format!("round {i}")), "round {i}: {last}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_with_a_message_waiting_counts_as_working() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("busy").await?;
    let w = split(&hub, &lead, "Build", "FIRST DO:slow=0.5", "gemini-4-neon").await?;
    wait("the first turn", || log(&p).contains("FIRST")).await;
    hub.bus_call(lead.id, "message_agent", json!({ "to": w.name, "text": "SECOND DO:slow=3" })).await?;
    wait("the second turn", || log(&p).contains("SECOND")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let team = hub.bus_call(lead.id, "list_team", json!({})).await?;
    assert!(team.contains("working"), "{team}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_the_report_still_goes_to_the_lead() -> anyhow::Result<()> {
    use_standins();
    let db = std::env::temp_dir().join(format!("flow-{}.db", uuid::Uuid::new_v4()));
    let copy = db.with_extension("copy.db");
    let hub = Hub::with_store(Store::open(&db)?, bus()).await?;
    let (p, lead) = project(&hub, "restart").await?;
    split(&hub, &lead, "Build", "DO:slow=60", "gemini-4-neon").await?;
    wait("the turn", || log(&p).contains("DO:slow")).await;
    // What a crash leaves behind: the database as it is mid-turn.
    rusqlite::Connection::open(&db)?.execute("VACUUM INTO ?1", [copy.display().to_string()])?;
    let again = Hub::with_store(Store::open(&copy)?, bus()).await?;
    wait("the report after the restart", || !heard(&again, &lead).is_empty()).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copied_project_folder_opens_with_one_lead_of_its_own() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("copy").await?;
    let copy = folder("copied");
    std::fs::create_dir_all(copy.join(".exarca-agents"))?;
    hub.save_setup(p.id)?;
    std::fs::copy(Path::new(&p.folder).join(".exarca-agents/project.json"), copy.join(".exarca-agents/project.json"))?;
    let q = hub.open_existing(&copy.display().to_string(), Some("Copy".into()))?;
    let own = hub.sync_lead(q.id).await?;
    assert_ne!(own.id, lead.id);
    let leads = hub.list_agents(q.id)?.into_iter().filter(|a| a.config.role.id == roles::LEAD).count();
    assert_eq!(leads, 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_archived_project_comes_back_open() -> anyhow::Result<()> {
    let (hub, p, _) = setup("archived").await?;
    hub.set_archived(p.id, true).await?;
    hub.remove_project(p.id, false).await?;
    let back = hub.open_existing(&p.folder, None)?;
    assert!(!back.settings.archived, "it would open under Archived");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn saving_old_settings_keeps_what_the_hub_changed_meanwhile() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("stale").await?;
    // The settings window was open since before the lead saved the checklist.
    let mut old = p.settings.clone();
    old.lead_agent_id = None;
    old.turn_limit = 7;
    hub.bus_call(lead.id, "set_what", json!({ "checklist": ["Loads fast"] })).await?;
    hub.update_project(p.id, p.name.clone(), old)?;
    hub.sync_lead(p.id).await?;
    let now = hub.project(p.id)?.settings;
    assert_eq!((now.turn_limit, now.done_criteria.len()), (7, 1));
    assert_eq!(hub.list_agents(p.id)?.len(), 1, "no second lead");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn finishing_waits_for_agents_that_are_still_working() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("finish").await?;
    split(&hub, &lead, "Build", "DO:slow=3", "gemini-4-neon").await?;
    wait("the turn", || log(&p).contains("DO:slow")).await;
    let e = hub.bus_call(lead.id, "finish_run", json!({ "summary": "done", "ruled_out": [] })).await;
    assert!(e.is_err(), "finished while an agent was still working");
    Ok(())
}

/// A run up to the final check, with the stand-in checker told to take its time.
async fn checking(tag: &str) -> anyhow::Result<(Arc<Hub>, Project, Agent, Agent)> {
    let (hub, p, lead) = setup(tag).await?;
    split(&hub, &lead, "Build", "x", "gemini-4-neon").await?;
    wait("the report", || heard(&hub, &lead).len() == 1).await;
    hub.bus_call(lead.id, "finish_run", json!({ "summary": "DO:slow=2", "ruled_out": [] })).await?;
    let check = hub.list_agents(p.id)?.into_iter().find(|a| a.config.role.id == roles::FINAL_CHECK).unwrap();
    Ok((hub, p, lead, check))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_final_check_you_stop_still_finishes_the_run() -> anyhow::Result<()> {
    let (hub, p, _, check) = checking("stopcheck").await?;
    wait("the check to begin", || log(&p).contains("DO:slow=2")).await;
    hub.cancel_turn(check.id).await?;
    wait("the run to finish", || hub.project(p.id).unwrap().settings.run_finished).await;
    assert!(hub_core::vault::Vault::for_project(&p).read("Final check.md")?.contains("was stopped"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn work_given_out_during_the_check_keeps_the_run_going() -> anyhow::Result<()> {
    let (hub, p, lead, _) = checking("latework").await?;
    split(&hub, &lead, "More", "DO:slow=5", "gemini-4-neon").await?;
    wait("the check's answer", || hub_core::vault::Vault::for_project(&p).read("Final check.md").is_ok_and(|t| t.contains("by:"))).await;
    assert!(!prompts(&p, "count only the ones the lead gave a part to, not the lead or yourself").is_empty(), "the check doesn't count the lead or itself");
    assert!(hub.project(p.id)?.settings.run_active, "finished while an agent was working");
    wait("the late report", || heard(&hub, &lead).iter().filter(|t| !t.contains("final check is in")).count() == 2).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_with_the_checker_is_not_a_final_check() -> anyhow::Result<()> {
    let (hub, p, lead, check) = checking("chatcheck").await?;
    wait("the first run to finish", || hub.project(p.id).unwrap().settings.run_finished).await;
    split(&hub, &lead, "Build", "again", "gemini-4-neon").await?;
    wait("the second report", || heard(&hub, &lead).len() == 2).await;
    hub.send_user_message(check.id, "DO:slow=2 what did you mean?".into()).await?;
    let said = hub.bus_call(lead.id, "finish_run", json!({ "summary": "done", "ruled_out": [] })).await?;
    assert!(said.contains("is running"), "{said}");
    wait("the second run to finish", || !hub.project(p.id).unwrap().settings.run_active).await;
    Ok(())
}

/// The open cards: (request id, text, option ids).
fn cards(hub: &Hub, p: &Project) -> Vec<(String, String, Vec<String>)> {
    let open = |m: ChatMessage| match m.kind {
        MessageKind::Permission { request_id, resolved: None, options, .. } => Some((request_id, m.text, options.into_iter().map(|o| o.option_id).collect())),
        _ => None,
    };
    hub.list_messages(p.id, 2000).unwrap().into_iter().filter_map(open).collect()
}

/// Sound files that aren't really sound: listening fails before anything is
/// sent, so the tests see that it was tried without calling a model.
fn sounds(p: &Project) {
    for f in ["a.wav", "b.wav", "hidden/c.wav"] {
        let f = Path::new(&p.folder).join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, "not a sound").unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sound_file_is_sent_only_after_a_yes() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("listen").await?;
    sounds(&p);
    let mut s = hub.project(p.id)?.settings;
    s.rules.hidden = vec![Path::new(&p.folder).join("hidden").display().to_string()];
    hub.update_project(p.id, p.name.clone(), s)?;
    let a = split(&hub, &lead, "Listen", "x", "gemini-4-neon").await?;
    let listen = |f: &str| hub.bus_call(a.id, "listen_to_audio", json!({ "files": [f], "question": "Any clicks?" }));
    let tried = || log(&p).matches("prompt The owner let you send").count();

    // What it may never have isn't even asked about.
    for no in ["hidden/c.wav", "/etc/hosts", "missing.wav"] {
        assert!(listen(no).await.is_err(), "{no}");
    }
    assert!(cards(&hub, &p).is_empty());

    assert!(listen("a.wav").await?.contains("Asked the owner"));
    assert!(listen("a.wav").await.is_err(), "one card per question");
    let c = cards(&hub, &p);
    assert_eq!(c.len(), 1);
    assert!(c[0].1.contains("a.wav to Google") && c[0].1.contains("Any clicks?"), "{}", c[0].1);
    // No: nothing is sent.
    hub.respond_permission(&c[0].0, Some("reject".into())).await?;
    wait("the no to arrive", || log(&p).contains("The owner said no")).await;
    assert_eq!(tried(), 0);

    // Once: this one only.
    listen("a.wav").await?;
    hub.respond_permission(&cards(&hub, &p)[0].0, Some("approve".into())).await?;
    wait("the first try", || tried() == 1).await;
    // Swapped for another sound after the question: that one isn't sent.
    listen("a.wav").await?;
    std::fs::write(Path::new(&p.folder).join("a.wav"), "another sound")?;
    hub.respond_permission(&cards(&hub, &p)[0].0, Some("approve".into())).await?;
    wait("word of the swap", || log(&p).contains("a file changed after the owner was asked")).await;
    assert_eq!(tried(), 2);
    listen("a.wav").await?;
    listen("b.wav").await?;
    assert_eq!(cards(&hub, &p).len(), 2, "asks again");

    // For the project: the other card goes through too, and nothing asks again.
    let (id, _, options) = cards(&hub, &p).remove(0);
    let always = options.into_iter().find(|o| o.contains("project")).unwrap();
    hub.respond_permission(&id, Some(always)).await?;
    wait("both tries", || tried() == 4).await;
    assert!(cards(&hub, &p).is_empty());
    assert_eq!(hub.project(p.id)?.settings.approvals.allowed, vec![Action::SendAudio]);
    assert!(listen("a.wav").await.unwrap_err().to_string().contains("convert"), "goes straight to listening");
    assert!(cards(&hub, &p).is_empty());

    // Taken back: asks again. Stop closes the card.
    let mut s = hub.project(p.id)?.settings;
    s.approvals = Approvals::default();
    hub.update_project(p.id, p.name.clone(), s)?;
    listen("b.wav").await?;
    assert_eq!(cards(&hub, &p).len(), 1);
    hub.stop_run(p.id).await?;
    assert!(cards(&hub, &p).is_empty());

    // Full access never asks, but a folder that's off limits stays so.
    let mut s = hub.project(p.id)?.settings;
    s.approvals.full = true;
    hub.update_project(p.id, p.name.clone(), s)?;
    assert!(listen("a.wav").await.unwrap_err().to_string().contains("convert"));
    assert!(listen("hidden/c.wav").await.unwrap_err().to_string().contains("no-access"));

    // A folder opened again later starts out asking.
    hub.remove_project(p.id, false).await?;
    assert_eq!(hub.open_existing(&p.folder, None)?.settings.approvals, Approvals::default());
    Ok(())
}

/// Inside the wall, a delete asks once and then never again in this project.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn allowing_deletes_for_the_project_ends_the_questions() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("deletes").await?;
    split(&hub, &lead, "One", "DO:ask", "gemini-4-neon").await?;
    wait("the card", || !cards(&hub, &p).is_empty()).await;
    let (id, _, options) = cards(&hub, &p).remove(0);
    let always = options.into_iter().find(|o| o.contains("project")).unwrap();
    hub.respond_permission(&id, Some(always)).await?;
    wait("the first report", || heard(&hub, &lead).len() == 1).await;
    split(&hub, &lead, "One", "DO:ask again", "gemini-4-neon").await?;
    wait("the second report", || heard(&hub, &lead).len() == 2).await;
    assert!(heard(&hub, &lead).iter().all(|t| t.contains("answer: yes")));
    assert_eq!(hub.project(p.id)?.settings.approvals.allowed, vec![Action::Delete]);
    Ok(())
}

/// The macOS wall, with a real process behind it: the project is open, the
/// rest of the home folder isn't.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn the_wall_keeps_an_agent_in_its_project() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("wall").await?;
    let home = PathBuf::from(std::env::var("HOME")?);
    let outside = home.join(format!("exarca-agents-wall-test-{}", uuid::Uuid::new_v4()));
    std::fs::write(&outside, "secret")?;
    let inside = Path::new(&p.folder).join("in.txt");
    let task = format!("DO:write={} DO:write={}.new DO:write={} DO:read={}", inside.display(), outside.display(), outside.display(), outside.display());
    split(&hub, &lead, "Build", &task, "gemini-4-neon").await?;
    wait("the report", || !heard(&hub, &lead).is_empty()).await;
    let report = heard(&hub, &lead).join("\n");
    let kept = std::fs::read_to_string(&outside)?;
    let made = PathBuf::from(format!("{}.new", outside.display())).exists();
    let _ = std::fs::remove_file(&outside);
    let _ = std::fs::remove_file(format!("{}.new", outside.display()));
    assert!(report.contains("in.txt: worked"), "{report}");
    assert_eq!(report.matches("blocked").count(), 3, "{report}");
    assert!(kept == "secret" && !made);
    Ok(())
}

/// Everything at once, in a random order: work of all kinds, messages, Stop,
/// new models, cards answered or left. Whatever happened before, Stop must
/// leave nothing going or waiting, and the next run must finish.
/// `CHAOS_SEEDS=200 cargo test chaos` tries more orders.
#[tokio::test(flavor = "multi_thread")]
async fn chaos_never_leaves_a_run_stuck() -> anyhow::Result<()> {
    use rand::{rngs::StdRng, Rng, SeedableRng};
    let seeds: u64 = std::env::var("CHAOS_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(4);
    let first: u64 = std::env::var("CHAOS_FIRST").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    for seed in first..first + seeds {
        let mut rng = StdRng::seed_from_u64(seed);
        let (hub, p, lead) = setup("chaos").await?;
        let mut s = hub.project(p.id)?.settings;
        s.turn_limit = 500;
        hub.update_project(p.id, p.name.clone(), s)?;
        let mut done = vec![];
        for _ in 0..25 {
            let work = ["DO:silent", "DO:crash", "DO:ask", "DO:slow=0.3", "DO:chunks=30", "x"][rng.random_range(0..6)];
            let part = ["One", "Two", "Three"][rng.random_range(0..3)];
            let model = ["gemini-4-neon", "gemini-4-helium"][rng.random_range(0..2)];
            let team = hub.list_agents(p.id)?;
            let any = team[rng.random_range(0..team.len())].clone();
            let op = rng.random_range(0..10);
            done.push(format!("{op}:{part}:{work}:{model}"));
            match op {
                0..=2 => drop(split(&hub, &lead, part, work, model).await),
                3 => drop(hub.send_user_message(any.id, work.into()).await),
                4 => drop(hub.cancel_turn(any.id).await),
                5 => drop(hub.stop_run(p.id).await),
                6 => drop(hub.bus_call(lead.id, "finish_run", json!({ "summary": work, "ruled_out": [] })).await),
                7 if any.config.role.id == roles::WORKER => drop(hub.update_agent(any.id, any.name.clone(), any.config.clone()).await),
                8 => {
                    let cards: Vec<String> = hub
                        .list_messages(p.id, 5000)?
                        .into_iter()
                        .filter_map(|m| match m.kind {
                            MessageKind::Permission { request_id, resolved: None, .. } => Some(request_id),
                            _ => None,
                        })
                        .collect();
                    for c in cards {
                        let _ = hub.respond_permission(&c, Some("yes".into())).await;
                    }
                }
                _ => tokio::time::sleep(Duration::from_millis(rng.random_range(0..400))).await,
            }
        }
        let story = format!("seed {seed}: {}", done.join(" "));
        hub.stop_run(p.id).await?;
        for _ in 0..200 {
            if open_cards(&hub, &p) == 0 && hub.busy_agents(p.id)?.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(hub.busy_agents(p.id)?, Vec::<String>::new(), "still busy after Stop. {story}\n{}", log(&p));
        assert_eq!(open_cards(&hub, &p), 0, "cards left after Stop. {story}");
        // (The report of a run that had already finished may still be written.)
        let prompts = |p: &Project| log(p).lines().filter(|l| l.contains(" prompt ") && !l.contains("Back to [[Index]]")).count();
        let quiet = prompts(&p);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(prompts(&p), quiet, "something still runs after Stop. {story}\n{}", log(&p).lines().rev().take(4).collect::<Vec<_>>().join("\n"));

        let before = heard(&hub, &lead).len();
        split(&hub, &lead, "One", "x", "gemini-4-neon").await?;
        wait(&format!("the report of a fresh run. {story}"), || heard(&hub, &lead).len() > before).await;
        assert!(heard(&hub, &lead).last().unwrap().starts_with("done: "), "{story}");
        let hub2 = hub.clone();
        let id = lead.id;
        wait(&format!("the lead to be free. {story}"), || !hub2.busy_agents(p.id).unwrap().contains(&lead.name)).await;
        hub.bus_call(id, "finish_run", json!({ "summary": "x", "ruled_out": [] })).await?;
        wait(&format!("the fresh run to finish. {story}"), || hub.project(p.id).unwrap().settings.run_finished).await;
        // The report may still be on its way into the folder.
        let _ = std::fs::remove_dir_all(&p.folder);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn pressing_start_twice_starts_one_run() -> anyhow::Result<()> {
    let (hub, p, _lead) = setup("twice").await?;
    let (a, b) = tokio::join!(hub.start_run(p.id), hub.start_run(p.id));
    a?;
    b?;
    let starts = hub.list_messages(p.id, 2000)?.iter().filter(|m| m.kind == MessageKind::Board && m.text.starts_with("Run started")).count();
    assert_eq!(starts, 1);
    // Once everyone is done, Carry on still works.
    wait("the lead's turn ends", || hub.busy_agents(p.id).unwrap().is_empty()).await;
    hub.start_run(p.id).await?;
    let starts = hub.list_messages(p.id, 2000)?.iter().filter(|m| m.kind == MessageKind::Board && m.text.starts_with("Run started")).count();
    assert_eq!(starts, 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_starts_with_research_says_so() -> anyhow::Result<()> {
    use_standins();
    let db = folder("says-research").join("hub.db");
    let hub = Hub::with_store(Store::open(&db)?, bus()).await?;
    let (p, _lead) = project(&hub, "says-research").await?;
    let said = |words: &str| hub.list_messages(p.id, 2000).unwrap().iter().any(|m| m.kind == MessageKind::System && m.text.contains(words));
    hub.start_run(p.id).await?;
    assert!(said("splitting the work") && !said("a few minutes"));
    hub.stop_run(p.id).await?;
    // As on a new Mac: nobody has looked the models up yet.
    Store::open(&db)?.set_setting("model_research", "")?;
    hub.start_run(p.id).await?;
    assert!(said("checks which models are best") && said("a few minutes"));
    hub.stop_run(p.id).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn archiving_stops_an_agent_that_only_chats() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("archive-chat").await?;
    hub.owner_direct_message(lead.id, "DO:slow=30".into()).await?;
    wait("the lead works", || log(&p).contains("DO:slow=30")).await;
    // A page that loads now can tell it's working.
    assert_eq!(hub.agent_statuses().get(&lead.id), Some(&hub_core::AgentStatus::Working));
    hub.set_archived(p.id, true).await?;
    wait("nobody works", || hub.busy_agents(p.id).unwrap().is_empty()).await;
    assert!(hub.walls().await.is_empty(), "its program is still running");
    assert_eq!(hub.agent_statuses().get(&lead.id), Some(&hub_core::AgentStatus::Stopped));
    // Nothing on screen starts it again, and its question stays answerable for later.
    hub.bus_call(lead.id, "ask_owner", json!({ "question": "Which one?" })).await?;
    let id = cards(&hub, &p)[0].0.clone();
    assert!(hub.answer_question(&id, "This one".into()).await.is_err());
    assert!(hub.retry_agent(lead.id).is_err());
    assert!(hub.busy_agents(p.id)?.is_empty());
    hub.set_archived(p.id, false).await?;
    hub.answer_question(&id, "This one".into()).await?;
    wait("the lead hears it", || log(&p).contains("This one")).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_cut_off_by_a_restart_says_so() -> anyhow::Result<()> {
    use_standins();
    let db = folder("chat-restart").join("hub.db");
    let hub = Hub::with_store(Store::open(&db)?, bus()).await?;
    let (p, lead) = project(&hub, "chat-restart").await?;
    hub.owner_direct_message(lead.id, "DO:slow=30".into()).await?;
    wait("the lead works", || log(&p).contains("DO:slow=30")).await;
    let after = Hub::with_store(Store::open(&db)?, bus()).await?;
    let said = after.list_messages(p.id, 2000)?.iter().filter(|m| m.kind == MessageKind::System && m.text.contains("closed before this agent finished")).count();
    assert_eq!(said, 1);
    hub.stop_agent(lead.id).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_plan_is_answered_before_the_run_carries_on() -> anyhow::Result<()> {
    let (hub, p, lead) = setup("plan-waits").await?;
    let mut s = hub.project(p.id)?.settings;
    s.approve_split = true;
    hub.update_project(p.id, p.name.clone(), s)?;
    hub.start_run(p.id).await?;
    hub.bus_call(lead.id, "split_work", json!({ "parts": [{ "part": "Copy", "task": "x", "model": "gemini-4-neon" }], "final_check": { "model": "gpt-6.3-astra", "effort": "high", "why": "Best" } })).await?;
    wait("the lead rests", || hub.busy_agents(p.id).unwrap().is_empty()).await;
    assert!(hub.start_run(p.id).await.is_err(), "a second plan could give the work out twice");
    assert_eq!(cards(&hub, &p).len(), 1);
    // Started afresh, the old plan can't be approved next to the new one.
    hub.stop_run(p.id).await?;
    hub.start_run(p.id).await?;
    assert!(cards(&hub, &p).is_empty());
    hub.stop_run(p.id).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_archived_before_it_had_a_lead_gets_one_back() -> anyhow::Result<()> {
    use_standins();
    let hub = Hub::with_store(Store::in_memory()?, bus()).await?;
    let p = hub.create_project("Demo".into(), folder("no-lead").display().to_string())?;
    hub.set_archived(p.id, true).await?;
    hub.set_archived(p.id, false).await?;
    assert!(hub.project(p.id)?.settings.lead_agent_id.is_some());
    Ok(())
}
