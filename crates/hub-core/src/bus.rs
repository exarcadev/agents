//! The team bus: a small local HTTP endpoint that the `hub-bus` MCP server
//! forwards tool calls to. Every agent gets the `hub-bus` MCP server, so the
//! lead's split, its messages and every report go through the hub and show
//! up in the UI instead of in hidden terminals. Each role sees only its tools.

use anyhow::Result;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

use crate::hub::Hub;

#[derive(Debug, Clone)]
pub struct BusInfo {
    pub url: String,
    pub token: String,
}

/// Tools only the lead gets. Agents report to the lead in their reply, so
/// they never message anyone, split work or ask the owner.
const LEAD_ONLY: [&str; 9] = ["owner_ai_choices", "app_guide", "list_team", "split_work", "message_agent", "set_what", "ask_owner", "finish_run", "save_model_research"];
/// What the final check may use: it only reads.
const CHECK_TOOLS: [&str; 1] = ["read_vault"];

/// Whether an agent in this role may call this tool.
pub fn allowed(role: &str, tool: &str) -> bool {
    match role {
        crate::roles::LEAD => true,
        crate::roles::FINAL_CHECK => CHECK_TOOLS.contains(&tool),
        _ => !LEAD_ONLY.contains(&tool),
    }
}

/// The tools an agent in this role sees.
pub fn tools_for(role: &str) -> Value {
    let all = tool_definitions();
    Value::Array(all.as_array().cloned().unwrap_or_default().into_iter().filter(|t| t["name"].as_str().is_some_and(|n| allowed(role, n))).collect())
}

