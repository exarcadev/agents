//! Taking a newer connector, with a stand-in for npx: no download. On its own
//! because the version in use is one per program, and every hub sets it.
#![cfg(unix)]

use hub_core::connectors::{package, ConnectorUpdate};
use hub_core::store::Store;
use hub_core::Hub;
use std::os::unix::fs::PermissionsExt;

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_connector_is_used_only_if_it_works() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("connectors-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("agent.py"), include_str!("standins/agent.py"))?;
    std::fs::write(dir.join("npx"), format!("#!/bin/sh\nexec python3 '{}/agent.py' \"$@\"\n", dir.display()))?;
    std::fs::set_permissions(dir.join("npx"), std::fs::Permissions::from_mode(0o755))?;
    std::env::set_var("PATH", format!("{}:{}", dir.display(), std::env::var("PATH")?));

    let db = dir.join("hub.db");
    let hub = Hub::with_store(Store::open(&db)?, None).await?;
    let to = |v: &str| ConnectorUpdate { kind: "codex", from: "2.0.0".into(), to: v.into() };
    let before = package("codex");
    assert!(hub.take_connector(&to("99.0.0")).await.is_err());
    assert_eq!(package("codex"), before, "a broken one was taken");
    hub.take_connector(&to("98.0.0")).await?;
    // Also after a restart.
    let _again = Hub::with_store(Store::open(&db)?, None).await?;
    assert!(package("codex").unwrap().ends_with("@98.0.0"));
    Ok(())
}
