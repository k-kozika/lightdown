//! Lightdown file sharing over an application-owned iroh endpoint and blob store.
//!
//! [`Shares`] serves only explicitly registered files. Anyone who can reach the
//! endpoint can list and fetch those files. Use [`Client`] to download from a
//! peer by ID. Configure address lookup on the endpoint before connecting.
//!
//! ```no_run
//! use iroh::{Endpoint, EndpointId, protocol::Router};
//! use iroh_blobs::api::Store;
//! use lightdown::{Shares, Client};
//!
//! # async fn example(endpoint: Endpoint, store: Store, peer: EndpointId)
//! #     -> Result<(), Box<dyn std::error::Error>> {
//! let shares = Shares::new(&store);
//! let router = shares.attach(Router::builder(endpoint.clone())).spawn();
//! let blob = store.add_slice(b"hello").temp_tag().await?;
//! let entry = shares.register("hello.txt", blob.hash()).await?;
//!
//! let client = Client::new(&endpoint);
//! for file in client.list(peer).await? {
//!     let received = client.fetch(peer, file.hash, &store).await?;
//!     // Keep the tag alive while reading, or create a persistent tag.
//!     let mut reader = store.reader(received.hash());
//!     tokio::io::copy(&mut reader, &mut tokio::io::sink()).await?;
//! }
//! shares.unregister(&entry);
//! router.shutdown().await?;
//! # Ok(())
//! # }
//! ```

mod catalog;
mod transfer;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use iroh::{
    Endpoint, EndpointId,
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler, RouterBuilder},
};
use iroh_blobs::{
    Hash,
    api::{Store, TempTag},
    get::GetError,
};
use n0_future::{task::JoinSet, time::timeout};

use catalog::Catalog;
pub use catalog::{Entry, MAX_ENTRIES, MAX_NAME_BYTES};

/// One list request and response per bidirectional QUIC stream.
pub const LIST_ALPN: &[u8] = b"lightdown/list/1";
/// Single raw blob Get with a zstd-compressed response.
pub const BLOBS_ALPN: &[u8] = b"lightdown/blobs-zstd/1";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_STREAMS_PER_CONNECTION: usize = 16;