/// MCP tool definitions the `hub-bus` server advertises.
pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "set_what",
            "description": "Lead only. Save what the owner wants, once it's clear from your chat: the What (a few plain sentences in the owner's terms) and a success checklist (3 to 7 concrete, checkable items). If the owner limits which AIs may be used, say so in the What. It shows in the What card at the top of the lead's column and in Index.md. Call it again when the owner changes their mind.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "what": { "type": "string" },
                    "checklist": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "split_work",
            "description": "Lead only. Split the work into separate parts and start them: each part gets its own agent (and its own column for the owner) on the model you pick, from any provider. Pick the model with the best current scores for that kind of work from the Model scores note, and give a why that cites them. Parts run at the same time, so only give a part now if it doesn't need another part's result. A part with the same title as an earlier one goes back to that part's agent. Each agent's report comes back to you. Starts the run if it isn't going.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "parts": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "part": { "type": "string", "description": "Short title, like Research competitors" },
                                "task": { "type": "string", "description": "What to do, what done looks like, and where to put the result (output/ for deliverables)" },
                                "provider": { "type": "string", "enum": ["claude", "codex", "antigravity", "grok", "added"], "description": "Which of the owner's plans runs it: claude (Claude Code), codex (ChatGPT), antigravity (Gemini and others) or grok (Grok Build). Or added: another AI the owner added, by its name" },
                                "model": { "type": "string", "description": "Model id as in Model scores, like gemini-4-hydrogen. For provider added: the added AI's name" },
                                "effort": { "type": "string", "description": "low, medium, high or xhigh; leave out for the model's default" },
                                "why": { "type": "string", "description": "Why this model fits this part, citing scores (for example: highest Terminal-Bench of the models we can use)" }
                            },
                            "required": ["part", "task", "model"]
                        }
                    },
                    "final_check": {
                        "type": "object",
                        "description": "Who checks the finished work against the What. Pick the best of the owner's models for checking this kind of work, going by the current scores: a strong one that thinks hard, from any provider, also your own. Not a light or low-effort model to save time. Needed with the first plan; later, leave it out to keep that one. If the owner chose one themselves, theirs is used",
                        "properties": {
                            "provider": { "type": "string", "enum": ["claude", "codex", "antigravity", "grok"] },
                            "model": { "type": "string", "description": "Model id as in Model scores" },
                            "effort": { "type": "string", "description": "high or more, unless the work is tiny" },
                            "why": { "type": "string", "description": "Why it's the best for this check, citing scores" }
                        },
                        "required": ["model", "effort", "why"]
                    }
                },
                "required": ["parts"]
            }
        },
        {
            "name": "save_model_research",
            "description": "Lead only. Save your benchmark research; split_work is refused until it's current. Give every score you used with its date and link, from at least 5 different sites on the list in your brief, plus a text that says which of the owner's models is best at each kind of work (and the best cheaper or faster one). It goes in every project's vault as Model research.md and is reused until it's a week old or a new model comes out, so other leads don't research again.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Markdown: a short table by kind of work with the reasons, and where the sites disagree" },
                    "scores": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "model": { "type": "string", "description": "Full name with version, like Gemini 4 Neon" },
                                "benchmark": { "type": "string" },
                                "score": { "type": "string", "description": "As the page gives it, like 62.1% or 1487" },
                                "date": { "type": "string", "description": "YYYY-MM-DD: the date the page gives for it, or the day you read it" },
                                "url": { "type": "string", "description": "The https:// page the number is on" }
                            },
                            "required": ["model", "benchmark", "score", "date", "url"]
                        }
                    },
                    "skipped_sites": {
                        "type": "array",
                        "description": "Listed sites that were down or had none of these models, one site per entry",
                        "items": {
                            "type": "object",
                            "properties": { "site": { "type": "string" }, "reason": { "type": "string" } },
                            "required": ["site", "reason"]
                        }
                    },
                    "models_without_scores": { "type": "array", "items": { "type": "string" }, "description": "The owner's models no site has a score for: one model per entry, spelled as in your brief" }
                },
                "required": ["text", "scores"]
            }
        },
        {
            "name": "message_agent",
            "description": "Lead only. Send a follow-up to one of your agents (by name or part title): a correction, or what it needs from another part's result. Its report comes back to you as a new message once your turn is over.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "to": { "type": "string", "description": "The agent's name or part, as list_team shows it" },
                    "text": { "type": "string" }
                },
                "required": ["to", "text"]
            }
        },
        {
            "name": "list_team",
            "description": "Lead only. Your agents, each with its part, provider and whether it's working. Not for waiting: reports only reach you once your turn is over.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ask_owner",
            "description": "Lead only. Ask the owner something only they can answer (goals, money, taste, risk) while the run is going; it shows as a card. Routine how-to choices are yours. Before the run, just ask in your chat.",
            "inputSchema": {
                "type": "object",
                "properties": { "question": { "type": "string" } },
                "required": ["question"]
            }
        },
        {
            "name": "finish_run",
            "description": "Lead only. Call when every success checklist item is met. A final check, on the model you chose for it in split_work (your own if you split nothing), reads the work against the What and flags issues for the owner; it doesn't send work back. Then the project report is written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "summary": { "type": "string", "description": "What was made and where, in a few lines" },
                    "ruled_out": { "type": "array", "items": { "type": "string", "enum": ["claude", "codex", "antigravity", "grok"] }, "description": "The AIs the owner told you not to use for this work, so the final check doesn't use them either. If they said to use only some, give the others. [] if they set no limit. What owner_ai_choices saved stays" }
                },
                "required": ["summary", "ruled_out"]
            }
        },
        {
            "name": "owner_ai_choices",
            "description": "Lead only. Save what the owner told you about which AIs may be used: AIs they ruled out, another model for the final check, or another model to write the project report. Call it as soon as they say so, before split_work. Only for what the owner said themselves, never your own idea or another agent's. Without it the final check uses the model in your plan and you, the lead's model, write the report.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ruled_out": { "type": "array", "items": { "type": "string", "enum": ["claude", "codex", "antigravity", "grok"] }, "description": "Every AI the owner doesn't want used. If they said to use only some, give the others. [] when they lift it" },
                    "final_check": { "type": "string", "description": "Model id for the final check, as in Model scores; default goes back to the usual" },
                    "report": { "type": "string", "description": "Model id that writes the project report; default goes back to the lead's model" },
                    "effort": { "type": "string", "description": "Optional, for the models given here: low, medium, high or xhigh" }
                }
            }
        },
        {
            "name": "app_guide",
            "description": "Lead only. How this app works (its buttons, cards, settings, safety, notes, results) and how the project stands right now. Call it only when the owner asks about the app itself: what something means, why something is waiting, what to press. Then just answer in your chat. It never starts or changes a run, and your work doesn't need it.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "read_vault",
            "description": "Read the project's shared team vault (plain Markdown). With no path you get Index.md, the short page to read first, plus a list of every page. With a path (like Agents/Hydrogen · medium.md or Model scores.md) you get that page.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string", "description": "A page's path inside the vault; leave out for the index" } }
            }
        },
        {
            "name": "write_vault_note",
            "description": "Write to the team vault. kind agent (the default) adds a dated entry to your own page (Agents/<your name>.md): results and where they are, facts with sources, decisions and why, problems. kind decision for a choice that matters to the whole project; kind note for each finding worth keeping. The owner reads these on the Notes page, as cards that show the summary and lines to what each was built on. The index updates itself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["agent", "decision", "note"] },
                    "title": { "type": "string", "description": "For decisions and notes; your page is named after you" },
                    "text": { "type": "string", "description": "Markdown. Link related pages with [[wikilinks]]" },
                    "status": { "type": "string", "description": "Optional: working, blocked, done" },
                    "summary": { "type": "string", "description": "What it says in one plain sentence, at most 80 characters" },
                    "from": { "type": "array", "items": { "type": "string" }, "description": "Pages this was built on, like Notes/Similar apps.md" },
                    "key": { "type": "string", "description": "Optional: the one figure that matters most, as written in the text, like 24, $5 or 2 of 9" },
                    "made": { "type": "array", "items": { "type": "string" }, "description": "Files this work produced, like output/Budget.xlsx" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "add_model_score",
            "description": "Record a benchmark number you confirmed on its source page (the company's model page or blog, vals.ai, epoch.ai, swebench.com; never artificialanalysis.ai, arena.ai, lmarena.ai or arcprize.org, whose terms don't allow automated reading), for example after the owner adds a screenshot of a chart. It goes in the vault's Model scores note under Checked by the team. Numbers from the company that makes the model are marked self-reported. Only models the owner can use are accepted.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "model": { "type": "string", "description": "Full model name with version, like Gemini 4 Neon" },
                    "benchmark": { "type": "string", "description": "Benchmark name as the source writes it, like SWE-bench Pro" },
                    "score": { "type": "number" },
                    "percent": { "type": "boolean", "description": "true when the score is a percentage (default), false for an index or Elo" },
                    "source_url": { "type": "string", "description": "The page where you saw the number" },
                    "self_reported": { "type": "boolean", "description": "true when the company that makes the model published it (its site, blog or official account)" }
                },
                "required": ["model", "benchmark", "score", "source_url"]
            }
        },
        {
            "name": "listen_to_audio",
            "description": "Gemini and Codex agents only. A model that can hear listens to 1 to 3 audio files (project paths, e.g. output/track.wav, or files in folders this project may read) and answers your question about how they sound: yours through Antigravity, or GPT Astra through Codex. This sends the audio to Google or OpenAI, so unless the owner already allowed it for the project, they're asked first: then you get the answer as a message later, not from this call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "files": { "type": "array", "items": { "type": "string" } },
                    "question": { "type": "string" }
                },
                "required": ["files", "question"]
            }
        },
        {
            "name": "suggest_about_me",
            "description": "Suggest one line for the owner's About me note (their general preferences, read by every agent in every project). Use it only when the owner has corrected the team on the same thing more than once. The owner approves it first. Not for project-specific facts.",
            "inputSchema": {
                "type": "object",
                "properties": { "line": { "type": "string" }, "why": { "type": "string" } },
                "required": ["line"]
            }
        },
        {
            "name": "request_connectors",
            "description": "Claude agents only. Ask the owner to turn on the connectors from their Claude account (such as Google Drive or Docs) for this project. They are off by default. Use it only when the work truly needs one; say which and why. If the owner allows it, your session restarts to load them.",
            "inputSchema": {
                "type": "object",
                "properties": { "why": { "type": "string", "description": "Which connector the work needs, and for what" } },
                "required": ["why"]
            }
        }
    ])
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CallBody {
    agent_id: Uuid,
    tool: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Clone)]
