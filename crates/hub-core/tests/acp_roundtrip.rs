//! Drives a fake ACP agent end to end: start a session, send a message, and
//! see the streamed reply arrive as a hub event.

use hub_core::model::*;
use hub_core::store::Store;
use hub_core::{roles, Hub, HubEvent};
use std::time::Duration;

#[tokio::test]
async fn acp_agent_replies_stream_into_chat() -> anyhow::Result<()> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_acp_agent.py");
    let hub = Hub::with_store(Store::in_memory()?, None).await?;
    let p = hub.create_project("Demo".into(), { let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()); std::fs::create_dir_all(&d)?; d.display().to_string() })?;
    let a = hub.create_agent(
        p.id,
        "Echo".into(),
        AgentConfig {
            provider: Provider::CustomAcp { command: "python3".into(), args: vec![script.into()] },
            model: None,
            effort: None,
            chat_only: false,
            role: roles::presets()[1].clone(),
            trust: TrustLevel::High,
            can_message_team: false,
            part: None,
            why: None,
            standing_rules: vec![],
        },
    )?;
    let mut events = hub.subscribe();
    hub.send_user_message(a.id, "hello there".into()).await?;

    let found = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(HubEvent::Message { message }) = events.recv().await {
                if message.kind == MessageKind::Agent && message.text == "echo: hello there" {
                    return true;
                }
            }
        }
    })
    .await?;
    assert!(found);
    assert!(hub.list_messages(p.id, 100)?.iter().any(|m| m.text == "echo: hello there"));

    // Usage: the context update and the turn's tokens are recorded.
    let usage = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(HubEvent::Usage { usage }) = events.recv().await {
                if usage.turns == 1 {
                    return usage;
                }
            }
        }
    })
    .await?;
    assert_eq!((usage.input_tokens, usage.output_tokens), (120, 30));
    assert_eq!((usage.context_used, usage.context_size), (Some(5300), Some(200000)));
    assert!((usage.cost - 0.01).abs() < 1e-9);
    assert_eq!(hub.list_usage(p.id)?.len(), 1);
    Ok(())
}

/// Closing the wall again reaches agents that are already running outside it.
#[tokio::test]
async fn closing_the_wall_stops_agents_outside_it() -> anyhow::Result<()> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_acp_agent.py");
    let hub = Hub::with_store(Store::in_memory()?, None).await?;
    let d = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&d)?;
    let p = hub.create_project("Demo".into(), std::fs::canonicalize(&d)?.display().to_string())?;
    let set = |open: bool, own: bool| {
        let mut s = hub.project(p.id)?.settings;
        s.sandbox = !open;
        s.rules.free_agents_read_only = !own;
        hub.update_project(p.id, p.name.clone(), s)
    };
    set(true, true)?;
    let a = hub.create_agent(
        p.id,
        String::new(),
        AgentConfig {
            provider: Provider::CustomAcp { command: "python3".into(), args: vec![script.into()] },
            model: None,
            effort: None,
            chat_only: false,
            role: roles::presets()[1].clone(),
            trust: TrustLevel::High,
            can_message_team: false,
            part: None,
            why: None,
            standing_rules: vec![],
        },
    )?;
    let said = |text: &str| hub.list_messages(p.id, 100).map(|ms| ms.iter().filter(|m| m.text.starts_with(text)).count());
    let wait = |text: &'static str, n: usize| {
        let said = &said;
        async move {
            for _ in 0..200 {
                if said(text)? >= n {
                    return anyhow::Ok(());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            anyhow::bail!("never said {text:?} {n} times")
        }
    };
    hub.send_user_message(a.id, "one".into()).await?;
    wait("echo: one", 1).await?;
    // Still open: nothing to stop.
    hub.enforce_wall(p.id).await;
    assert_eq!(said("Stopped: agents can only use this project")?, 0);
    set(false, true)?;
    hub.enforce_wall(p.id).await;
    assert_eq!(said("Stopped: agents can only use this project")?, 1);
    // Its next message starts it afresh, and that one stays.
    hub.send_user_message(a.id, "two".into()).await?;
    wait("echo: two", 1).await?;
    assert_eq!(said("Session started")?, 2);
    hub.enforce_wall(p.id).await;
    assert_eq!(said("Stopped: agents can only use this project")?, 1);
    Ok(())
}