/// Errors surfaced to the application by the Lightdown protocol.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A display name is empty or exceeds [`MAX_NAME_BYTES`].
    #[error("display name must contain 1 to {MAX_NAME_BYTES} UTF-8 bytes")]
    InvalidName,
    /// The local publication list has no free slots.
    #[error("cannot share more than {MAX_ENTRIES} entries")]
    CatalogFull,
    /// The store does not contain all bytes of this blob.
    #[error("blob {0} is missing or incomplete")]
    Incomplete(Hash),
    /// Access to the application-provided store failed.
    #[error("blob store error: {0}")]
    Store(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// Connection establishment or peer address lookup failed.
    #[error("connection failed: {0}")]
    Connect(#[from] iroh::endpoint::ConnectError),
    /// An I/O operation failed or the list exchange timed out.
    #[error("stream error: {0}")]
    Stream(#[from] std::io::Error),
    /// The peer returned a malformed or oversized list.
    #[error("invalid or oversized list response")]
    InvalidList,
    /// The peer rejected the request, or transfer or verification failed.
    #[error("file transfer failed: {0}")]
    Transfer(#[source] Box<GetError>),
}

impl Error {
    fn store(err: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Store(Box::new(err))
    }
}

/// In-memory list of published files. Clones share registrations.
///
/// Re-register files on startup. Do not expose the same store through an
/// unrestricted blob provider if it contains files that should stay private.
#[derive(Clone, Debug)]
pub struct Shares {
    store: Store,
    catalog: Arc<Mutex<Catalog>>,
}

impl Shares {
    /// Start with an empty list even if the store already contains blobs.
    pub fn new(store: &Store) -> Self {
        Self {
            store: store.clone(),
            catalog: Arc::default(),
        }
    }

    /// Add both Lightdown protocols to the application's router.
    pub fn attach(&self, builder: RouterBuilder) -> RouterBuilder {
        builder
            .accept(LIST_ALPN, self.clone())
            .accept(BLOBS_ALPN, self.clone())
    }

    /// Publish a complete raw blob under a display name. Registering the
    /// same pair twice is idempotent. A hash may have multiple names.
    pub async fn register(&self, name: impl Into<String>, hash: Hash) -> Result<Entry, Error> {
        let entry = Entry {
            name: name.into(),
            hash,
        };
        if !entry.valid_name() {
            return Err(Error::InvalidName);
        }
        // Pin before checking completeness so GC cannot race registration.
        let pin = self
            .store
            .tags()
            .temp_tag(hash)
            .await
            .map_err(Error::store)?;
        if !self.store.has(hash).await.map_err(Error::store)? {
            return Err(Error::Incomplete(hash));
        }
        self.catalog.lock().unwrap().insert(&entry, pin)?;
        Ok(entry)
    }

    /// The same snapshot that peers can list.
    pub fn entries(&self) -> Vec<Entry> {
        self.catalog.lock().unwrap().snapshot()
    }

    /// Remove a registration, returning whether it existed. Removing the
    /// last name prevents new transfers. Transfers already accepted may finish.
    pub fn unregister(&self, entry: &Entry) -> bool {
        self.catalog.lock().unwrap().remove(entry)
    }
}

impl ProtocolHandler for Shares {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let list = match conn.alpn() {
            LIST_ALPN => true,
            BLOBS_ALPN => false,
            _ => return Err(std::io::Error::other("unknown Lightdown ALPN").into()),
        };
        let id = conn.stable_id() as u64;
        let mut streams = JoinSet::new();
        loop {
            tokio::select! {
                result = conn.accept_bi(), if streams.len() < MAX_STREAMS_PER_CONNECTION => {
                    let Ok((send, recv)) = result else { return Ok(()) };
                    let shares = self.clone();
                    streams.spawn(async move {
                        if list {
                            let _ = timeout(REQUEST_TIMEOUT, shares.serve_list(send, recv)).await;
                        } else {
                            shares.serve_blob(id, send, recv).await;
                        }
                    });
                }
                _ = streams.join_next(), if !streams.is_empty() => {}
            }
        }
    }
}

/// Query peers and download files without publishing them.
#[derive(Clone, Debug)]
pub struct Client {
    endpoint: Endpoint,
}

impl Client {
    /// Use the application's existing endpoint and address lookup.
    pub fn new(endpoint: &Endpoint) -> Self {
        Self {
            endpoint: endpoint.clone(),
        }
    }

    /// Get a snapshot of the peer's published names and original hashes.
    pub async fn list(&self, peer: EndpointId) -> Result<Vec<Entry>, Error> {
        let conn = self.endpoint.connect(peer, LIST_ALPN).await?;
        timeout(REQUEST_TIMEOUT, catalog::query(conn))
            .await
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
    }

    /// Stream verified leaves. Commit output only after the stream ends successfully.
    /// Dropping the stream cancels the transfer.
    pub fn fetch_stream(
        &self,
        peer: EndpointId,
        hash: Hash,
    ) -> impl futures_util::Stream<Item = Result<bytes::Bytes, Error>> + 'static {
        transfer::fetch_stream(self.endpoint.clone(), peer, hash)
    }

    /// Request this hash from the specified peer even if the blob is cached.
    /// Keep the returned tag alive until the application has saved the data.
    pub async fn fetch(
        &self,
        peer: EndpointId,
        hash: Hash,
        downloads: &Store,
    ) -> Result<TempTag, Error> {
        let conn = self.endpoint.connect(peer, BLOBS_ALPN).await?;
        transfer::fetch(conn, hash, downloads).await
    }
}
