use super::{Download, Identity, Session, validate_name};
use anyhow::{Context, Result, ensure};
use futures_util::StreamExt;
use iroh_blobs::{
    Hash,
    store::{
        GcConfig,
        fs::{FsStore, options::Options},
    },
};
use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::{NamedTempFile, TempDir};
use tokio::io::AsyncWriteExt;

// A disk-backed store keeps RAM use independent of the size of the directory.
// Collect old versions once their registrations and in-flight transfers end.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) async fn temporary_store() -> Result<(FsStore, TempDir)> {
    temporary_store_in(None).await
}

async fn temporary_store_in(root: Option<&Path>) -> Result<(FsStore, TempDir)> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".lightdown-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = match root {
        Some(path) => builder.tempdir_in(path)?,
        None => builder.tempdir()?,
    };
    let mut options = Options::new(dir.path());
    options.gc = Some(GcConfig {
        interval: Duration::from_secs(60),
        add_protected: None,
    });
    let store = FsStore::load_with_opts(dir.path().join("blobs.db"), options).await?;
    Ok((store, dir))
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub fn documents_home() -> Option<PathBuf> {
    Some(
        directories::UserDirs::new()?
            .document_dir()?
            .join("Lightdown"),
    )
}

fn create_folder(path: &Path) -> Result<()> {
    if let Err(err) = std::fs::create_dir(path)
        && err.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(err.into());
    }
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "Expected a real directory: {}",
        path.display()
    );
    Ok(())
}

pub struct Native {
    pub session: Session,
    pub home: PathBuf,
    store: FsStore,
    _temp: TempDir,
    _lock: File,
    key_hash: Hash,
}

impl Native {
    pub async fn open(home: PathBuf) -> Result<Self> {
        if let Some(parent) = home.parent() {
            std::fs::create_dir_all(parent)?;
        }
        create_folder(&home)?;
        #[cfg(not(target_os = "android"))]
        for component in ["upload", "download"] {
            create_folder(&home.join(component))?;
        }
        let (key, lock) = Identity::at(&home).acquire()?;
        let key_hash = Hash::new(key.to_bytes());
        // Keep snapshots out of Documents, which may itself be monitored or synced.
        #[cfg(not(target_os = "android"))]
        let (store, temp) = temporary_store_in(None).await?;
        #[cfg(target_os = "android")]
        let (store, temp) = temporary_store_in(Some(&home)).await?;
        let session = Session::open(key, &store).await?;
        Ok(Self {
            session,
            home,
            store,
            _temp: temp,
            _lock: lock,
            key_hash,
        })
    }

    /// Dropping this future drops the watcher and revokes its registrations.
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    pub async fn watch(&self, publish: impl FnMut(Vec<lightdown::Entry>)) -> Result<()> {
        // Recheck on every restart in case upload was replaced while stopped.
        create_folder(&self.home.join("upload"))?;
        let mut dir = super::directory::Directory::watch(
            &self.home.join("upload"),
            &self.home,
            &self.store,
            self.key_hash,
            self.session.shares.clone(),
        )
        .await?;
        dir.track(publish).await
    }

    /// Import a complete selection from the Android picker's private staging area.
    pub async fn import(&self, files: Vec<(String, PathBuf)>) -> Result<()> {
        ensure!(files.len() <= lightdown::MAX_ENTRIES, "Too many files");
        let mut tags = Vec::new();
        let mut names = std::collections::BTreeSet::new();
        for (name, path) in files {
            validate_name(&name)?;
            ensure!(names.insert(name.clone()), "Duplicate path: {name}");
            let file = tokio::fs::File::open(path).await?;
            let tag = self
                .store
                .add_stream(tokio_util::io::ReaderStream::with_capacity(
                    file,
                    256 * 1024,
                ))
                .await
                .temp_tag()
                .await?;
            ensure!(tag.hash() != self.key_hash, "Cannot share the identity key");
            tags.push((name, tag));
        }
        super::Selection::new(
            self.session.id(),
            tags.iter()
                .map(|(name, tag)| lightdown::Entry {
                    name: name.clone(),
                    hash: tag.hash(),
                })
                .collect(),
        )?;
        for (name, tag) in tags {
            self.session.shares.register(name, tag.hash()).await?;
        }
        Ok(())
    }

    pub async fn close(self) -> Result<()> {
        self.session.close().await?;
        self.store.shutdown().await?;
        Ok(())
    }

