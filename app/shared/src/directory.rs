use std::{
    collections::BTreeMap,
    fs::{self, Metadata},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, ensure};
use iroh_blobs::{Hash, api::Store};
use lightdown::{Entry, MAX_ENTRIES, MAX_NAME_BYTES, Shares};
use notify::{Config, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::{sync::Notify, time::sleep};
use tokio_util::io::ReaderStream;
use walkdir::WalkDir;

pub(crate) struct Directory {
    root: PathBuf,
    private: PathBuf,
    key_hash: Hash,
    store: Store,
    pub(crate) shares: Shares,
    published: BTreeMap<PathBuf, (Stamp, Entry)>,
    changed: Arc<Notify>,
    _watcher: RecommendedWatcher,
}

impl Directory {
    pub async fn watch(
        root: &Path,
        private: &Path,
        store: &Store,
        key_hash: Hash,
        shares: Shares,
    ) -> Result<Self> {
        ensure!(
            root.symlink_metadata()?.is_dir(),
            "Expected a directory, not a link: {}",
            root.display()
        );
        let root = root.canonicalize()?;
        let private = private.canonicalize()?;
        ensure!(
            root != private,
            "cannot share the Lightdown identity directory"
        );
        ensure!(root.is_dir(), "{} is not a directory", root.display());

        // Start watching before the scan. Notifications are only wakeups, so
        // coalescing them also handles renames and atomic editor saves.
        let changed = Arc::new(Notify::new());
        let wake = changed.clone();
        let config = Config::default()
            .with_follow_symlinks(false)
            .with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE);
        let mut watcher = RecommendedWatcher::new(move |_| wake.notify_one(), config)?;
        watcher.watch(&root, RecursiveMode::Recursive)?;
        let mut directory = Self {
            root,
            private,
            key_hash,
            store: store.clone(),
            shares,
            published: BTreeMap::new(),
            changed,
            _watcher: watcher,
        };
        directory.refresh().await?;
        Ok(directory)
    }

    pub async fn run(&mut self) -> Result<()> {
        self.track(|_| {}).await
    }

    pub async fn track(&mut self, mut publish: impl FnMut(Vec<Entry>)) -> Result<()> {
        publish(self.shares.entries());
        loop {
            tokio::select! {
                _ = self.changed.notified() => sleep(Duration::from_millis(150)).await,
                // Reconcile even if the platform lost a notification.
                _ = sleep(Duration::from_secs(10)) => {}
            }
            self.refresh().await?;
            publish(self.shares.entries());
        }
    }

    async fn refresh(&mut self) -> Result<()> {
        let root = self.root.clone();
        let private = self.private.clone();
        let files = tokio::task::spawn_blocking(move || scan(&root, &private)).await??;
        // Revoke obsolete hashes before starting potentially slow imports.
        self.published.retain(|path, (stamp, entry)| {
            if files.get(path) == Some(stamp) {
                true
            } else {
                self.shares.unregister(entry);
                false
            }
        });
        for (path, stamp) in files {
            if self.published.contains_key(&path) {
                continue;
            }
            let entry = self
                .import(&path, &stamp)
                .await
                .with_context(|| format!("sharing {}", path.display()))?;
            if let Some(entry) = entry {
                self.published.insert(path, (stamp, entry));
            }
        }
        Ok(())
    }

    async fn import(&self, path: &Path, expected: &Stamp) -> Result<Option<Entry>> {
        let file = match tokio::fs::File::open(path).await {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if Stamp::new(&file.metadata().await?)?.as_ref() != Some(expected) {
            return Ok(None);
        }
        // Read the checked handle, keeping the snapshot independent of later writes.
        let source = ReaderStream::with_capacity(file, 256 * 1024);
        let tag = self.store.add_stream(source).await.temp_tag().await?;
        // The key may also appear under another name via a copy or hard link.
        if tag.hash() == self.key_hash || (expected.size == 32 && other_key(tag.hash())) {
            return Ok(None);
        }
        if Stamp::read(path)?.as_ref() != Some(expected) {
            self.changed.notify_one();
            return Ok(None);
        }
        let relative = path.strip_prefix(&self.root)?;
        let name = relative.to_str().context("file name is not UTF-8")?;
        #[cfg(windows)]
        let name = name.replace('\\', "/");
        Ok(Some(self.shares.register(name, tag.hash()).await?))
    }
}

fn scan(root: &Path, private: &Path) -> Result<BTreeMap<PathBuf, Stamp>> {
    ensure!(
        root.symlink_metadata()?.is_dir(),
        "shared directory disappeared"
    );
    let mut files = BTreeMap::new();
    let entries = WalkDir::new(root)
        .follow_root_links(false)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || (!e.is_hidden() && e.path() != private));
    for entry in entries {
        let entry = match entry {
            Err(e)
                if e.depth() > 0
                    && e.io_error()
                        .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
            {
                continue;
            }
            entry => entry?,
        };
        // Reserve this name even if the other application creates its key
        // after directory monitoring has already started.
        if !entry.file_type().is_file()
            || entry.file_name().eq_ignore_ascii_case("secret.key")
            || entry.file_name().eq_ignore_ascii_case(".share.lock")
        {
            continue;
        }
        let path = entry.into_path();
        let Some(stamp) = Stamp::read(&path)? else {
            continue;
        };
        let relative = path.strip_prefix(root)?;
        ensure!(
            relative.as_os_str().len() <= MAX_NAME_BYTES,
            "name exceeds {MAX_NAME_BYTES} bytes: {}",
            relative.display()
        );
        ensure!(
            files.len() < MAX_ENTRIES,
            "cannot share more than {MAX_ENTRIES} files"
        );
        files.insert(path, stamp);
    }
    Ok(files)
}

#[derive(PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl Stamp {
    fn read(path: &Path) -> io::Result<Option<Self>> {
        match fs::symlink_metadata(path) {
            Ok(meta) => Self::new(&meta),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn new(meta: &Metadata) -> io::Result<Option<Self>> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        if !meta.is_file() {
            return Ok(None);
        }
        Ok(Some(Self {
            size: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        }))
    }
}

// The CLI can be asked to watch Documents itself. Also exclude copies and
// hard links of the other application's key, even under another name.
fn other_key(hash: Hash) -> bool {
    let cli = crate::Identity::local().ok().map(|id| id.dir);
    let gui = crate::native::documents_home();
    [cli, gui].into_iter().flatten().any(|dir| {
        let path = dir.join("secret.key");
        path.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == 32)
            && fs::read(path).is_ok_and(|key| Hash::new(key) == hash)
    })
}

impl Drop for Directory {
    fn drop(&mut self) {
        for (_, entry) in self.published.values() {
            self.shares.unregister(entry);
        }
    }
}
