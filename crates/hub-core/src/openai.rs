//! Chat loop for OpenAI-compatible endpoints (OpenRouter free models, Ollama,
//! LM Studio, or a paid API key). These agents get no tools: they chat, and
//! the hub can relay their replies to teammates. That keeps free or unknown
//! models from touching your files.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct OpenAiChat {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    /// Conversation so far, as `{role, content}` objects.
    pub history: Vec<Value>,
    /// The `usage` object of the last reply, if the endpoint sent one.
    pub last_usage: Option<Value>,
}

impl OpenAiChat {
    pub fn new(base_url: String, api_key: Option<String>, model: String, system_prompt: String) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            api_key,
            model,
            history: vec![json!({ "role": "system", "content": system_prompt })],
            last_usage: None,
        }
    }

    /// Send a user turn and return the assistant's reply.
    pub async fn send(&mut self, client: &reqwest::Client, text: &str) -> Result<String> {
        // The history only grows by whole exchanges: a failed or stopped turn
        // leaves nothing half said behind.
        let user = json!({ "role": "user", "content": text });
        let mut messages = self.history.clone();
        messages.push(user.clone());
        let mut req = client
            .post(format!("{}/chat/completions", self.base_url))
            .json(&json!({ "model": self.model, "messages": messages }));
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let res = req.send().await?;
        let status = res.status();
        // An error page isn't always JSON; show what it says either way.
        let raw = res.text().await?;
        if !status.is_success() {
            return Err(anyhow!("endpoint returned {status}: {}", raw.chars().take(600).collect::<String>()));
        }
        let body: Value = serde_json::from_str(&raw)
            .map_err(|_| anyhow!("the endpoint's answer wasn't JSON (is the base URL right?): {}", raw.chars().take(300).collect::<String>()))?;
        let reply = body
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("no reply in response: {body}"))?
            .to_owned();
        self.last_usage = body.get("usage").cloned();
        self.history.push(user);
        self.history.push(json!({ "role": "assistant", "content": reply }));
        Ok(reply)
    }
}
