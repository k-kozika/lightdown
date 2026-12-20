use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, ensure};

use iroh::{EndpointId, SecretKey};
use tempfile::NamedTempFile;

/// The publisher's on-disk identity. Looking it up never creates a key.
pub struct Identity {
    pub(crate) dir: PathBuf,
}

impl Identity {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    pub fn local() -> Result<Self> {
        let dirs = directories::ProjectDirs::from("", "", "lightdown")
            .context("could not locate the local data directory")?;
        Ok(Self {
            dir: dirs.data_local_dir().to_owned(),
        })
    }

    pub fn id(&self) -> Result<EndpointId> {
        let key = self
            .load()?
            .context("no saved ID yet. Run 'lightdown share <DIR>' first")?;
        Ok(key.public())
    }

    fn load(&self) -> Result<Option<SecretKey>> {
        let path = self.dir.join("secret.key");
        let metadata = match path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        ensure!(
            metadata.is_file(),
            "{} must be a regular file",
            path.display()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                metadata.permissions().mode() & 0o077 == 0,
                "{} must be private to its owner (chmod 600)",
                path.display()
            );
        }
        ensure!(
            metadata.len() == 32,
            "expected a 32-byte key in {}",
            path.display()
        );
        let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Some(SecretKey::from_bytes(bytes.as_slice().try_into()?)))
    }

    // Keep the lock until the endpoint closes. Two endpoints with this ID
    // would compete for incoming messages at the relay.
    pub(crate) fn acquire(&self) -> Result<(SecretKey, File)> {
        fs::create_dir_all(&self.dir)
            .with_context(|| format!("creating {}", self.dir.display()))?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(".share.lock"))?;
        lock.try_lock()
            .context("cannot lock the ID, is another share running?")?;
        if let Some(key) = self.load()? {
            return Ok((key, lock));
        }

        let key = SecretKey::generate();
        // NamedTempFile starts with mode 0600 on Unix. Publish only a complete
        // key and never replace an identity created concurrently.
        let mut temp = NamedTempFile::new_in(&self.dir)?;
        temp.write_all(&key.to_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(self.dir.join("secret.key"))?;
        Ok((key, lock))
    }
}