struct BusState {
    hub: Arc<Hub>,
    token: String,
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|v| v == format!("Bearer {token}"))
        .unwrap_or(false)
}

#[derive(Deserialize)]
struct ToolsQuery {
    agent: Option<Uuid>,
}

async fn tools(State(s): State<BusState>, headers: HeaderMap, Query(q): Query<ToolsQuery>) -> Result<Json<Value>, StatusCode> {
    if !authorized(&headers, &s.token) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let role = q.agent.and_then(|id| s.hub.agent_role(id));
    Ok(Json(match role {
        Some(r) => tools_for(&r),
        None => tool_definitions(),
    }))
}

async fn call(State(s): State<BusState>, headers: HeaderMap, Json(body): Json<CallBody>) -> Result<Json<Value>, StatusCode> {
    if !authorized(&headers, &s.token) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let out = s.hub.bus_call(body.agent_id, &body.tool, body.arguments).await;
    Ok(Json(match out {
        Ok(text) => json!({ "ok": true, "text": text }),
        Err(e) => json!({ "ok": false, "text": e.to_string() }),
    }))
}

/// Start the bus on a random localhost port. Only processes given the token
/// (the agents the hub launches) can call it.
pub async fn start(hub: Arc<Hub>) -> Result<BusInfo> {
    let token: String = {
        use rand::Rng;
        let mut rng = rand::rng();
        (0..32).map(|_| format!("{:x}", rng.random_range(0..16u8))).collect()
    };
    let state = BusState { hub, token: token.clone() };
    let app = Router::new()
        .route("/tools", get(tools))
        .route("/call", post(call))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("team bus stopped: {e}");
        }
    });
    Ok(BusInfo { url, token })
}