    pub async fn download(
        &self,
        plan: &Download,
        dest: &Path,
        mut progress: impl FnMut(usize),
    ) -> Result<()> {
        for (i, file) in plan.files.iter().enumerate() {
            let result: Result<()> = async {
                let output = destination(dest, &file.name)?;
                let temp = NamedTempFile::new_in(output.parent().unwrap())?;
                let (handle, path) = temp.into_parts();
                let mut writer = tokio::fs::File::from_std(handle);
                let mut stream =
                    std::pin::pin!(self.session.client.fetch_stream(plan.peer, file.hash));
                while let Some(block) = stream.next().await {
                    writer.write_all(&block?).await?;
                }
                writer.flush().await?;
                writer.sync_all().await?;
                drop(writer);
                ensure!(
                    destination(dest, &file.name)? == output,
                    "Destination changed"
                );
                path.persist_noclobber(&output)?;
                Ok(())
            }
            .await;
            result.with_context(|| format!("Saving {}", file.name))?;
            progress(i + 1);
        }
        Ok(())
    }
}

fn destination(root: &Path, name: &str) -> Result<PathBuf> {
    validate_name(name)?;
    ensure!(root.symlink_metadata()?.is_dir(), "Invalid download folder");
    let mut path = root.canonicalize()?;
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        if parts.peek().is_some() {
            create_folder(&path)?;
        }
    }
    ensure!(
        !path.try_exists()? && path.symlink_metadata().is_err(),
        "{} already exists",
        path.display()
    );
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    use iroh::{Endpoint, EndpointAddr, address_lookup::memory::MemoryLookup, endpoint::presets};

    async fn local(home: &Path, peers: &MemoryLookup) -> Result<Native> {
        let (key, lock) = Identity::at(home).acquire()?;
        let key_hash = Hash::new(key.to_bytes());
        let endpoint = Endpoint::builder(presets::Minimal)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")?
            .address_lookup(peers.clone())
            .secret_key(key)
            .bind()
            .await?;
        peers.add_endpoint_info(
            EndpointAddr::new(endpoint.id()).with_ip_addr(endpoint.bound_sockets()[0]),
        );
        let (store, temp) = temporary_store_in(Some(home)).await?;
        Ok(Native {
            session: Session::attach(endpoint, &store),
            home: home.into(),
            store,
            _temp: temp,
            _lock: lock,
            key_hash,
        })
    }

    #[tokio::test]
    async fn snapshots_survive_source_changes_and_receiving_survives_stop() -> Result<()> {
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        let peers = MemoryLookup::new();
        let sender = local(a.path(), &peers).await?;
        let receiver = local(b.path(), &peers).await?;
        let original = a.path().join("original");
        let other = a.path().join("other");
        std::fs::write(&original, b"before")?;
        std::fs::write(&other, b"remove me")?;
        sender
            .import(vec![
                ("album/one".into(), original.clone()),
                ("album/two".into(), other.clone()),
            ])
            .await?;
        receiver
            .import(vec![("my-copy".into(), original.clone())])
            .await?;
        std::fs::write(&original, b"after")?;
        std::fs::remove_file(other)?;
        let mut listing = receiver
            .session
            .browse(&sender.session.id().to_string())
            .await?;
        listing.select(0, true);
        let plan = listing.prepare_download()?;
        receiver.session.stop_sharing();
        assert!(
            sender
                .session
                .client
                .list(receiver.session.id())
                .await?
                .is_empty()
        );
        let mut completed = 0;
        receiver
            .download(&plan, b.path(), |done| completed = done)
            .await?;
        assert_eq!(completed, 2);
        assert_eq!(std::fs::read(b.path().join("album/one"))?, b"before");
        assert_eq!(std::fs::read(b.path().join("album/two"))?, b"remove me");
        assert!(receiver.download(&plan, b.path(), |_| {}).await.is_err());
        assert!(
            sender
                .session
                .client
                .list(receiver.session.id())
                .await?
                .is_empty()
        );
        sender.session.stop_sharing();
        let empty = tempfile::tempdir()?;
        assert!(
            receiver
                .download(&plan, empty.path(), |_| {})
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_dir(empty.path().join("album"))?.count(), 0);
        sender.close().await?;
        receiver.close().await
    }

    #[test]
    fn no_overwrite_or_link_escape() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dest = destination(root.path(), "a/original")?;
        std::fs::write(&dest, b"keep")?;
        assert!(destination(root.path(), "a/original").is_err());
        assert!(destination(root.path(), "../escaped").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.path(), root.path().join("alias"))?;
            assert!(destination(root.path(), "alias/file").is_err());
        }
        Ok(())
    }
}
