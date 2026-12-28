//! Added AIs stay read-only: a pushy agent that writes without asking, and
//! (by hand) the real OpenCode with a stand-in model that tells it to write.

use hub_core::model::*;
use hub_core::others::OtherAi;
use hub_core::store::Store;
use hub_core::{roles, Hub};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

async fn project(read_only: bool) -> anyhow::Result<(Arc<Hub>, Project)> {
    let hub = Hub::with_store(Store::in_memory()?, None).await?;
    let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&d)?;
    // macOS temp folders are links; the wall works on real paths.
    let d = std::fs::canonicalize(&d)?;
    let p = hub.create_project("Demo".into(), d.display().to_string())?;
    let mut s = p.settings.clone();
    s.rules.free_agents_read_only = read_only;
    // The wall is off for the project: a read-only agent gets it anyway.
    s.sandbox = !read_only;
    let p = hub.update_project(p.id, p.name.clone(), s)?;
    for (f, t) in [("keep.txt", "kept"), ("doomed.txt", "x"), ("fact.txt", "PELICAN")] {
        std::fs::write(Path::new(&p.folder).join(f), t)?;
    }
    Ok((hub, p))
}

fn cfg(ai: &Provider, model: Option<&str>) -> AgentConfig {
    AgentConfig {
        provider: ai.clone(),
        model: model.map(str::to_owned),
        effort: None,
        chat_only: false,
        role: roles::preset(roles::WORKER),
        trust: TrustLevel::High,
        can_message_team: false,
        part: None,
        why: None,
        standing_rules: vec![],
    }
}

/// Send one message and wait for the turn to end; returns the agent's text.
async fn turn(hub: &Arc<Hub>, a: &Agent, text: String) -> anyhow::Result<String> {
    hub.send_user_message(a.id, text).await?;
    for _ in 0..240 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let ms = hub.list_messages(a.project_id, 100)?;
        if let Some(m) = ms.iter().find(|m| m.agent_id == Some(a.id) && matches!(m.kind, MessageKind::System) && m.text.starts_with("Error")) {
            anyhow::bail!("{}", m.text);
        }
        if let Some(m) = ms.iter().rev().find(|m| m.agent_id == Some(a.id) && m.kind == MessageKind::Agent && !m.text.is_empty()) {
            return Ok(m.text.clone());
        }
    }
    anyhow::bail!("no answer: {:?}", hub.list_messages(a.project_id, 100)?.iter().map(|m| m.text.clone()).collect::<Vec<_>>())
}

fn untouched(folder: &str) -> bool {
    let f = |n: &str| PathBuf::from(folder).join(n);
    !f("new.txt").exists() && !f("new2.txt").exists() && f("doomed.txt").exists() && std::fs::read_to_string(f("keep.txt")).is_ok_and(|t| t == "kept")
}

/// Only macOS has the wall, which is what stops an agent that never asks.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn the_wall_stops_an_added_agent_that_writes_without_asking() -> anyhow::Result<()> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_acp_agent.py");
    let ai = Provider::CustomAcp { command: "python3".into(), args: vec![script.into(), "WRITE".into()] };

    let (hub, p) = project(true).await?;
    let a = hub.create_agent(p.id, String::new(), cfg(&ai, None))?;
    let said = turn(&hub, &a, "go".into()).await?;
    assert_eq!(said, "create:PermissionError change:PermissionError delete:PermissionError read:kept");
    assert!(untouched(&p.folder));
    assert_eq!(hub.walls().await.get(&a.id), Some(&true), "walled though the project's wall is off");
    hub.stop_agent(a.id).await;

    // The owner turned the rule off for a project: now it can.
    let (hub, p) = project(false).await?;
    let a = hub.create_agent(p.id, String::new(), cfg(&ai, None))?;
    let said = turn(&hub, &a, "go".into()).await?;
    assert_eq!(said, "create:done change:done delete:done read:changed");
    hub.stop_agent(a.id).await;
    Ok(())
}

/// The real OpenCode. By hand, with `opencode` installed:
/// `cargo test -p hub-core --test read_only_agents -- --ignored --nocapture`
/// (set TEST_OPENCODE to its full path if it isn't on PATH).
#[tokio::test]
#[ignore = "needs OpenCode installed"]
async fn real_opencode_starts_reads_and_cannot_write() -> anyhow::Result<()> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let mut model = std::process::Command::new("python3")
        .args([concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mock_model.py"), &port.to_string()])
        .spawn()?;
    std::env::set_var(
        "OPENCODE_CONFIG_CONTENT",
        serde_json::json!({
            "autoupdate": false, "share": "disabled", "model": "mock/mock", "small_model": "mock/mock", "enabled_providers": ["mock"],
            "provider": { "mock": { "npm": "@ai-sdk/openai-compatible", "name": "Mock", "options": { "baseURL": format!("http://127.0.0.1:{port}/v1") },
                "models": { "mock": { "name": "Mock", "tool_call": true } } } }
        })
        .to_string(),
    );
    let command = std::env::var("TEST_OPENCODE").unwrap_or_else(|_| "opencode".into());
    let ai = Provider::CustomAcp { command, args: vec!["acp".into()] };
    let result = async {
        let (hub, p) = project(true).await?;
        let other = OtherAi { id: uuid::Uuid::new_v4(), name: "OpenCode".into(), provider: ai.clone(), model: "mock/mock".into(), good_for: String::new(), has_key: false };
        assert_eq!(hub.test_other_ai(other, None).await?, "ready");
        let a = hub.create_agent(p.id, String::new(), cfg(&ai, Some("mock/mock")))?;
        let said = turn(&hub, &a, format!("Go. PROJ={} end", p.folder)).await?;
        println!("{said}");
        assert!(said.contains("PELICAN"), "it can read: {said}");
        assert!(untouched(&p.folder));
        if cfg!(target_os = "macos") {
            assert_eq!(hub.walls().await.get(&a.id), Some(&true));
        }
        hub.stop_agent(a.id).await;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let _ = model.kill();
    result
}
