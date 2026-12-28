//! Runs the real `hub-bus` binary against a live hub: the lead sees its
//! tools, splits the work over MCP, and the part lands in the new agent's
//! chat. An agent on a part sees only its own, smaller set of tools.

use hub_core::model::*;
use hub_core::store::Store;
use hub_core::{roles, Hub, HubEvent};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

fn cfg(role: &str) -> AgentConfig {
    AgentConfig {
        provider: Provider::CustomAcp { command: "true".into(), args: vec![] },
        model: None,
        effort: None,
        chat_only: false,
        role: roles::preset(role),
        trust: TrustLevel::High,
        can_message_team: true,
        part: None,
        why: None,
        standing_rules: vec![],
    }
}

fn run(bin: &str, url: &str, token: &str, agent: String, calls: Vec<Value>) -> anyhow::Result<Vec<Value>> {
    let mut child = Command::new(bin)
        .env("HUB_BUS_URL", url)
        .env("HUB_BUS_TOKEN", token)
        .env("HUB_AGENT_ID", agent)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    for m in calls {
        writeln!(stdin, "{m}")?;
    }
    drop(stdin);
    let out = BufReader::new(child.stdout.take().unwrap());
    Ok(out.lines().map(|l| serde_json::from_str(&l.unwrap()).unwrap()).collect())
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

#[tokio::test(flavor = "multi_thread")]
async fn the_lead_splits_work_through_mcp() -> anyhow::Result<()> {
    let bin = env!("CARGO_BIN_EXE_hub-bus");
    let hub = Hub::with_store(Store::in_memory()?, Some((bin.into(), vec![]))).await?;
    let (url, token) = hub.bus_info().expect("bus running");
    let p = hub.create_project("Demo".into(), { let d = std::env::temp_dir().join(format!("hub-bus-test-{}", std::process::id())); std::fs::create_dir_all(&d)?; d.display().to_string() })?;
    // Start the split straight away (by default it waits for the owner's OK).
    let mut st = p.settings.clone();
    st.approve_split = false;
    // The stand-in agents are added ones, which are read-only by default.
    st.rules.free_agents_read_only = false;
    hub.update_project(p.id, p.name.clone(), st)?;
    let lead = hub.create_agent(p.id, "Lead".into(), cfg(roles::LEAD))?;
    let worker = hub.create_agent(p.id, "Helper".into(), cfg(roles::WORKER))?;
    hub.save_research("Lead", &research())?;
    let mut events = hub.subscribe();

    let (u, t, id) = (url.clone(), token.clone(), lead.id.to_string());
    let replies = tokio::task::spawn_blocking(move || {
        run(bin, &u, &t, id, vec![
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"split_work","arguments":{"parts":[
                {"part":"Review","task":"please review","provider":"codex","model":"gpt-6.3-astra","why":"best reviewer"}
            ],"final_check":{"model":"gpt-6.3-astra", "effort": "high", "why": "Best"}}}}),
        ])
    })
    .await??;
    assert_eq!(replies.len(), 3);
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 15);
    assert!(replies[2]["result"]["content"][0]["text"].as_str().unwrap().contains("Started"), "{}", replies[2]);
    let mut got = false;
    while let Ok(Ok(e)) = tokio::time::timeout(std::time::Duration::from_secs(2), events.recv()).await {
        if let HubEvent::Message { message } = e {
            if message.text.contains("please review") {
                got = true;
                break;
            }
        }
    }
    assert!(got, "the part reached its agent");

    let id = worker.id.to_string();
    let replies = tokio::task::spawn_blocking(move || {
        run(bin, &url, &token, id, vec![
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        ])
    })
    .await??;
    let names: Vec<&str> = replies[1]["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(!names.contains(&"message_agent") && !names.contains(&"split_work") && names.contains(&"read_vault"), "{names:?}");
    Ok(())
}
