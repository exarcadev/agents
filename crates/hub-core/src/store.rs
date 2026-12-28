use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use uuid::Uuid;

use crate::model::{Agent, AgentConfig, ChatMessage, Id, MessageKind, Project, ProjectSettings};

/// SQLite store. Messages are append-only so every chat can be replayed.
pub struct Store {
    conn: Connection,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    folder TEXT NOT NULL,
    settings TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS agents (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    config TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    agent_id TEXT,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS usage (
    agent_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS decisions (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS kv (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS messages_by_project ON messages(project_id, created_at);
"#;

fn message(r: &rusqlite::Row) -> rusqlite::Result<ChatMessage> {
    let agent_id: Option<String> = r.get(2)?;
    Ok(ChatMessage {
        id: parse_id(r.get(0)?)?,
        project_id: parse_id(r.get(1)?)?,
        agent_id: agent_id.map(parse_id).transpose()?,
        // Kinds from older versions (Council, stage channels) read as status lines.
        kind: parse_json::<MessageKind>(r.get(3)?).unwrap_or(MessageKind::System),
        text: r.get(4)?,
        created_at: parse_time(r.get(5)?)?,
    })
}

fn parse_id(s: String) -> rusqlite::Result<Id> {
    Uuid::parse_str(&s).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

fn parse_time(s: String) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(&s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

fn parse_json<T: serde::de::DeserializeOwned>(s: String) -> rusqlite::Result<T> {
    serde_json::from_str(&s)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA secure_delete = ON;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    // ---- projects ----

    pub fn insert_project(&self, p: &Project) -> Result<()> {
        self.conn.execute(
            "INSERT INTO projects (id, name, folder, settings, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![p.id.to_string(), p.name, p.folder, serde_json::to_string(&p.settings)?, p.created_at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, folder, settings, created_at FROM projects ORDER BY created_at")?;
        let rows = stmt.query_map([], Self::row_to_project)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_project(&self, id: Id) -> Result<Option<Project>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, name, folder, settings, created_at FROM projects WHERE id = ?1",
                params![id.to_string()],
                Self::row_to_project,
            )
            .optional()?)
    }

    fn row_to_project(r: &rusqlite::Row) -> rusqlite::Result<Project> {
        Ok(Project {
            id: parse_id(r.get(0)?)?,
            name: r.get(1)?,
            folder: r.get(2)?,
            settings: parse_json(r.get(3)?)?,
            created_at: parse_time(r.get(4)?)?,
        })
    }

    pub fn update_project(&self, id: Id, name: &str, settings: &ProjectSettings) -> Result<()> {
        self.conn.execute(
            "UPDATE projects SET name = ?2, settings = ?3 WHERE id = ?1",
            params![id.to_string(), name, serde_json::to_string(settings)?],
        )?;
        Ok(())
    }

    pub fn set_project_folder(&self, id: Id, folder: &str) -> Result<()> {
        self.conn.execute("UPDATE projects SET folder = ?2 WHERE id = ?1", params![id.to_string(), folder])?;
        Ok(())
    }

    pub fn delete_project(&self, id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id.to_string()])?;
        Ok(())
    }

    // ---- agents ----

    pub fn insert_agent(&self, a: &Agent) -> Result<()> {
        self.conn.execute(
            "INSERT INTO agents (id, project_id, name, config, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                a.id.to_string(),
                a.project_id.to_string(),
                a.name,
                serde_json::to_string(&a.config)?,
                a.created_at.to_rfc3339()
            ],
        )?;
        Ok(())
    }

    /// App-wide settings (JSON values by key).
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self.conn.query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO kv (key, value) VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Every setting whose name starts with one of these, with its value.
    pub fn settings_named(&self, starts: &[&str]) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare("SELECT key, value FROM kv")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let all: Vec<(String, String)> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(all.into_iter().filter(|(k, _)| starts.iter().any(|s| k.starts_with(s))).collect())
    }

    /// Rewrite the file without what was deleted from it: SQLite otherwise
    /// keeps old values in unused space and in its log.
    pub fn scrub(&self) -> Result<()> {
        self.conn.execute_batch("VACUUM;")?;
        let busy: i64 = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        anyhow::ensure!(busy == 0, "the database is in use");
        Ok(())
    }

    pub fn update_agent(&self, id: Id, name: &str, config: &AgentConfig) -> Result<()> {
        self.conn.execute(
            "UPDATE agents SET name = ?2, config = ?3 WHERE id = ?1",
            params![id.to_string(), name, serde_json::to_string(config)?],
        )?;
        Ok(())
    }

    pub fn delete_agent(&self, id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM agents WHERE id = ?1", params![id.to_string()])?;
        Ok(())
    }

    fn row_to_agent(r: &rusqlite::Row) -> rusqlite::Result<Agent> {
        Ok(Agent {
            id: parse_id(r.get(0)?)?,
            project_id: parse_id(r.get(1)?)?,
            name: r.get(2)?,
            config: parse_json(r.get(3)?)?,
            created_at: parse_time(r.get(4)?)?,
        })
    }

    pub fn list_agents(&self, project_id: Id) -> Result<Vec<Agent>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project_id, name, config, created_at FROM agents WHERE project_id = ?1 ORDER BY created_at",
        )?;
        let rows = stmt.query_map(params![project_id.to_string()], Self::row_to_agent)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_agent(&self, id: Id) -> Result<Option<Agent>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, project_id, name, config, created_at FROM agents WHERE id = ?1",
                params![id.to_string()],
                Self::row_to_agent,
            )
            .optional()?)
    }

    // ---- messages ----

    pub fn insert_message(&self, m: &ChatMessage) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO messages (id, project_id, agent_id, kind, text, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                m.id.to_string(),
                m.project_id.to_string(),
                m.agent_id.map(|a| a.to_string()),
                serde_json::to_string(&m.kind)?,
                m.text,
                m.created_at.to_rfc3339()
            ],
        )?;
        Ok(())
    }

    /// All messages of a project, oldest first: every agent's chat plus the board.
    pub fn list_messages(&self, project_id: Id, limit: u32) -> Result<Vec<ChatMessage>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, project_id, agent_id, kind, text, created_at FROM (
                SELECT * FROM messages WHERE project_id = ?1 ORDER BY created_at DESC LIMIT ?2
             ) ORDER BY created_at",
        )?;
        let rows = stmt.query_map(params![project_id.to_string(), limit], message)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A project's messages since then that start with one of `starts`, newest first.
    pub fn messages_starting(&self, project_id: Id, starts: &[&str], since: chrono::DateTime<chrono::Utc>) -> Result<Vec<ChatMessage>> {
        let mut out = vec![];
        for s in starts {
            let mut stmt = self.conn.prepare(
                "SELECT id, project_id, agent_id, kind, text, created_at FROM messages
                 WHERE project_id = ?1 AND created_at > ?2 AND substr(text, 1, ?3) = ?4 ORDER BY created_at DESC LIMIT 200",
            )?;
            let rows = stmt.query_map(params![project_id.to_string(), since.to_rfc3339(), s.chars().count() as i64, s], message)?;
            out.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        out.sort_by_key(|m: &ChatMessage| std::cmp::Reverse(m.created_at));
        Ok(out)
    }

    pub fn get_usage(&self, agent_id: Id) -> Result<Option<crate::usage::Usage>> {
        Ok(self
            .conn
            .query_row("SELECT body FROM usage WHERE agent_id = ?1", params![agent_id.to_string()], |r| parse_json(r.get(0)?))
            .optional()?)
    }

    pub fn save_usage(&self, u: &crate::usage::Usage) -> Result<()> {
        let (Some(agent), Some(project)) = (u.agent_id, u.project_id) else { return Ok(()) };
        self.conn.execute(
            "INSERT OR REPLACE INTO usage (agent_id, project_id, body) VALUES (?1, ?2, ?3)",
            params![agent.to_string(), project.to_string(), serde_json::to_string(u)?],
        )?;
        Ok(())
    }

    pub fn list_usage(&self, project_id: Id) -> Result<Vec<crate::usage::Usage>> {
        let mut stmt = self.conn.prepare("SELECT body FROM usage WHERE project_id = ?1")?;
        let rows = stmt.query_map(params![project_id.to_string()], |r| parse_json(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::roles;

    /// Before 3.54.0, a log file someone swapped in next to the database
    /// could show old memory of the app (CVE-2026-119375).
    #[test]
    fn sqlite_is_new_enough() {
        assert!(rusqlite::version_number() >= 3_054_000, "{}", rusqlite::version());
    }

    #[test]
    fn round_trip() -> Result<()> {
        let s = Store::in_memory()?;
        let p = Project { id: Uuid::new_v4(), name: "Demo".into(), folder: "/tmp".into(), settings: Default::default(), created_at: Utc::now() };
        s.insert_project(&p)?;
        let a = Agent {
            id: Uuid::new_v4(),
            project_id: p.id,
            name: "Lead".into(),
            config: AgentConfig {
                provider: Provider::ClaudeCode,
                model: Some("claude-opus-5-5".into()),
                effort: None,
                chat_only: false,
                role: roles::presets()[0].clone(),
                trust: TrustLevel::High,
                can_message_team: true,
                part: None,
                why: None,
                standing_rules: vec![],
            },
            created_at: Utc::now(),
        };
        s.insert_agent(&a)?;
        assert_eq!(s.list_agents(p.id)?.len(), 1);
        let m = ChatMessage::new(
            p.id,
            Some(a.id),
            MessageKind::FromAgent { from_agent_id: a.id, from_name: "Lead".into() },
            "hi",
        );
        s.insert_message(&m)?;
        assert_eq!(s.list_messages(p.id, 100)?.len(), 1);
        s.delete_project(p.id)?;
        assert!(s.list_agents(p.id)?.is_empty());
        Ok(())
    }

    #[test]
    fn settings_saved_by_older_versions_still_load() -> Result<()> {
        // Both had a setting that's gone now: a message cap, and a rule that's always on.
        let agent = r#"{"provider":{"kind":"claudeCode"},"role":{"id":"worker","name":"Agent","prompt":""},"trust":"standard","canMessageTeam":true,"dailyMessageCap":5}"#;
        assert!(serde_json::from_str::<AgentConfig>(agent)?.can_message_team);
        let rules: crate::model::TeamRules = serde_json::from_str(r#"{"findingsInVault":false,"custom":["Be kind"]}"#)?;
        assert!(rules.custom == ["Be kind"] && rules.lines(&[]).iter().any(|l| l.contains("Never write chit-chat")));
        Ok(())
    }
}
