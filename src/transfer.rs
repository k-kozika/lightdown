use n0_future::time::timeout;
use std::io;

use async_compression::{
    tokio::{bufread::ZstdDecoder, write::ZstdEncoder},
    zstd::DParameter,
};
use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendStream, VarInt};
use iroh_blobs::{
    Hash,
    api::{Store, TempTag},
    get::{self, GetError},
    protocol::{ERR_PERMISSION, GetRequest, Request},
    provider::{self, events::EventSender},
    util::{self, AsyncReadRecvStream, AsyncReadRecvStreamExtra},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::{Error, REQUEST_TIMEOUT, Shares};

impl Shares {
    pub(crate) async fn serve_blob(&self, id: u64, mut send: SendStream, mut recv: RecvStream) {
        // Read the request once. Never delegate unrestricted dispatch to a
        // provider: a HashSeq request could otherwise follow unpublished links.
        let Ok(Ok((Request::Get(request), _))) =
            timeout(REQUEST_TIMEOUT, Request::read_async(&mut recv)).await
        else {
            let _ = send.reset(ERR_PERMISSION);
            return;
        };
        let pin = self.catalog.lock().unwrap().pin(request.hash);
        if !request.ranges.is_blob() || pin.is_none() {
            let _ = send.reset(ERR_PERMISSION);
            return;
        }
        let response = Response(ZstdEncoder::new(send));
        let pair = provider::StreamPair::new(id, recv, response, EventSender::DEFAULT);
        // handle_get reports failures by resetting the response stream.
        let _ = provider::handle_get(pair, self.store.clone(), request).await;
        drop(pin);
    }
}

pub(crate) async fn fetch(conn: Connection, hash: Hash, store: &Store) -> Result<TempTag, Error> {
    let pin = store.tags().temp_tag(hash).await.map_err(Error::store)?;
    let (send, recv) = conn.open_bi().await.map_err(io::Error::from)?;
    let reader = AsyncReadRecvStream::new(ResponseReader(decoder(recv)));
    let pair = get::StreamPair::new(conn.stable_id() as u64, reader, send);
    store
        .remote()
        .execute_get(pair, GetRequest::blob(hash))
        .await
        .map_err(|err| match err {
            GetError::LocalFailure { .. } | GetError::IrpcSend { .. } => Error::store(err),
            _ if err.local_write().is_some() => Error::store(err),
            _ => Error::Transfer(Box::new(err)),
        })?;
    if !store.has(hash).await.map_err(Error::store)? {
        return Err(Error::Incomplete(hash));
    }
    Ok(pin)
}

fn decoder(recv: RecvStream) -> ZstdDecoder<BufReader<RecvStream>> {
    // Bound the decoder's window independently of the file size.
    let mut decoder =
        ZstdDecoder::with_params(BufReader::new(recv), &[DParameter::window_log_max(23)]);
    decoder.multiple_members(true);
    decoder
}

// Use the same Bao decoder as iroh-blobs' Get state machine, retaining the
// reader at EOF so trailing bytes are an error, not just a log message.
pub(crate) fn fetch_stream(
    endpoint: iroh::Endpoint,
    peer: iroh::EndpointId,
    hash: Hash,
) -> impl futures_util::Stream<Item = Result<Bytes, Error>> {
    use bao_tree::{
        BaoTree, ChunkRanges,
        io::{
            BaoContentItem,
            fsm::{ResponseDecoder, ResponseDecoderNext},
        },
    };
    use iroh_blobs::store::IROH_BLOCK_SIZE;
    async_stream::try_stream! {
        let conn = endpoint.connect(peer, crate::BLOBS_ALPN).await?;
        let (mut send, recv) = conn.open_bi().await.map_err(io::Error::from)?;
        let request = postcard::to_stdvec(&Request::Get(GetRequest::blob(hash)))
            .map_err(io::Error::other)?;
        send.write_all(&request).await.map_err(io::Error::other)?;
        send.finish().map_err(io::Error::other)?;
        let mut input = decoder(recv);
        let size = input.read_u64_le().await?;
        if (size == 0) != (hash == Hash::EMPTY) || size > i64::MAX as u64 {
            Err(Error::Incomplete(hash))?;
        }
        let mut offset = 0;
        let tree = BaoTree::new(size, IROH_BLOCK_SIZE);
        let mut response = ResponseDecoder::new(
            hash.into(), ChunkRanges::all(), tree, iroh_io::TokioStreamReader(input),
        );
        loop {
            match response.next().await {
                ResponseDecoderNext::More((next, item)) => {
                    response = next;
                    if let BaoContentItem::Leaf(leaf) = item.map_err(io::Error::other)? {
                        if leaf.offset != offset || leaf.data.len() as u64 > size - offset {
                            Err(Error::Incomplete(hash))?;
                        }
                        offset += leaf.data.len() as u64;
                        if !leaf.data.is_empty() {
                            yield leaf.data;
                        }
                    }
                }
                ResponseDecoderNext::Done(mut reader) => {
                    if offset != size || reader.0.read(&mut [0]).await? != 0 {
                        Err(Error::Incomplete(hash))?;
                    }
                    break;
                }
            }
        }
    }
}

struct Response(ZstdEncoder<SendStream>);

impl util::SendStream for Response {
    async fn send_bytes(&mut self, bytes: Bytes) -> io::Result<()> {
        self.send(&bytes).await
    }

    async fn send(&mut self, buf: &[u8]) -> io::Result<()> {
        self.0.write_all(buf).await
    }

    async fn sync(&mut self) -> io::Result<()> {
        // Single-blob Get calls sync once after the final Bao chunk.
        // Flush alone would leave an incomplete zstd frame on the wire.
        self.0.shutdown().await
    }

    fn reset(&mut self, code: VarInt) -> io::Result<()> {
        Ok(self.0.get_mut().reset(code)?)
    }

    async fn stopped(&mut self) -> io::Result<Option<VarInt>> {
        Ok(self.0.get_ref().stopped().await?)
    }

    fn id(&self) -> u64 {
        self.0.get_ref().id().index()
    }
}

struct ResponseReader(ZstdDecoder<BufReader<RecvStream>>);

impl AsyncReadRecvStreamExtra for ResponseReader {
    fn inner(&mut self) -> &mut (impl AsyncRead + Unpin + Send) {
        &mut self.0
    }

    fn stop(&mut self, code: VarInt) -> io::Result<()> {
        Ok(self.0.get_mut().get_mut().stop(code)?)
    }

    fn id(&self) -> u64 {
        self.0.get_ref().get_ref().id().index()
    }
}
