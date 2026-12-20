//! Application state shared by the CLI, Slint and the browser.
mod selection;
pub use selection::{Download, Row, Selection, validate_name};

#[cfg(not(target_family = "wasm"))]
mod identity;
#[cfg(not(target_family = "wasm"))]
pub use identity::Identity;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod desktop;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod directory;
#[cfg(not(target_family = "wasm"))]
pub mod native;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub use desktop::{Node, Sharing};

use anyhow::{Context, Result};
use iroh::{Endpoint, EndpointId, SecretKey, endpoint::presets, protocol::Router};
use iroh_blobs::api::Store;
use lightdown::{Client, Shares};

/// The router lives for the entire UI session, including when publication stops.
pub struct Session {
    router: Router,
    pub client: Client,
    pub shares: Shares,
}

impl Session {
    pub async fn open(key: SecretKey, store: &Store) -> Result<Self> {
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(key)
            .bind()
            .await?;
        Ok(Self::attach(endpoint, store))
    }

    pub fn attach(endpoint: Endpoint, store: &Store) -> Self {
        let client = Client::new(&endpoint);
        let shares = Shares::new(store);
        let router = shares.attach(Router::builder(endpoint)).spawn();
        Self {
            router,
            client,
            shares,
        }
    }

    pub fn id(&self) -> EndpointId {
        self.router.endpoint().id()
    }

    pub async fn browse(&self, id: &str) -> Result<Selection> {
        let peer = id.trim().parse().context("Invalid peer ID")?;
        Selection::new(peer, self.client.list(peer).await?)
    }

    pub fn stop_sharing(&self) {
        for entry in self.shares.entries() {
            self.shares.unregister(&entry);
        }
    }

    pub async fn close(&self) -> Result<()> {
        self.stop_sharing();
        self.router.shutdown().await?;
        Ok(())
    }
}
