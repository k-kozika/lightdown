use futures_util::TryStreamExt;
use std::time::Duration;

use async_compression::{Level, tokio::write::ZstdEncoder};
use iroh::{
    Endpoint, EndpointAddr,
    address_lookup::memory::MemoryLookup,
    endpoint::{Connection, ReadError, ReadToEndError, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use iroh_blobs::{
    Hash,
    protocol::{ERR_PERMISSION, GetRequest, ObserveRequest, PushRequest, Request, RequestType},
    store::mem::MemStore,
};
use lightdown::{BLOBS_ALPN, Client, Error, LIST_ALPN, Shares};
use tokio::{io::AsyncWriteExt, time::timeout};

async fn endpoint(peers: &MemoryLookup) -> Endpoint {
    let endpoint = Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .address_lookup(peers.clone())
        .bind()
        .await
        .unwrap();
    peers.add_endpoint_info(
        EndpointAddr::new(endpoint.id()).with_ip_addr(endpoint.bound_sockets()[0]),
    );
    endpoint
}

#[tokio::test]
async fn publishing_and_downloading_are_independent() {
    timeout(Duration::from_secs(30), async {
        let peers = MemoryLookup::new();
        let a = endpoint(&peers).await;
        let b = endpoint(&peers).await;
        let c = endpoint(&peers).await;
        let source = MemStore::new();
        let middle = MemStore::new();
        let destination = MemStore::new();
        let published = Shares::new(&source);
        let received = Shares::new(&middle);
        let router_a = published.attach(Router::builder(a.clone())).spawn();
        let router_b = received.attach(Router::builder(b.clone())).spawn();
        let from_b = Client::new(&b);
        let from_c = Client::new(&c);

        let bytes = b"lightdown".repeat(100_000);
        let hash = Hash::new(&bytes);
        let original = source.add_slice(&bytes).temp_tag().await.unwrap();
        assert_eq!(original.hash(), hash);
        assert!(from_b.list(a.id()).await.unwrap().is_empty());
        assert!(matches!(
            from_b.fetch(a.id(), hash, &middle).await,
            Err(Error::Transfer(_))
        ));
        assert!(!middle.has(hash).await.unwrap());

        let first = published.register("original.txt", hash).await.unwrap();
        drop(original);
        assert_eq!(
            first,
            published.register("original.txt", hash).await.unwrap()
        );
        let files = from_b.list(a.id()).await.unwrap();
        assert_eq!(files, [first]);
        let chunks = from_b
            .fetch_stream(a.id(), hash)
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), bytes);
        let tag = from_b.fetch(a.id(), files[0].hash, &middle).await.unwrap();
        assert_eq!(tag.hash(), hash);
        assert_eq!(
            middle.get_bytes(hash).await.unwrap().as_ref(),
            bytes.as_slice()
        );

        // B serves from its download store, but C cannot read the download.
        assert!(from_c.list(b.id()).await.unwrap().is_empty());
        assert!(matches!(
            from_c.fetch(b.id(), hash, &destination).await,
            Err(Error::Transfer(_))
        ));
        assert!(!destination.has(hash).await.unwrap());

        let one = received.register("copy", hash).await.unwrap();
        let two = received.register("copy – alias", hash).await.unwrap();
        assert_eq!(from_c.list(b.id()).await.unwrap().len(), 2);
        assert!(received.unregister(&one));
        assert!(!received.unregister(&one));
        assert_eq!(
            from_c.list(b.id()).await.unwrap(),
            std::slice::from_ref(&two)
        );
        let _copy = from_c.fetch(b.id(), hash, &destination).await.unwrap();
        assert_eq!(
            destination.get_bytes(hash).await.unwrap().as_ref(),
            bytes.as_slice()
        );
        assert!(received.unregister(&two));
        assert!(middle.has(hash).await.unwrap());
        assert!(from_c.list(b.id()).await.unwrap().is_empty());
        // The cached copy must not turn a denied request into a success.
        assert!(matches!(
            from_c.fetch(b.id(), hash, &destination).await,
            Err(Error::Transfer(_))
        ));

        router_a.shutdown().await.unwrap();
        router_b.shutdown().await.unwrap();
        c.close().await;
    })
    .await
    .expect("three local endpoints timed out");
}

async fn request(conn: &Connection, bytes: &[u8]) -> Result<Vec<u8>, ReadToEndError> {
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    send.write_all(bytes).await.unwrap();
    send.finish().unwrap();
    recv.read_to_end(2 * 1024 * 1024).await
}

#[tokio::test]
async fn only_single_published_blobs_are_served() {
    let peers = MemoryLookup::new();
    let a = endpoint(&peers).await;
    let b = endpoint(&peers).await;
    let store = MemStore::new();
    let shares = Shares::new(&store);
    let router = shares.attach(Router::builder(a.clone())).spawn();
    let secret = store.add_slice(b"private").temp_tag().await.unwrap();
    let index = store
        .add_slice(secret.hash().as_bytes())
        .temp_tag()
        .await
        .unwrap();
    shares.register("index", index.hash()).await.unwrap();

    let conn = b.connect(a.id(), BLOBS_ALPN).await.unwrap();
    for req in [
        Request::Get(GetRequest::blob(secret.hash())),
        Request::Get(GetRequest::all(index.hash())),
        Request::GetMany([index.hash(), secret.hash()].into_iter().collect()),
        Request::Observe(ObserveRequest::new(index.hash())),
    ] {
        let result = request(&conn, &postcard::to_stdvec(&req).unwrap()).await;
        assert_eq!(
            result,
            Err(ReadToEndError::Read(ReadError::Reset(ERR_PERMISSION)))
        );
    }
    // Push uses a length-prefixed header followed by the proposed payload.
    let push = PushRequest::from(GetRequest::blob(secret.hash()));
    let header = postcard::to_stdvec(&push).unwrap();
    let push = postcard::to_stdvec(&(RequestType::Push, header)).unwrap();
    assert_eq!(
        request(&conn, &push).await,
        Err(ReadToEndError::Read(ReadError::Reset(ERR_PERMISSION)))
    );
    let list = b.connect(a.id(), LIST_ALPN).await.unwrap();
    assert!(request(&list, &[1]).await.is_err());
    assert!(request(&list, &[0, 0]).await.is_err());
    assert!(request(&list, &[0]).await.is_ok());
    router.shutdown().await.unwrap();
    b.close().await;
}

