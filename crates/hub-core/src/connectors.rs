//! The npm packages that connect Claude Code and Codex to the app.
//!
//! Each release of the app starts them at the version it was tested with.
//! Without a version, npx runs whatever copy is installed on the computer,
//! however old, and the newest models are missing without a word. When a
//! newer one is out, the person can take it with Update under Connections;
//! it's used only once it has started here and listed its models.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use serde::Serialize;

use crate::hub::Hub;
use crate::{connect, models, providers};

/// (kind, npm package, version tested with this release of the app)
const TESTED: [(&str, &str, &str); 2] =
    [("claudeCode", "@agentclientprotocol/claude-agent-acp", "0.120.1"), ("codex", "@agentclientprotocol/codex-acp", "2.18.0")];
/// Newer versions the person took with Update, by kind.
const KEY: &str = "connector_versions";
const REGISTRY: &str = "https://registry.npmjs.org";

static TAKEN: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

/// A newer connector than the one in use.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorUpdate {
    pub kind: &'static str,
    pub from: String,
    pub to: String,
}

/// "0.120.1" as numbers. Anything else, previews included, is `None`: it
/// comes from the internet and ends up in a command.
fn parts(version: &str) -> Option<[u32; 3]> {
    let mut n = version.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten());
    let out = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(out)
}

/// The version to start: the one the person took, unless this release was
/// tested with a newer one.
fn pick(tested: &str, taken: Option<&str>) -> String {
    taken.filter(|t| parts(t) > parts(tested)).unwrap_or(tested).to_owned()
}

fn in_use(kind: &str) -> Option<(&'static str, &'static str, String)> {
    let (kind, package, tested) = TESTED.into_iter().find(|(k, ..)| *k == kind)?;
    let taken = TAKEN.read().unwrap();
    Some((kind, package, pick(tested, taken.as_ref().and_then(|t| t.get(kind)).map(String::as_str))))
}

/// What npx is asked for: the package, always with its version.
pub fn package(kind: &str) -> Option<String> {
    in_use(kind).map(|(_, package, version)| format!("{package}@{version}"))
}

/// The newer version npm lists, if there is one.
fn newer(listed: &serde_json::Value, now: &str) -> Option<String> {
    let v = listed.get("version")?.as_str()?;
    (parts(v)? > parts(now)?).then(|| v.to_owned())
}

impl Hub {
    pub(crate) fn load_connectors(&self) {
        *TAKEN.write().unwrap() = Some(self.taken_connectors());
    }

    fn taken_connectors(&self) -> HashMap<String, String> {
        self.store().get_setting(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// Ask npm whether newer connectors are out.
    pub async fn connector_updates(&self) -> Result<Vec<ConnectorUpdate>> {
        let (claude, codex) = tokio::try_join!(self.newer_connector(REGISTRY, "claudeCode"), self.newer_connector(REGISTRY, "codex"))?;
        Ok([claude, codex].into_iter().flatten().collect())
    }

    async fn newer_connector(&self, registry: &str, kind: &str) -> Result<Option<ConnectorUpdate>> {
        let (kind, package, from) = in_use(kind).ok_or_else(|| anyhow!("unknown AI"))?;
        let url = format!("{registry}/{}/latest", package.replace('/', "%2f"));
        let listed = self.http.get(url).timeout(Duration::from_secs(20)).send().await?.error_for_status()?.json().await?;
        Ok(newer(&listed, &from).map(|to| ConnectorUpdate { kind, from, to }))
    }

    /// Fetch the newest connector, try it, and use it from the next session.
    /// Agents at work finish on the one they started with.
    pub async fn update_connector(self: &Arc<Self>, kind: &str) -> Result<()> {
        let look = self.newer_connector(REGISTRY, kind).await;
        // None: the newest one is already in use.
        let Some(up) = look.context("Couldn't look for a newer connector. Check your internet connection, then try again")? else {
            return Ok(());
        };
        self.take_connector(&up)
            .await
            .with_context(|| format!("The newer connector ({}) didn't work here, so the app keeps using {}", up.to, up.from))
    }

    /// Use this version from now on, if it starts here and lists its models.
    pub async fn take_connector(self: &Arc<Self>, up: &ConnectorUpdate) -> Result<()> {
        let provider = connect::provider(up.kind).ok_or_else(|| anyhow!("unknown AI"))?;
        let (_, package, _) = in_use(up.kind).ok_or_else(|| anyhow!("unknown AI"))?;
        let wanted = format!("{package}@{}", up.to);
        connect::fetch_connector(up.kind, &wanted, connect::INSTALL_TIME).await?;
        let mut spec = providers::launch_spec(&provider).ok_or_else(|| anyhow!("unknown AI"))?;
        for a in spec.args.iter_mut().filter(|a| a.starts_with(package)) {
            *a = wanted.clone();
        }
        let list = models::list_models_of(&provider, spec).await?;
        let mut taken = self.taken_connectors();
        taken.insert(up.kind.into(), up.to.clone());
        self.store().set_setting(KEY, &serde_json::to_string(&taken)?)?;
        self.load_connectors();
        self.keep_models([(up.kind, list)]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provider;
    use serde_json::json;

    #[test]
    fn connectors_start_with_their_version() {
        // Without one, npx runs an old copy that is already on the computer.
        for (p, kind) in [(Provider::ClaudeCode, "claudeCode"), (Provider::Codex, "codex")] {
            let args = providers::launch_spec(&p).unwrap().args;
            assert_eq!(args[1], package(kind).unwrap());
            assert!(parts(args[1].rsplit_once('@').unwrap().1).is_some(), "{args:?}");
        }
    }

    #[test]
    fn a_taken_version_counts_until_the_app_has_a_newer_one() {
        assert_eq!(pick("0.120.1", None), "0.120.1");
        assert_eq!(pick("0.120.1", Some("0.121.0")), "0.121.0");
        assert_eq!(pick("0.122.0", Some("0.121.0")), "0.122.0");
        assert_eq!(pick("0.9.0", Some("0.10.0")), "0.10.0");
        assert_eq!(pick("0.120.1", Some("latest")), "0.120.1");
    }

    #[tokio::test]
    async fn npm_is_asked_for_the_latest_version() {
        let app = axum::Router::new().route(
            "/{package}/latest",
            axum::routing::get(|axum::extract::Path(p): axum::extract::Path<String>| async move {
                assert_eq!(p, "@agentclientprotocol/codex-acp");
                axum::Json(json!({ "name": p, "version": "99.1.0" }))
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        let hub = Hub::with_store(crate::store::Store::in_memory().unwrap(), None).await.unwrap();
        let up = hub.newer_connector(&url, "codex").await.unwrap().unwrap();
        assert_eq!((up.kind, up.to.as_str()), ("codex", "99.1.0"));
        // Not reached is an error, not "nothing newer".
        assert!(hub.newer_connector("http://127.0.0.1:1", "codex").await.is_err());
    }

    #[test]
    fn only_a_plain_newer_version_is_offered() {
        let see = |v: &str| newer(&json!({ "version": v }), "0.120.1");
        assert_eq!(see("0.120.2"), Some("0.120.2".into()));
        for no in ["0.120.1", "0.119.9", "0.121.0-preview.1", "1.0", "1.0.0.0", "+1.0.0", "1.0.0 --evil", "", "latest"] {
            assert_eq!(see(no), None, "{no}");
        }
        assert_eq!(newer(&json!({ "error": "not found" }), "0.120.1"), None);
    }
}
