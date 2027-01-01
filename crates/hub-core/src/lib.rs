//! Core of Exarca Agents: projects, agents, roles, storage, and the runtimes that
//! drive each agent (ACP agents such as Claude Code, Codex and Antigravity,
//! plus OpenAI-compatible endpoints for free or local models).
//!
//! Everything an agent says or does becomes a [`model::ChatMessage`] that is
//! stored and broadcast as a [`hub::HubEvent`], so the UI can show every chat,
//! including agent-to-agent traffic.

pub mod acp;
pub mod bus;
pub mod connect;
pub mod connectors;
pub mod disconnect;
pub mod ask;
pub mod hub;
pub mod keys;
pub mod model;
pub mod notes;
pub mod openai;
pub mod others;
pub mod protect;
pub mod about;
pub mod help;
pub mod trouble;
pub mod research;
pub mod results;
pub mod report;
pub mod models;
pub mod listen;
pub mod places;
pub mod transfer;
pub mod safety;
pub mod sandbox;
pub mod scores;
pub mod storage;
pub mod providers;
pub mod roles;
pub mod store;
pub mod team;
mod turns;
pub mod usage;
pub mod vault;

pub use hub::{AgentStatus, Hub, HubEvent};