#[tokio::test]
async fn zstd_is_on_the_wire_and_empty_blobs_are_requested() {
    let peers = MemoryLookup::new();
    let a = endpoint(&peers).await;
    let b = endpoint(&peers).await;
    let store = MemStore::new();
    let downloads = MemStore::new();
    let shares = Shares::new(&store);
    let router = shares.attach(Router::builder(a.clone())).spawn();
    let client = Client::new(&b);
    let data = vec![42; 1_000_000];
    let hash = store.add_slice(&data).await.unwrap().hash;
    shares.register("data", hash).await.unwrap();
    let conn = b.connect(a.id(), BLOBS_ALPN).await.unwrap();
    let get = Request::Get(GetRequest::blob(hash));
    let compressed = request(&conn, &postcard::to_stdvec(&get).unwrap())
        .await
        .unwrap();
    assert!(compressed.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]));
    assert!(compressed.len() < data.len() / 10);

    let empty = shares.register("empty", Hash::EMPTY).await.unwrap();
    assert!(
        client
            .fetch_stream(a.id(), Hash::EMPTY)
            .try_collect::<Vec<_>>()
            .await
            .unwrap()
            .is_empty()
    );
    let downloaded = client.fetch(a.id(), Hash::EMPTY, &downloads).await.unwrap();
    assert_eq!(downloaded.hash(), Hash::EMPTY);
    assert!(shares.unregister(&empty));
    assert!(matches!(
        client.fetch(a.id(), Hash::EMPTY, &downloads).await,
        Err(Error::Transfer(_))
    ));
    router.shutdown().await.unwrap();
    b.close().await;
}

/// A peer serving a fixed response lets us check the receiver independently.
#[derive(Debug)]
struct Reply(Vec<u8>);

impl ProtocolHandler for Reply {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let (mut send, mut recv) = conn.accept_bi().await?;
        recv.read_to_end(1024)
            .await
            .map_err(AcceptError::from_err)?;
        send.write_all(&self.0)
            .await
            .map_err(AcceptError::from_err)?;
        send.finish()?;
        let _ = send.stopped().await;
        Ok(())
    }
}

// For a one-chunk blob the Bao response is its little-endian size and bytes.
async fn compressed_response(data: &[u8], level: Level) -> Vec<u8> {
    let mut encoder = ZstdEncoder::with_quality(Vec::new(), level);
    encoder
        .write_all(&(data.len() as u64).to_le_bytes())
        .await
        .unwrap();
    encoder.write_all(data).await.unwrap();
    encoder.shutdown().await.unwrap();
    encoder.into_inner()
}

#[tokio::test]
async fn compression_level_does_not_affect_identity() {
    let peers = MemoryLookup::new();
    let b = endpoint(&peers).await;
    let client = Client::new(&b);
    let data = [7_u8; 1024];
    let hash = Hash::new(data);
    for level in [Level::Fastest, Level::Precise(5)] {
        let a = endpoint(&peers).await;
        let response = compressed_response(&data, level).await;
        let router = Router::builder(a.clone())
            .accept(BLOBS_ALPN, Reply(response))
            .spawn();
        let store = MemStore::new();
        let tag = client.fetch(a.id(), hash, &store).await.unwrap();
        assert_eq!(tag.hash(), hash);
        let saved = store.get_bytes(hash).await.unwrap();
        assert_eq!(Hash::new(&saved), hash);
        assert_eq!(saved.as_ref(), &data);
        router.shutdown().await.unwrap();
    }
    b.close().await;
}

#[tokio::test]
async fn invalid_responses_are_errors() {
    let peers = MemoryLookup::new();
    let b = endpoint(&peers).await;
    let client = Client::new(&b);
    let expected = Hash::new(b"hello");
    let mut truncated = compressed_response(b"hello", Level::Default).await;
    truncated.pop();
    let wrong_hash = compressed_response(b"HELLO", Level::Default).await;
    for response in [truncated, wrong_hash, b"not zstd".to_vec()] {
        let a = endpoint(&peers).await;
        let router = Router::builder(a.clone())
            .accept(BLOBS_ALPN, Reply(response))
            .accept(LIST_ALPN, Reply(vec![1, 4, b'a']))
            .spawn();
        let store = MemStore::new();
        assert!(
            client
                .fetch_stream(a.id(), expected)
                .try_collect::<Vec<_>>()
                .await
                .is_err()
        );
        assert!(matches!(client.list(a.id()).await, Err(Error::InvalidList)));
        assert!(matches!(
            client.fetch(a.id(), expected, &store).await,
            Err(Error::Transfer(_))
        ));
        router.shutdown().await.unwrap();
    }
    b.close().await;
}
