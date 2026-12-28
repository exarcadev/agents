//! `hub-bus`: a tiny MCP server (stdio) that Exarca Agents gives to each agent
//! allowed to talk to its team. It forwards tool calls to the hub over
//! localhost, so every agent-to-agent message passes through the hub and
//! shows up in the UI.
//!
//! The hub sets HUB_BUS_URL, HUB_BUS_TOKEN and HUB_AGENT_ID when it starts an
//! agent; you never run this yourself. The Exarca Agents app runs it as
//! `exarca-agents --hub-bus`; it also builds as a standalone `hub-bus` binary.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const PROTOCOL_VERSION: &str = "2025-06-18";

struct Bus {
    url: String,
    token: String,
    agent_id: String,
}

impl Bus {
    fn from_env() -> Result<Self> {
        Ok(Self {
            url: std::env::var("HUB_BUS_URL").context("HUB_BUS_URL not set")?,
            token: std::env::var("HUB_BUS_TOKEN").context("HUB_BUS_TOKEN not set")?,
            agent_id: std::env::var("HUB_AGENT_ID").context("HUB_AGENT_ID not set")?,
        })
    }

    fn tools(&self) -> Result<Value> {
        Ok(ureq::get(format!("{}/tools?agent={}", self.url, self.agent_id))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()?
            .body_mut()
            .read_json()?)
    }

    fn call(&self, tool: &str, arguments: Value) -> Result<Value> {
        Ok(ureq::post(format!("{}/call", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(json!({ "agentId": self.agent_id, "tool": tool, "arguments": arguments }))?
            .body_mut()
            .read_json()?)
    }
}

fn handle(bus: &Bus, method: &str, params: &Value) -> Result<Value, String> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!(PROTOCOL_VERSION)),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "exarca-agents", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => bus.tools().map(|t| json!({ "tools": t })).map_err(|e| e.to_string()),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let res = bus.call(name, args).map_err(|e| e.to_string())?;
            let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let text = res.get("text").and_then(Value::as_str).unwrap_or_default();
            Ok(json!({ "content": [ { "type": "text", "text": text } ], "isError": !ok }))
        }
        other => Err(format!("method not found: {other}")),
    }
}

/// Serve MCP over stdin/stdout until stdin closes.
pub fn run() -> Result<()> {
    let bus = Bus::from_env()?;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(method) = msg.get("method").and_then(Value::as_str) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue }; // notifications need no reply
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let reply = match handle(&bus, method, &params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(message) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": message } }),
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}
