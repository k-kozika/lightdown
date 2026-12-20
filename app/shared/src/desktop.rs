use super::{Identity, directory::Directory, native::temporary_store};
use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, EndpointId,
    endpoint::{Builder, presets},
    protocol::Router,
};
use iroh_blobs::{Hash, store::fs::FsStore};
use lightdown::{Client, Entry};
#[cfg(test)]
use std::time::Duration;
use std::{fs::File, path::Path};
use tempfile::{NamedTempFile, TempDir};

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

/// A single endpoint. Only publishers need exclusive use of the saved ID.
pub struct Node {
    endpoint: Endpoint,
    publisher: Option<(Identity, File)>,
}

impl Node {
    pub async fn persistent() -> Result<Self> {
        Self::bind(Endpoint::builder(presets::N0), Some(Identity::local()?)).await
    }

    pub async fn ephemeral() -> Result<Self> {
        Self::bind(Endpoint::builder(presets::N0), None).await
    }

    async fn bind(mut builder: Builder, identity: Option<Identity>) -> Result<Self> {
        let publisher = if let Some(identity) = identity {
            let (key, lock) = identity.acquire()?;
            builder = builder.secret_key(key);
            Some((identity, lock))
        } else {
            None
        };
        Ok(Self {
            endpoint: builder.bind().await?,
            publisher,
        })
    }

    pub fn id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub async fn list(&self, peer: EndpointId) -> Result<Vec<Entry>> {
        Ok(Client::new(&self.endpoint).list(peer).await?)
    }

    /// Write only verified bytes, without replacing an existing destination.
    pub async fn get(&self, peer: EndpointId, hash: Hash, output: &Path) -> Result<()> {
        ensure!(!output.try_exists()?, "{} already exists", output.display());
        let parent = output.parent().context("expected an output file")?;
        let temp = NamedTempFile::new_in(parent)
            .with_context(|| format!("creating temporary file for {}", output.display()))?;
        let (store, _dir) = temporary_store().await?;
        let result = async {
            let tag = Client::new(&self.endpoint)
                .fetch(peer, hash, &store)
                .await?;
            let mut reader = store.reader(tag.hash());
            let (file, path) = temp.into_parts();
            let mut file = tokio::fs::File::from_std(file);
            tokio::io::copy(&mut reader, &mut file).await?;
            file.sync_all().await?;
            drop(file);
            path.persist_noclobber(output)
                .with_context(|| format!("saving {}", output.display()))?;
            Ok(())
        }
        .await;
        store.shutdown().await?;
        result
    }

    pub async fn close(self) {
        self.endpoint.close().await;
    }

    /// Index the directory before accepting requests. Call `Sharing::run` to
    /// keep the published entries in sync until the application stops.
    pub async fn share_dir(self, root: &Path) -> Result<Sharing> {
        let (identity, lock) = self
            .publisher
            .context("sharing requires a persistent node")?;
        let (store, temp) = temporary_store().await?;
        let key_hash = Hash::new(self.endpoint.secret_key().to_bytes());
        let directory = Directory::watch(
            root,
            &identity.dir,
            &store,
            key_hash,
            lightdown::Shares::new(&store),
        )
        .await?;
        let router = directory
            .shares
            .attach(Router::builder(self.endpoint))
            .spawn();
        Ok(Sharing {
            router,
            directory,
            store,
            _temp: temp,
            _lock: lock,
        })
    }
}

pub struct Sharing {
    router: Router,
    directory: Directory,
    store: FsStore,
    _temp: TempDir,
    _lock: File,
}

impl Sharing {
    pub fn id(&self) -> EndpointId {
        self.router.endpoint().id()
    }

    pub async fn run(mut self, stop: impl Future<Output = std::io::Result<()>>) -> Result<()> {
        let result = tokio::select! {
            result = self.directory.run() => result,
            result = stop => result.map_err(Into::into),
        };
        self.router.shutdown().await?;
        self.store.shutdown().await?;
        result
    }
}
